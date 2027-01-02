#!/usr/bin/env python3
"""A lane's way through the images a release ships, by its name: its own Dagster job, its command (in the image of its own
task where the contract gives it one), its rows on a candidate, the contract's checks of them, their publish and the
current table after it, on the catalog as production runs it. Then its next runs, on what the ones before left.

    e2e/lanes/run.py <images.json> <run directory> <lane>...

run.sh starts it, with the network, the certificates and what stands in for AWS and R2. A lane is the folder of its
name here: lane.py says the rows of the tables it reads (`rows`), the settings of the contract it runs under with
another value (`ENVIRONMENT`) and what each of its runs says and leaves (`RUNS`, job.py); objects/ holds what the
lakehouse's bucket has, by its key, and `BRONZE` the ZIPs the Bronze ledger has too: {key: (their day, their bytes)}. A
run's own `bronze` is what is under a key from it on: bytes in the place of those there, or a ZIP that arrives, as `BRONZE`
has it; its `arrived` are rows of tables no run here writes, put before it. A run that names another `lane` is that lane's,
on what the runs before it left: what several lanes make one after another is looked at whole. One that `dies_after` a text
is killed once its log has it, as its host would go. `SIDOS` are the 시도 its rows are of, in the place of the contract's.
All of it is made up.
"""

from __future__ import annotations

import base64
import copy
import hashlib
import importlib.util
import io
import json
import os
import pathlib
import subprocess
import sys
import time
import zipfile

HERE = pathlib.Path(__file__).resolve().parent
ROOT = HERE.parents[1]
PLATFORM = ROOT / "platforms" / "foundation-platform"
CURRENT = "/opt/foundation-platform/current"
CONTRACT = "config/aws-platform.contract.json"
EXTENSIONS = "/opt/foundation-platform/release/duckdb-extensions"
NETWORK, AWS, DATABASE = "e2e_default", "e2e-aws-1", "e2e-db-1"
# The bucket the stand-in of the credential vendor names (Caddyfile), and the one account it answers for.
ACCOUNT = "e2e"


def module(path: pathlib.Path):
    spec = importlib.util.spec_from_file_location(path.stem.replace("-", "_"), path)
    loaded = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(loaded)
    return loaded


canary = module(ROOT / "scripts" / "ci" / "lakekeeper-canary.py")


def load(path: pathlib.Path) -> dict:
    return json.loads(path.read_text(encoding="utf-8"))


def catalog_contract(lanes: list[str], bucket: str) -> dict:
    """The canary's catalog, holding what production's declares of these lanes and nothing else."""
    grants = load(PLATFORM / "config" / "lakekeeper-declaration.v1.json")["lanes"]
    c = copy.deepcopy(canary.contract())
    c["warehouse"]["bucket"] = bucket
    c["identity"]["principals"] = {name: {"declared": True} for name in (c["identity"]["operator"], *lanes)}
    c["reconciler"] = {"drift": "fail", "lanes": {lane: grants[lane] for lane in lanes},
                       "tables": sorted({table for lane in lanes for held in grants[lane].values() for table in held})}
    return c


def aws(program: str, given: dict) -> None:
    """A step on the stand-in for AWS, by the client its own image has; what it is given is not on a command line."""
    canary.docker("exec", "-i", AWS, "python", "-c", f"""
import base64, boto3, json, pathlib, sys
given = json.load(sys.stdin)
def client(name): return boto3.client(name, endpoint_url="http://127.0.0.1:5000", region_name=given["region"],
                                      aws_access_key_id="e2e", aws_secret_access_key="e2e")
{program}""", stdin=json.dumps(given))


def put(objects: dict[str, bytes], region: str, bucket: str) -> None:
    aws("""
for key, value in given["objects"].items(): client("s3").put_object(Bucket=given["bucket"], Key=key, Body=base64.b64decode(value))
""", {"region": region, "bucket": bucket, "objects": {key: base64.b64encode(value).decode() for key, value in objects.items()}})


