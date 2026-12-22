"""The files of a lane that run in an ECS task of their own: the contract's
`collect.lanes.<id>.files.task`. The one there is the V-World sweep's: its RAON selection archives, on X86_64 because
the vendor's RAON K agent is amd64 only. The lane stays one writer per source (coordinator 2026-12-03 option B): one
plan adds those files with the others, and only their step runs elsewhere. The contract names that one step off
Graviton with its reason, and orchestration/tests/test_task_lane.py allows no other task definition off it.

- The plan's command reports them as `task_files` (releases); `task_keys` makes them the partitions of the lane's
  files with the task's `key_prefix`, and `split` gives a files run's partitions back as the ones its own command
  runs and the releases the task takes. A plan gives the task the catalog's count (the command's own limit); an
  attended plan run's tag MAX_TASK_FILES_TAG sets another count for that run (`plan_environment`), as the backlog's
  rounds did (W123n, W123o; until the backlog started, the contract kept the task to attended runs).
- `collect(context, job_id, lane, platform, releases)`, in the files step (the AWS location's own run task, with the
  lane's role): starts tasks of the lane's files' task definition (infra/aws/task-lanes.tf) through Dagster Pipes
  (dagster_aws.pipes.PipesECSClient, as maintenance.py starts its Spark task), in the run's own cluster and network,
  one after another, each with at most TASK_RELEASES of the releases, and answers as collect_lane.collect answers,
  from each task's one custom message.
- `python task_lane.py <job id> <run id> <releases>`, the task's command: collect_lane.collect in the task itself, the
  task's command (`files.task.command`) on the releases, with the lane's role (the task's), so the lane's keys are
  vended and renewed there and never pass through RunTask's overrides; the command runs under a Pipes session of its
  own (a message file, as Dagster's PipesSubprocessClient gives the files step's own command), whose materialization
  gives its Report. The task ends 0 once it reported; a task that ends otherwise could not report, and its run fails.
"""

import base64
import json
import os
import pathlib
import subprocess
import sys
import tempfile
import zlib

from foundation_dagster import collect_lane

# An attended plan run's count of the files its task takes (a whole number), which the plan's command gets as
# `<env_prefix>_MAX_TASK_FILES`.
MAX_TASK_FILES_TAG = "perfectory-platform/max-task-files"
# What an attended plan run that gave its task a backlog set its lane's pool to (`<pool>=<slots>`, W123n).
BACKLOG_WIDTH_TAG = "perfectory-platform/backlog-width"
# The most releases one task takes: RunTask's overrides, the command and the Pipes bootstrap variables with it, are at
# most 8,192 characters (https://docs.aws.amazon.com/AmazonECS/latest/APIReference/API_RunTask.html, `overrides`), and
# a release is about 30.
TASK_RELEASES = 100
PROGRAM = pathlib.Path(__file__).resolve()
# The Pipes bootstrap variables (dagster-pipes 1.13.27 DAGSTER_PIPES_CONTEXT_ENV_VAR, DAGSTER_PIPES_MESSAGES_ENV_VAR).
CONTEXT_ENV = "DAGSTER_PIPES_CONTEXT"
MESSAGES_ENV = "DAGSTER_PIPES_MESSAGES"


def task_lanes(platform):
    """{job id: lane} of the contract's lanes with a task of their own: their files' or their whole run's
    (collect_lane.task_of)."""
    return {job_id: lane for job_id, lane in platform["collect"]["lanes"].items() if collect_lane.task_of(lane)}


def plan_environment(lane, tags):
    """What a plan run's command gets from its run's tags: an attended run's count of the files its task takes, or
    nothing, and the command gives the task the catalog's count."""
    task = lane.get("files", {}).get("task")
    count = tags.get(MAX_TASK_FILES_TAG)
    if task is None or count is None:
        return {}
    if not count.isdigit():
        raise collect_lane.RunFailed(f"the tag {MAX_TASK_FILES_TAG} is not a whole number")
    return {f"{lane['env_prefix']}_MAX_TASK_FILES": count}


