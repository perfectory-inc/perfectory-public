"""Rebuild one Lakekeeper Silver or Gold table from Bronze: the operator's one command (coordinator 2026-12-04).

    AWS_PROFILE=perfectory-platform-prod-admin python rebuild-table.py <.env.local> <namespace.table>...

Several tables are rebuilt with one apply: each is dropped with its evidence, then the reconciler runs once, then each
lane that writes them is re-executed once (a lane writing several, the HUB family, once for all).

1. drop: prod's acceptance task as the operator (probe.sh operator lake-rebuild-drop), without purge: the table and
   its files wait for the warehouse's 7-day expiry, restorable (upstream concepts, v0.15.1 soft deletion);
2. evidence: the table's metadata file and the drop's evidence line under control/evidence/lakekeeper_rebuild/,
   create-only, with the .env.local pair r2_move.py writes its evidence with;
3. reconciler: aws-apply dispatched (a dispatched apply runs the reconciler, reconciler.tf: rebuild_request is its run
   id), and waited for; the reconciler makes the declared table again, at a new place (layout {name}-{uuid});
4. lane: the newest run of the lane the generated declaration grants the table to, re-executed through Dagster
   (keeps its tags), over the runbook's SSM port forward (docs/runbooks/aws-platform.md).

No ECS task is launched by hand: the drop is the acceptance task's step, the reconciler runs inside aws-apply, the
lane is a Dagster run. Prints one line per step.

This is the rebuild of a table whose contract does not change (a load that piled up wrong rows). A rebuild a contract
change needs is declared in that change (config/lakekeeper-prod.contract.json reconciler.rebuild, root ADR-0124
2026-12-10 addendum): the apply that brings the contract makes the table again, which this cannot, since the apply it
dispatches makes the table from the release it chooses, not from this checkout. It refuses a table whose contract that
release does not carry yet (refuse_unreleased_contract).
"""

import datetime
import json
import os
import pathlib
import shutil
import subprocess
import sys
import time
import urllib.request

# The shared redaction of what a subprocess printed (orchestration/dags/redact.py, W130).
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[2] / "orchestration" / "dags"))
from redact import redact  # noqa: E402

HERE = pathlib.Path(__file__).resolve().parent
PLATFORM = HERE.parents[1]
REPO = PLATFORM.parents[1]
DECLARATION = PLATFORM / "config" / "lakekeeper-declaration.v1.json"
TABLE_CONTRACTS = PLATFORM / "infra" / "lakehouse" / "contracts" / "industrial_complex_lakehouse_contracts.json"
PROD_CONTRACT = PLATFORM / "config" / "lakekeeper-prod.contract.json"
EVIDENCE = "control/evidence/lakekeeper_rebuild"
CLUSTER = "perfectory-platform"
LOCAL_PORT = 3000


def writer_lane(table: str, declaration: dict) -> str:
    """The one lane the declaration grants `write` on `table`: the lane whose run makes it again."""
    lanes = [lane for lane, grants in declaration["lanes"].items() if table in grants.get("write", [])]
    if len(lanes) != 1:
        raise SystemExit(f"{table}: {len(lanes)} lanes write it ({lanes}); a rebuild re-executes exactly one")
    return lanes[0]


def refuse_migrated_state(table: str, contract: dict) -> None:
    """A table the contract names migrated state (its ids are served) is never rebuilt from Bronze."""
    if table in contract.get("migrated_state", {}).get("tables", []):
        raise SystemExit(f"{table} is migrated state (config/lakekeeper-prod.contract.json migrated_state): "
                         "a rebuild from Bronze would change the ids that are served; it is not rebuilt")


def unreleased(tables: list[str], released: dict, here: dict) -> list[str]:
    """The tables whose contract in this checkout (`here`) the release (`released`) does not carry."""
    return [table for table in tables if released.get(table) != here.get(table)]


def refuse_unreleased_contract(tables: list[str]) -> None:
    """The dispatched apply makes each table again from the release it chooses (scripts/deploy/aws-stack.py target),
    not from this checkout: a table whose contract that release does not carry yet would be made in its old shape, and
    the release that carries it would stop every apply on the drift (2026-12-10: silver.building_register_apartment_price
    made again in its shape before #2204, the release build of #2204 not done yet)."""
    run(["git", "fetch", "-q", "origin", "main"], cwd=REPO)
    release = run([sys.executable, str(REPO / "scripts" / "deploy" / "aws-stack.py"), "target", "--ref", "origin/main",
                   "--workflow", ".github/workflows/aws-apply.yml"], cwd=REPO).split()[-1]
    path = TABLE_CONTRACTS.relative_to(REPO).as_posix()
    behind = unreleased(tables, json.loads(run(["git", "show", f"{release}:{path}"], cwd=REPO))["contracts"],
                        json.loads(TABLE_CONTRACTS.read_text(encoding="utf-8"))["contracts"])
    if behind:
        raise SystemExit(f"{behind}: the release an apply makes them from ({release[:9]}) does not carry this checkout's "
                         "contract for them; a contract change declares its rebuild (config/lakekeeper-prod.contract.json "
                         "reconciler.rebuild), else wait for the release build or bring the checkout to the release")
    print(json.dumps({"step": "release", "commit": release}), flush=True)