def ledger(bronze: dict[str, tuple[str, bytes]], database: str) -> None:
    """The ZIPs in the Bronze ledger, their members measured, as a collector and the measuring command leave them."""
    given = [{"key": key, "slug": key.split("/")[1].removeprefix("source="), "day": day, "size": len(value),
              "sha256": hashlib.sha256(value).hexdigest(),
              "members": [{"name": each.filename, "bytes": each.file_size, "packed": each.compress_size}
                          for each in zipfile.ZipFile(io.BytesIO(value)).infolist()]}
             for key, (day, value) in bronze.items()]
    canary.docker("exec", "-i", DATABASE, "psql", "--no-psqlrc", "--quiet", "--set", "ON_ERROR_STOP=1", "-U", os.environ["DB_ADMIN"],
                  "-d", database, stdin=f"""
BEGIN;
CREATE TEMP TABLE given ON COMMIT DROP AS SELECT gen_random_uuid() AS id, gen_random_uuid() AS measurement, * FROM
  json_to_recordset($given${json.dumps(given)}$given$) AS (key text, slug text, day date, size bigint, sha256 text, members json);
INSERT INTO catalog.source_catalog (id, slug, name, provider, dataset_name, auth_kind, payload_format)
  SELECT DISTINCT ON (slug) id, slug, slug, 'e2e', slug, 'none', 'zip' FROM given ON CONFLICT (slug) DO NOTHING;
INSERT INTO catalog.ingestion_run (id, source_catalog_id, trigger, status)
  SELECT given.id, source.id, 'test', 'succeeded' FROM given JOIN catalog.source_catalog source USING (slug);
INSERT INTO catalog.bronze_object (id, source_catalog_id, ingestion_run_id, dedupe_key, object_key, checksum_sha256, content_type,
                                   size_bytes, source_identity_key, snapshot_date, snapshot_granularity, snapshot_basis)
  SELECT given.id, source.id, given.id, key, key, sha256, 'application/zip', size, key, day, 'day', 'provider_snapshot_date'
  FROM given JOIN catalog.source_catalog source USING (slug);
INSERT INTO catalog.bronze_object_measurement (id, bronze_object_id, outcome, member_count, measured_by)
  SELECT measurement, id, 'zip', json_array_length(members), 'e2e' FROM given;
INSERT INTO catalog.bronze_object_member (measurement_id, bronze_object_id, member_index, member_name, member_name_encoding,
                                          member_uncompressed_size, member_compressed_size)
  SELECT measurement, id, member.at - 1, member.value ->> 'name', 'utf8_unflagged', (member.value ->> 'bytes')::bigint,
         (member.value ->> 'packed')::bigint
  FROM given, json_array_elements(members) WITH ORDINALITY AS member (value, at);
COMMIT;""")


def writes(c: dict, secrets: dict, image: str, trust: tuple) -> bool:
    """Whether the catalog takes every write a lane or the reconciler makes, as the canary asks it before a deployment. The
    stand-in for R2 takes any key, so what a wrong one leads to is the canary's alone to say."""
    values = canary.writer_environment(c, secrets)
    said = subprocess.run(
        ["docker", "run", "--rm", "--network", NETWORK, *trust, "--entrypoint", canary.PUBLISHER, *canary.env_args(values),
         image, "check-lakehouse-catalog-writes"],
        env=canary.with_env(values), stdout=subprocess.PIPE, text=True, check=False).stdout
    print(said, flush=True)
    checks = [json.loads(line) for line in said.splitlines() if line.startswith("{")]
    refused = [check["check"] for check in checks if check.get("ok") is False
               and not check["check"].startswith(("with a wrong static key", "and commits nothing"))]
    print(f"lanes: the catalog's writes: {len(checks)} said, refused: {refused}", flush=True)
    return not refused and any(check.get("note") == "done" for check in checks)