def files_per_run(lane):
    """How many of the lane's files one run takes, the contract's `files.task.files_per_run` (the files a plan gives the
    task, W123o); None for a lane without it, whose files run one a run."""
    declared = lane.get("files", {}).get("task", {}).get("files_per_run")
    return None if declared is None else int(collect_lane.declared_name(declared))


def backlog_width(lane, tags, added):
    """How many of the task's files run at once after this plan run: the contract's `backlog_width` when the run is
    an attended one (MAX_TASK_FILES_TAG) that added task partitions to `added`, else None (one at a time)."""
    task = lane.get("files", {}).get("task")
    if task is None or MAX_TASK_FILES_TAG not in tags or "backlog_width" not in task:
        return None
    return task["backlog_width"] if any(key.startswith(task["key_prefix"]) for key in added) else None


def task_keys(lane, releases):
    """The partitions of the releases a plan gave its files' task: each with the task's key prefix."""
    return [lane["files"]["task"]["key_prefix"] + release for release in releases]


def split(lane, keys):
    """A files run's partitions: the ones its own command runs, and the releases (prefix off) its task takes."""
    prefix = lane["files"].get("task", {}).get("key_prefix")
    tasked = [key for key in keys if prefix and key.startswith(prefix)]
    return [key for key in keys if key not in tasked], [key[len(prefix):] for key in tasked]


def task_params(platform, lane, job_id, run_id, network, releases, endpoints=None):
    """run_task's parameters: the run's cluster, network and capacity (`network`,
    collect_lane.child_task_kwargs) and the lane's files' task definition, whose role is the lane's. `endpoints`:
    the listing endpoints of the releases, as their plan named them (listing_environment)."""
    task = lane["files"]["task"]
    command = [task["python"], str(PROGRAM), job_id, run_id, ",".join(releases)]
    if endpoints:
        command.append(",".join(endpoints))
    return {**network, "taskDefinition": task["family"],
            "overrides": {"containerOverrides": [{"name": task["container"], "command": command,
                                                  "environment": version_environment(lane)}]}}


def lane_task_params(lane, job_id, run_id, network, environment):
    """run_task's parameters for a lane whose whole run is its task's (`task`, W135): the lane's command runs there,
    with `environment` (the run's tags read as the collector reads them: an attended bake's reason, the engine's
    log filter), none of it secret; the lane's keys are vended in the task."""
    task = lane["task"]
    override = {"name": task["container"], "command": [task["python"], str(PROGRAM), job_id, run_id],
                "environment": sorted([*version_environment(lane), *({"name": name, "value": value}
                                                                      for name, value in (environment or {}).items())],
                                      key=lambda each: each["name"])}
    return {**network, "taskDefinition": task["family"], "overrides": {"containerOverrides": [override]}}


def version_environment(lane):
    """The lane's code version (collect_lane.code_version) as the task's environment: the task's image (the tile tools,
    RAON's) holds no baked versions (code_versions.BAKED), so the run, whose image does, gives it."""
    return [{"name": collect_lane.CODE_VERSION_ENV, "value": collect_lane.code_version(lane)}]


# The Report's fields of what the command used (run_usage.measured), as a task's message carries them.
USED = ("peak_rss_kib", "cpu_seconds", "peak_disk_mib", "disk_mib")


def answer(job_id, messages, memory=None):
    """collect_lane.collect's answer from the task's custom messages (its last), or its NotReady or RunFailed; its
    report holds the command's peak memory and the task's `memory` (MiB), which collect_lane.memory_facts compares."""
    if not messages:
        raise collect_lane.RunFailed(f"{job_id}: its task reported nothing")
    message = messages[-1]
    report = collect_lane.Report(outcome=message.get("outcome"), waiting=message.get("waiting"),
                                 failed=message.get("failed"), summary=message.get("summary"), code=message.get("code"),
                                 memory_mib=memory, **{name: message.get(name) for name in USED})
    ran = report if message.get("ran") else None
    if message.get("failed"):
        raise collect_lane.RunFailed(message["failed"], ran)
    if message.get("waiting"):
        raise collect_lane.NotReady(message["waiting"], ran)
    return {"outcome": message["outcome"], "state_read": message.get("state_read"),
            "state_written": message.get("state_written"), "seconds": message.get("seconds"), "report": report}