def drop_evidence(output: str) -> dict:
    """The drop step's evidence line, refusing an output with a failed check or without the line."""
    lines = [json.loads(line) for line in output.splitlines() if line.startswith("{")]
    failed = [line["check"] for line in lines if line.get("ok") is False]
    if failed:
        raise SystemExit(f"the drop step failed: {failed}")
    evidence = [line for line in lines if line.get("note") == "rebuild evidence"]
    if len(evidence) != 1 or not evidence[0].get("metadata_location"):
        raise SystemExit("the drop step wrote no evidence line")
    return evidence[0]


def evidence_keys(table: str, stamp: str) -> tuple[str, str]:
    """Where the drop's evidence line and the table's metadata file are kept."""
    return f"{EVIDENCE}/{table}/{stamp}.json", f"{EVIDENCE}/{table}/{stamp}.metadata.json"


def env_file(path: str) -> dict:
    found = {}
    for line in pathlib.Path(path).read_text(encoding="utf-8").splitlines():
        line = line.strip()
        if line and not line.startswith("#") and "=" in line:
            key, value = line.split("=", 1)
            found[key.strip()] = value.strip().strip('"').strip("'")
    return found


def keep_evidence(env: dict, table: str, stamp: str, evidence: dict) -> None:
    import boto3

    def s3(role):
        return boto3.client("s3", endpoint_url=env["FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT"], region_name="auto",
                            aws_access_key_id=env[f"FOUNDATION_PLATFORM_LAKEHOUSE_{role}_ACCESS_KEY_ID"],
                            aws_secret_access_key=env[f"FOUNDATION_PLATFORM_LAKEHOUSE_{role}_SECRET_ACCESS_KEY"])

    bucket = env["FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET"]
    location = evidence["metadata_location"]
    prefix = f"s3://{bucket}/"
    if not location.startswith(prefix):
        raise SystemExit(f"{location} is not in {bucket}")
    metadata = s3("READER").get_object(Bucket=bucket, Key=location[len(prefix):])["Body"].read()
    line_key, metadata_key = evidence_keys(table, stamp)
    writer = s3("WRITER")
    writer.put_object(Bucket=bucket, Key=metadata_key, Body=metadata, IfNoneMatch="*")
    writer.put_object(Bucket=bucket, Key=line_key, Body=json.dumps(evidence, sort_keys=True).encode(), IfNoneMatch="*")
    print(json.dumps({"step": "evidence", "keys": [line_key, metadata_key]}), flush=True)


def run(command: list[str], **kwargs) -> str:
    # The Windows AWS CLI prints in the console's code page: a byte that is not UTF-8 is replaced, never fatal
    # (2026-12-04: the first rebuild's drop output stopped the command while its task had not run).
    done = subprocess.run(command, capture_output=True, text=True, encoding="utf-8", errors="replace", check=False,
                          **kwargs)
    if done.returncode != 0:
        raise SystemExit(f"{command[0]} {command[1] if len(command) > 1 else ''} failed: {redact(done.stderr).strip()[-400:]}")
    return done.stdout


def reconcile() -> None:
    """aws-apply dispatched until a dispatched run succeeds: a run that waits is replaced by a newer one (aws-apply's
    concurrency), which may be a release's apply that runs no reconciler, so a replaced run is dispatched again."""
    for _ in range(3):
        started = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")
        run(["gh", "workflow", "run", "aws-apply.yml", "--ref", "main"])
        run_id = None
        for _ in range(30):
            time.sleep(10)
            listed = json.loads(run(["gh", "run", "list", "--workflow", "aws-apply.yml", "--event", "workflow_dispatch",
                                     "--created", f">={started}", "--limit", "1", "--json", "databaseId"]))
            if listed:
                run_id = str(listed[0]["databaseId"])
                break
        if run_id is None:
            raise SystemExit("the dispatched aws-apply run did not appear")
        subprocess.run(["gh", "run", "watch", run_id, "--interval", "60"], capture_output=True, check=False)
        # The reconciler runs inside the Lakekeeper prod apply: that job decides, whatever the platform's apply did.
        conclusion = run(["gh", "run", "view", run_id, "--json", "jobs", "--jq",
                          '[.jobs[] | select(.name == "Apply lakekeeper-prod") | .conclusion] | first // "missing"']).strip()
        print(json.dumps({"step": "reconciler", "run": run_id, "lakekeeper_prod": conclusion}), flush=True)
        if conclusion == "success":
            return
        if conclusion not in ("cancelled", "skipped", "missing"):
            raise SystemExit(f"aws-apply {run_id}: the Lakekeeper prod apply ended {conclusion}")
    raise SystemExit("aws-apply was replaced three times")