def main(argv: list[str]) -> int:
    images, directory, lanes = load(pathlib.Path(argv[1])), pathlib.Path(argv[2]), argv[3:]
    platform = load(PLATFORM / CONTRACT)
    region, bucket, secret = platform["region"], os.environ["R2_BUCKET"], os.environ["SECRET"]
    said = {lane: module(HERE / lane / "lane.py") for lane in lanes}
    every = sorted({run.get("lane", lane) for lane in lanes for run in said[lane].RUNS})
    work = directory / "lanes"
    work.mkdir()

    # The one certificate authority, where every client of these images looks for theirs: nothing leaves the network.
    trust = ("--volume", f"{directory / 'ca.pem'}:/etc/ssl/certs/ca-certificates.crt:ro")
    c = catalog_contract(every, bucket)
    names = {**canary.names("lanes"), "network": NETWORK}
    secrets = canary.run_secrets(c)
    canary.mask(list(canary.secret_values(secrets).values()))
    canary.stand(work, c, names, secrets, images["code-location"], canary.declaration(c, "lanes"),
                 f"{ACCOUNT}:{ACCOUNT}:{ACCOUNT}:{ACCOUNT}", trust)

    # What a lane's run reads of AWS: its catalog client and its database's login.
    catalog = {"token_uri": f"{canary.issuer_url(c)}/token", "scope": c["identity"]["scope"],
               "catalog_uri": f"{canary.catalog_url(c)}/catalog", "warehouse": bucket}
    name, foundation = load(PLATFORM / "config" / "lakekeeper-prod.contract.json")["name"], platform["database"]["foundation"]
    roles = {platform["collect"]["lanes"][lane].get("database", "runtime") for lane in every}
    aws("""
for name, value in given["parameters"].items(): client("ssm").put_parameter(Name=name, Value=value, Type="SecureString")
for name, value in given["secrets"].items(): client("secretsmanager").create_secret(Name=name, SecretString=value)
""", {"region": region, "parameters": {
        **{f"/{name}/catalog/{field}": value for field, value in catalog.items()},
        **{f"/{name}/principal/{lane}/{field}": value for lane in every for field, value in (
            ("client_id", canary.client_id(lane)), ("client_secret", secrets["clients"][lane]))}},
          "secrets": {foundation[f"{role}_secret"]: json.dumps({
              "username": foundation[f"{role}_username"], "password": secret, "host": "db", "port": 5432,
              "dbname": foundation["name"]}) for role in roles}})

    def place(bronze: dict) -> None:
        arrived = {key: file for key, file in bronze.items() if isinstance(file, tuple)}
        if bronze:
            put({**bronze, **{key: value for key, (_, value) in arrived.items()}}, region, bucket)
        if arrived:
            ledger(arrived, foundation["name"])

    for lane in lanes:
        if (HERE / lane / "objects").is_dir():
            canary.docker("cp", str(HERE / lane / "objects"), f"{AWS}:/tmp/{lane}")
            aws("""
root = pathlib.Path("/tmp") / given["lane"]
for path in root.rglob("*"):
    if path.is_file(): client("s3").upload_file(str(path), given["bucket"], path.relative_to(root).as_posix())
""", {"region": region, "bucket": bucket, "lane": lane})

        place(getattr(said[lane], "BRONZE", {}))

    # The rows, by the engine and its extensions as the release carries them, as the operator.
    extensions = canary.docker("create", "--volume", EXTENSIONS, images["code-location"]).strip()
    operator = c["identity"]["operator"]

    def fill(rows: dict) -> None:
        """The rows in their tables, and readers brought to them as the lane that writes them brings them."""
        if not rows:
            return
        client = {**catalog, "client_id": canary.client_id(operator), "client_secret": secrets["clients"][operator]}
        canary.docker(
            "run", "--rm", "--interactive", "--network", NETWORK, *trust, "--volume", f"{HERE / 'put.py'}:/put.py:ro",
            "--volumes-from", f"{extensions}:ro", images["matching"], "python", "/put.py", EXTENSIONS,
            stdin=json.dumps({**client, "rows": rows}))
        publish = {f"FOUNDATION_PLATFORM_LAKEHOUSE_{name}": value for name, value in {
            "CATALOG_PROVIDER": "iceberg_rest", "CATALOG_URI": client["catalog_uri"], "WAREHOUSE": client["warehouse"],
            **{f"CATALOG_CLIENT_{field.removeprefix('client_').upper()}": client[field]
               for field in ("client_id", "client_secret", "token_uri", "scope")},
            "CANDIDATE_BRANCHES": ",".join(f"{table}=candidate-e2e" for table in rows)}.items()}
        canary.docker("run", "--rm", "--network", NETWORK, *trust, "--entrypoint", canary.PUBLISHER, *canary.env_args(publish),
                      images["code-location"], "lakehouse-candidate-publish", env=canary.with_env(publish))

    # The contract the images carry, with this run's settings of the lanes over it, and its tables at the catalog stood
    # above, wherever production's are.
    platform["lakehouse"]["catalog"] = "lakekeeper"
    for lane in lanes:
        held = platform["collect"]["lanes"][lane]
        held["environment"] = {**held.get("environment", {}), **said[lane].ENVIRONMENT}
    if sidos := sorted({sido for lane in lanes for sido in getattr(said[lane], "SIDOS", ())}):
        platform["collect"]["sido_partitions"]["codes"] = sidos
    for lane in every:
        platform["collect"]["lanes"][lane].pop("paused", None)
        platform["collect"]["lanes"][lane].pop("paused_reason", None)
    (work / "contract.json").write_text(json.dumps(platform), encoding="utf-8")
    # A run refuses keys in its environment: on AWS it has its task's role.
    (work / "credentials").write_text("[default]\naws_access_key_id = e2e\naws_secret_access_key = e2e\n", encoding="utf-8")
    environment = {"AWS_REGION": region, "AWS_DEFAULT_REGION": region, "AWS_SHARED_CREDENTIALS_FILE": "/credentials",
                   "AWS_CA_BUNDLE": "/etc/ssl/certs/ca-certificates.crt",
                   "PGSSLROOTCERT": "/etc/ssl/certs/ca-certificates.crt"}
    failed = [] if writes(c, secrets, images["code-location"], trust) else ["the catalog's writes"]
    for lane in lanes:
        # Not before the runs of another, which may write the same tables.
        fill(said[lane].rows())
        print(f"lanes: {lane}'s inputs are in the catalog", flush=True)
        if not through(lane, said[lane].RUNS, images, platform, work, trust, environment, place, fill):
            failed.append(lane)
    canary.docker("rm", "--volumes", extensions)
    if not failed:
        subprocess.run(["docker", "rm", "--force", "--volumes", *(names[role] for role in canary.ROLES)],
                       capture_output=True, check=True)
    print(f"lanes: failed: {', '.join(failed)}" if failed else f"lanes: through: {', '.join(lanes)}", flush=True)
    return 1 if failed else 0