def merged(answers, prefix):
    """One answer of the tasks' answers: changed when one changed, each release's result under its partition key."""
    files, measured = {}, {}
    for each in answers:
        summary = each["report"].summary or {}
        files.update({prefix + release: entry for release, entry in summary.get("files", {}).items()})
        for name, value in (summary.get("measured") or {}).items():
            measured[name] = measured.get(name, 0) + value
    word = collect_lane.MATERIALIZES if any(each["outcome"] == collect_lane.MATERIALIZES for each in answers) \
        else answers[-1]["outcome"]
    most = {name: max((getattr(each["report"], name) for each in answers if getattr(each["report"], name) is not None), default=None)
            for name in USED if name != "cpu_seconds"}
    report = collect_lane.Report(outcome=word, waiting=None, failed=None, summary={"files": files, "measured": measured},
                                 memory_mib=answers[-1]["report"].memory_mib, **most,
                                 cpu_seconds=sum(each["report"].cpu_seconds or 0 for each in answers))
    return {"outcome": word, "seconds": sum(each["seconds"] or 0 for each in answers), "report": report}


def listing_environment(lane, endpoints):
    """The files command's listing of only `endpoints`, the ones the plan named for its files (W123n: a files run
    listed every endpoint, 108 s of a RAON file's 270 s), or nothing: then it lists every endpoint."""
    return {f"{lane['env_prefix']}_FILE_ENDPOINTS": ",".join(endpoints)} if endpoints else {}


def collect(context, job_id, lane, platform, releases, endpoints=None):
    """The releases of a files run of lane `job_id` that its files' task takes: its tasks, and one answer from them
    (`merged`)."""
    import boto3
    from dagster_aws.pipes import PipesCloudWatchMessageReader, PipesECSClient

    region = platform["region"]
    ecs = boto3.client("ecs", region_name=region)
    network = collect_lane.child_task_kwargs(platform, ecs, boto3.resource("ec2", region_name=region))
    client = PipesECSClient(client=ecs, message_reader=PipesCloudWatchMessageReader(
        client=boto3.client("logs", region_name=region)))
    answers = []
    for start in range(0, len(releases), TASK_RELEASES):
        chunk = releases[start:start + TASK_RELEASES]
        # The task has the agent's container too (files.task.agent): Pipes reads the task's container's log, and with
        # more than one container it must be named (dagster-aws 0.29.27 PipesECSClient.run).
        invocation = client.run(context=context, extras={}, pipes_container_name=lane["files"]["task"]["container"],
                                run_task_params=task_params(platform, lane, job_id, context.run.run_id, network, chunk,
                                                            endpoints))
        answers.append(answer(job_id, invocation.get_custom_messages(), lane["files"]["task"]["memory"]))
    return merged(answers, lane["files"]["task"]["key_prefix"])


def run(context, job_id, lane, platform, environment):
    """A run of lane `job_id` whose whole command runs in its task (`task`, W135): starts that task through Dagster
    Pipes in the run's cluster and network, waits for it, and answers as collect_lane.collect answers."""
    import boto3
    from dagster_aws.pipes import PipesCloudWatchMessageReader, PipesECSClient

    region = platform["region"]
    ecs = boto3.client("ecs", region_name=region)
    network = collect_lane.child_task_kwargs(platform, ecs, boto3.resource("ec2", region_name=region))
    client = PipesECSClient(client=ecs, message_reader=PipesCloudWatchMessageReader(
        client=boto3.client("logs", region_name=region)))
    invocation = client.run(context=context, extras={}, pipes_container_name=lane["task"]["container"],
                            run_task_params=lane_task_params(lane, job_id, context.run.run_id, network, environment))
    return answer(job_id, invocation.get_custom_messages(), lane["task"]["memory"])


def encoded(value):
    """A Pipes bootstrap parameter: base64 of zlib-compressed JSON."""
    return base64.b64encode(zlib.compress(json.dumps(value).encode("utf-8"))).decode("ascii")


def metadata_text(params, name):
    entry = ((params or {}).get("metadata") or {}).get(name)
    return None if entry is None else str(entry.get("raw_value"))