def graphql(query: str, variables: dict | None = None) -> dict:
    request = urllib.request.Request(f"http://127.0.0.1:{LOCAL_PORT}/graphql", method="POST",
                                     data=json.dumps({"query": query, "variables": variables or {}}).encode(),
                                     headers={"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=60) as answer:
        return json.loads(answer.read())["data"]


def newest_run(runs: list[dict]) -> str:
    """The newest run of the lane's sensor, the one whose tags a re-execution keeps."""
    if not runs:
        raise SystemExit("the lane has no run to re-execute; start it once from its sensor")
    return max(runs, key=lambda item: item["creationTime"])["runId"]


def reexecute(lane: str) -> None:
    if shutil.which("session-manager-plugin") is None:
        raise SystemExit(f"the AWS CLI's Session Manager plugin is not installed (docs/runbooks/aws-platform.md); the "
                         f"table is made again: re-execute the newest run of {lane}_automation from Dagster's UI")
    task = run(["aws", "ecs", "list-tasks", "--cluster", CLUSTER, "--service-name", "dagster-webserver",
                "--query", "taskArns[0]", "--output", "text"]).strip()
    runtime = run(["aws", "ecs", "describe-tasks", "--cluster", CLUSTER, "--tasks", task, "--query",
                   "tasks[0].containers[?name=='webserver'].runtimeId | [0]", "--output", "text"]).strip()
    forward = subprocess.Popen(["aws", "ssm", "start-session", "--target", f"ecs:{CLUSTER}_{task.rsplit('/', 1)[-1]}_{runtime}",
                                "--document-name", "AWS-StartPortForwardingSession", "--parameters",
                                json.dumps({"portNumber": ["3000"], "localPortNumber": [str(LOCAL_PORT)]})],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(40):
            try:
                urllib.request.urlopen(f"http://127.0.0.1:{LOCAL_PORT}/server_info", timeout=5)
                break
            except OSError:
                time.sleep(2)
        runs = graphql("query R($tags: [ExecutionTag!]) { runsOrError(filter: {tags: $tags}, limit: 5) "
                       "{ ... on Runs { results { runId creationTime } } } }",
                       {"tags": [{"key": "dagster/sensor_name", "value": f"{lane}_automation"}]})
        parent = newest_run(runs["runsOrError"]["results"])
        launched = graphql("mutation L($p: ReexecutionParams!) { launchRunReexecution(reexecutionParams: $p) "
                           "{ __typename ... on LaunchRunSuccess { run { runId } } ... on PythonError { message } } }",
                           {"p": {"parentRunId": parent, "strategy": "ALL_STEPS"}})["launchRunReexecution"]
        if launched["__typename"] != "LaunchRunSuccess":
            raise SystemExit(f"the re-execution was refused: {launched}")
        print(json.dumps({"step": "lane", "lane": lane, "parent": parent, "run": launched["run"]["runId"]}), flush=True)
    finally:
        forward.terminate()


def lanes_of(tables: list[str], contract: dict, declaration: dict) -> list[str]:
    """The lanes that write `tables`, each once and in order; every table checked before anything is dropped."""
    lanes: list[str] = []
    for table in tables:
        refuse_migrated_state(table, contract)
        lane = writer_lane(table, declaration)
        if lane not in lanes:
            lanes.append(lane)
    return lanes


def main(argv: list[str]) -> int:
    if len(argv) < 2:
        raise SystemExit(__doc__.split("\n\n")[1])
    env_path, *tables = argv
    lanes = lanes_of(tables, json.loads(PROD_CONTRACT.read_text(encoding="utf-8")),
                     json.loads(DECLARATION.read_text(encoding="utf-8")))
    refuse_unreleased_contract(tables)
    stamp = datetime.datetime.now(datetime.timezone.utc).strftime("%Y%m%dT%H%M%SZ")
    for table in tables:
        # The bash on PATH: on Windows a bare "bash" is System32's WSL launcher, not the shell the operator runs.
        output = run([shutil.which("bash") or "bash", str(HERE / "probe.sh"), "operator", "lake-rebuild-drop", table],
                     env={**os.environ, "LAKEKEEPER_ENVIRONMENT": "prod"}, cwd=HERE)
        evidence = drop_evidence(output)
        print(json.dumps({"step": "drop", "table": table, "snapshot_id": evidence.get("snapshot_id")}), flush=True)
        keep_evidence(env_file(env_path), table, stamp, evidence)
    reconcile()
    for lane in lanes:
        reexecute(lane)
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