def through(lane: str, runs: list[dict], images: dict, platform: dict, work: pathlib.Path, trust: tuple, environment: dict,
            place, fill) -> bool:
    """Whether every run of the lane did as `runs` says, each in a code location of its own (job.py) over one Dagster
    storage, after `place` put its `bronze` and `fill` the rows that arrived. Each task its job starts is run here, as ECS
    would: our programs from the code location's image, on the tools of its own (infra/aws/task-lanes.tf)."""
    shared = work / lane
    shared.mkdir()
    shared.chmod(0o777)
    (shared / "runs.json").write_text(json.dumps([{name: value for name, value in run.items() if name not in ("bronze", "arrived")}
                                                  for run in runs]), encoding="utf-8")
    given = ("--network", NETWORK, *trust, "--volume", f"{shared}:/shared", "--volume", f"{work / 'credentials'}:/credentials:ro",
             "--volume", f"{work / 'contract.json'}:{CURRENT}/{CONTRACT}:ro")
    for number, run in enumerate(runs, 1):
        named, host = run.get("lane", lane), f"e2e-lane-{lane}"
        task = platform["collect"]["lanes"][named].get("task")
        code = platform["collect"]["task_code"]
        handed = f"{host}-{code['container']}"
        if task:
            canary.docker("volume", "rm", "--force", handed)
            canary.docker("run", "--rm", "--user", "0", "--volume", f"{handed}:{code['handed']}", images["code-location"], *code["command"])
        if "bronze" in run:
            place(run["bronze"])
        if "arrived" in run:
            fill(run["arrived"])
        job = subprocess.Popen(
            ["docker", "run", "--rm", "--name", host, *given, "--volume", f"{HERE / 'job.py'}:/job.py:ro",
             *canary.env_args(environment), images["code-location"], "python", "/job.py", named, str(number)],
            env=canary.with_env(environment))
        while job.poll() is None:
            if "dies_after" in run and run["dies_after"] in subprocess.run(
                    ["docker", "logs", host], stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True, check=False).stdout:
                subprocess.run(["docker", "kill", host], stdout=subprocess.DEVNULL, check=False)
            for asked in sorted(shared.glob("*.task")):
                container = json.loads(asked.read_text(encoding="utf-8"))
                values = {**environment, **container["environment"]}
                ended = subprocess.run(
                    ["docker", "run", "--rm", "--volume", f"{handed}:{code['directory']}:ro", *given, "--cpus", str(task["cpu"] / 1024), "--memory", f"{task['memory']}m",
                     *canary.env_args(values), images[task["image"]], *container["command"]],
                    env=canary.with_env(values), check=False).returncode
                asked.rename(asked.with_suffix(".done"))
                asked.with_suffix(".ended").write_text(str(ended), encoding="utf-8")
            time.sleep(1)
        print(f"lanes: {named} run {number}: ended with {job.returncode}", flush=True)
        if job.returncode != (137 if "dies_after" in run else 0):
            return False
    return True


if __name__ == "__main__":
    sys.exit(main(sys.argv))