def report_of(messages, returncode):
    """The command's Report from its Pipes messages, read as lanes.py pipes_launcher reads a files command's: its
    materialization's outcome and summary."""
    materializations = [m["params"] for m in messages if m.get("method") == "report_asset_materialization"]
    said = next(iter(materializations), None)
    summary = next((entry["raw_value"] for params in materializations
                    for name, entry in (params.get("metadata") or {}).items() if name == "summary"), None)
    checks = [m["params"] for m in messages if m.get("method") == "report_asset_check"]
    waiting = next((metadata_text(check, "waits for") or "an input the command does not name"
                    for check in checks if not check.get("passed")), None)
    failed = None if returncode == 0 else f"the command exited {returncode}"
    return collect_lane.Report(outcome=metadata_text(said, "outcome"), waiting=waiting, failed=failed, summary=summary,
                               code=None if returncode == 0 else returncode)


def session_launch(argv, env, asset_keys, run=subprocess.run):
    """Runs the command under a Pipes session of its own: its context inline, its messages to a file. Its output is
    the task's (CloudWatch keeps it).

    The command's environment is the task's own, the lane's `env` over it, then the session's, as Dagster's
    PipesSubprocessClient builds it (1.13.27 dagster/_core/pipes/subprocess.py: os.environ, the client's env, the
    call's env, the bootstrap variables). Without the task's own, the command had no PATH and Python looked only in
    /bin:/usr/bin: the first RAON run (2026-12-03 13:28Z, run 0c63ab96) failed with
    "No such file or directory: 'foundation-outbox-publisher'" (it is /usr/local/bin's), and the task definition's
    environment (files.task.environment, BATCH_ENTRYPOINT) never reached the command either."""
    with tempfile.TemporaryDirectory(prefix="pipes-") as scratch:
        messages = pathlib.Path(scratch) / "messages"
        messages.touch()
        session = {**os.environ,
                   **{k: v for k, v in env.items() if k not in (CONTEXT_ENV, MESSAGES_ENV)},
                   CONTEXT_ENV: encoded({"data": {"asset_keys": list(asset_keys), "extras": {}}}),
                   MESSAGES_ENV: encoded({"path": str(messages)})}
        completed = run(argv, env=session, check=False)
        lines = [json.loads(line) for line in messages.read_text(encoding="utf-8").splitlines() if line.strip()]
    return report_of(lines, completed.returncode)


def main(argv):
    if len(argv) not in (3, 4, 5):
        sys.exit(f"usage: {argv[0]} <job id> <run id> [<releases> [<listing endpoints>]]")
    import boto3
    from dagster_pipes import open_dagster_pipes

    # Without releases the task is its lane's whole run (`task`, W135); with them, its files' (`files.task`).
    job_id, run_id, releases = argv[1], argv[2], argv[3].split(",") if len(argv) > 3 else None
    platform = collect_lane.contract()
    listing = listing_environment(platform["collect"]["lanes"][job_id], argv[4].split(",") if len(argv) == 5 else None)
    region = platform["region"]
    with open_dagster_pipes() as pipes:
        def launch(command, env):
            return session_launch(command, {**env, **listing}, pipes.asset_keys)

        try:
            result = collect_lane.collect(job_id, run_id, boto3.client("secretsmanager", region_name=region),
                                          boto3.client("ssm", region_name=region),
                                          boto3.client("lambda", region_name=region), print, launch,
                                          files=releases, task=True)
            message = {"outcome": result["outcome"], "seconds": result["seconds"], "ran": True,
                       "state_read": result["state_read"], "state_written": result["state_written"],
                       "summary": result["report"].summary, **{name: getattr(result["report"], name) for name in USED}}
        except (collect_lane.NotReady, collect_lane.RunFailed) as stopped:
            said = stopped.report
            key = "waiting" if isinstance(stopped, collect_lane.NotReady) else "failed"
            message = {key: str(stopped), "ran": said is not None, "summary": None if said is None else said.summary,
                       "code": None if said is None else said.code,
                       **{name: getattr(said, name, None) for name in USED}}
        pipes.report_custom_message(message)


if __name__ == "__main__":
    main(sys.argv)
