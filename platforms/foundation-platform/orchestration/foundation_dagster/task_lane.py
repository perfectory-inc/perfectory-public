"""The ECS tasks a lane has of its own, in images that hold what its run's does not (infra/aws/task-lanes.tf), started through
Dagster Pipes in the run's cluster and network (dagster_aws.pipes.PipesECSClient, as maintenance.py starts its Spark task):

- the lane's whole run (the contract's `collect.lanes.<id>.task`: the tile bakes, the document readers). `run` starts it,
  and `python task_lane.py <job id> <run id>`, its command, is collect_lane.collect in the task itself: the lane's keys are
  vended and renewed there and never pass through RunTask's overrides, and the lane's command runs under a Pipes session of its
  own (a message file, as Dagster's PipesSubprocessClient gives a command launched in the run), whose report is the answer. The
  task ends 0 once it reported; a task that ends otherwise could not report, and its run fails.
- the files a provider gives only through its own download agent (`files.task`: the V-World sweep's RAON archives, on
  X86_64 because the vendor's agent is amd64 only). The plan's command reports them as `task_files` (releases); `task_keys` makes
  them the partitions of the lane's files with the task's `key_prefix`. `bring` starts the task, which puts each file whole into
  the lane's place in the work store (services/foundation-provider-acquisition-worker raon_batch.py), and the run's own files
  command lands them from there: one program writes Bronze and its ledger, and the task holds a key of neither. A plan gives the
  task the contract's count (`files_per_run`); an attended plan run's tag MAX_TASK_FILES_TAG sets another count for that run
  (`plan_environment`), as a backlog's rounds do.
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

# An attended plan run's count of the files its task takes (a whole number), in place of the contract's `files_per_run`.
MAX_TASK_FILES_TAG = "perfectory-platform/max-task-files"
# What an attended plan run that gave its task a backlog set its lane's pool to (`<pool>=<slots>`, W123n).
BACKLOG_WIDTH_TAG = "perfectory-platform/backlog-width"
# The size of the task a run started and waited for, as `ecs/cpu` and its like tell the run's own.
TASK_SIZE_TAG = "perfectory-platform/task-size"
PROGRAM = pathlib.Path(__file__).resolve()
# The Pipes bootstrap variables (dagster-pipes 1.13.27 DAGSTER_PIPES_CONTEXT_ENV_VAR, DAGSTER_PIPES_MESSAGES_ENV_VAR).
CONTEXT_ENV = "DAGSTER_PIPES_CONTEXT"
MESSAGES_ENV = "DAGSTER_PIPES_MESSAGES"


def task_lanes(platform):
    """{job id: lane} of the contract's lanes with a task of their own (collect_lane.task_of)."""
    return {job_id: lane for job_id, lane in platform["collect"]["lanes"].items() if collect_lane.task_of(lane)}


def plan_environment(lane, tags):
    """The count of the files its task takes, for a plan run's command (`<env_prefix>_MAX_TASK_FILES`): the run's tag's,
    or the contract's."""
    declared = files_per_run(lane)
    if declared is None:
        return {}
    count = tags.get(MAX_TASK_FILES_TAG, str(declared))
    if not count.isdigit():
        raise collect_lane.RunFailed(f"the tag {MAX_TASK_FILES_TAG} is not a whole number")
    return {f"{lane['env_prefix']}_MAX_TASK_FILES": count}


def files_per_run(lane):
    """How many of the lane's files one run takes, the contract's `files.task.files_per_run` (the files a plan gives the
    task, W123o); None for a lane without it, whose files run one a run."""
    return lane.get("files", {}).get("task", {}).get("files_per_run")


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


def release(lane, key):
    """The provider release the files partition `key` is of: the key, without the prefix of those a plan gave the task."""
    return key.removeprefix(lane["files"].get("task", {}).get("key_prefix", ""))


def bring_params(platform, lane, network, releases):
    """run_task's parameters for the files' task to bring `releases`: where to put them, and the secret of the provider's
    login, which the task reads itself. `network`: the run's cluster, network and capacity (collect_lane.child_task_kwargs)."""
    task, [login] = lane["files"]["task"], lane["secrets"]
    override = {"name": task["container"],
                "command": [lane["environment"]["AGENT_PREFIX"], collect_lane.source_slot(platform, login), ",".join(releases)],
                "environment": [{"name": name, "value": value}
                                for name, value in collect_lane.work_environment(platform, lane).items()]}
    return {**network, "taskDefinition": task["family"], "overrides": {"containerOverrides": [override]}}


def told_size(context, task):
    """Leaves the size that `task`, the lane's, gives the run's task on the run (TASK_SIZE_TAG)."""
    size = {"cpu": task["cpu"], "memory": task["memory"], "ephemeral_storage_gib": task.get("ephemeral_storage_gib", 21)}
    context.instance.add_run_tags(context.run.run_id, {TASK_SIZE_TAG: json.dumps(size)})


def lane_task_params(lane, job_id, run_id, network, environment):
    """run_task's parameters for a lane whose whole run is its task's (`task`): the lane's command runs there,
    with `environment` (the run's tags read as the collector reads them: an attended bake's reason, the engine's
    log filter), none of it secret; the lane's keys are vended in the task."""
    task = lane["task"]
    override = {"name": task["container"], "command": [task["python"], str(PROGRAM), job_id, run_id],
                "environment": sorted([*version_environment(lane), *({"name": name, "value": value}
                                                                      for name, value in (environment or {}).items())],
                                      key=lambda each: each["name"])}
    return {**network, "taskDefinition": task["family"], "overrides": {"containerOverrides": [override]}}


def version_environment(lane):
    """The lane's code version (collect_lane.code_version) as the task's environment: the task's image (the tile tools')
    holds no baked versions (code_versions.BAKED), so the run, whose image does, gives it."""
    return [{"name": collect_lane.CODE_VERSION_ENV, "value": collect_lane.code_version(lane)}]


# The Report's fields of what the command used (run_usage.measured), as a task's message carries them.
USED = ("peak_rss_kib", "cpu_seconds", "peak_disk_mib", "disk_mib")


def answer(job_id, messages, memory=None, record=None):
    """collect_lane.collect's answer from the task's custom messages (its last), or its NotReady or RunFailed; its
    report holds the command's peak memory and the task's `memory` (MiB), which collect_lane.memory_facts compares, and
    as its `record` the invocation what the command reported came back through (relay)."""
    if not messages:
        raise collect_lane.RunFailed(f"{job_id}: its task reported nothing")
    message = messages[-1]
    report = collect_lane.Report(outcome=message.get("outcome"), waiting=message.get("waiting"),
                                 failed=message.get("failed"), summary=message.get("summary"), code=message.get("code"),
                                 record=record, memory_mib=memory, **{name: message.get(name) for name in USED})
    ran = report if message.get("ran") else None
    if message.get("failed"):
        raise collect_lane.RunFailed(message["failed"], ran)
    if message.get("waiting"):
        raise collect_lane.NotReady(message["waiting"], ran)
    return {"outcome": message["outcome"], "state_read": message.get("state_read"),
            "state_written": message.get("state_written"), "seconds": message.get("seconds"), "report": report}


def listing_environment(lane, endpoints):
    """The files command's listing of only `endpoints`, the ones the plan named for its files (W123n: a files run
    listed every endpoint, 108 s of a RAON file's 270 s), or nothing: then it lists every endpoint."""
    return {f"{lane['env_prefix']}_FILE_ENDPOINTS": ",".join(endpoints)} if endpoints else {}


def started(context, platform, task, params, extras=None):
    """The Pipes invocation of the ended ECS task that `params(network)` name. Pipes reads the log of `task`'s own container,
    which must be named beside an agent's (files.task.agent; dagster-aws 0.29.27 PipesECSClient.run)."""
    import boto3
    from dagster_aws.pipes import PipesCloudWatchMessageReader, PipesECSClient

    region = platform["region"]
    ecs = boto3.client("ecs", region_name=region)
    network = collect_lane.child_task_kwargs(platform, ecs, boto3.resource("ec2", region_name=region))
    client = PipesECSClient(client=ecs, message_reader=PipesCloudWatchMessageReader(
        client=boto3.client("logs", region_name=region)))
    told_size(context, task)
    return client.run(context=context, extras=extras or {}, pipes_container_name=task["container"],
                      run_task_params=params(network))


def bring(context, lane, platform, releases):
    """Has the lane's files' task put `releases` into the work store; {release: why} of those it says did not come."""
    invocation = started(context, platform, lane["files"]["task"],
                         lambda network: bring_params(platform, lane, network, releases))
    return {release: why for message in invocation.get_custom_messages() for release, why in message["missed"].items()}


def run(context, job_id, lane, platform, environment, extras=None):
    """A run of lane `job_id` whose whole command runs in its task (`task`): starts that task, waits for it, and answers as
    collect_lane.collect answers. `extras`: the checks the command reports, as a command launched in the run gets them
    (lanes.py check_names)."""
    invocation = started(context, platform, lane["task"],
                         lambda network: lane_task_params(lane, job_id, context.run.run_id, network, environment), extras)
    return answer(job_id, invocation.get_custom_messages(), lane["task"]["memory"], invocation)


def encoded(value):
    """A Pipes bootstrap parameter: base64 of zlib-compressed JSON."""
    return base64.b64encode(zlib.compress(json.dumps(value).encode("utf-8"))).decode("ascii")


def metadata_text(params, name):
    entry = ((params or {}).get("metadata") or {}).get(name)
    return None if entry is None else str(entry.get("raw_value"))


def report_of(messages, returncode, extras):
    """The command's Report from its Pipes messages, read as lanes.py pipes_launcher reads them: what it waits for from
    the ready check, its outcome and summary from the done check (`extras` names both), or of a session that names none
    from its materialization."""
    checks = {check["check_name"]: check for check in
              (m["params"] for m in messages if m.get("method") == "report_asset_check")}
    ready = checks.get(extras.get("ready_check"))
    waiting = None
    if ready is not None and not ready["passed"]:
        waiting = metadata_text(ready, "waits for") or "an input the command does not name"
    said = checks.get(extras.get("done_check")) or next(
        (m["params"] for m in messages if m.get("method") == "report_asset_materialization"), None)
    summary = ((said or {}).get("metadata") or {}).get("summary")
    failed = None if returncode == 0 else f"the command exited {returncode}"
    return collect_lane.Report(outcome=metadata_text(said, "outcome"), waiting=waiting, failed=failed,
                               summary=None if summary is None else summary["raw_value"],
                               code=None if returncode == 0 else returncode)


def relay(messages, pipes):
    """What the command reported of the run's assets, reported on by the task's own session `pipes`: the run reads it
    as what a command launched there reports (the snapshot and the row account of each table it committed, on which its
    contract step judges and publishes the table; a refused gate). A gate of a table the run did not select is left out,
    as the run would."""
    for params in (m["params"] for m in messages if m.get("method") == "report_asset_check"):
        if params["asset_key"] in pipes.asset_keys:
            pipes.report_asset_check(asset_key=params["asset_key"], check_name=params["check_name"],
                                     passed=params["passed"], severity=params["severity"], metadata=params["metadata"])
    for params in (m["params"] for m in messages if m.get("method") == "report_asset_materialization"):
        pipes.report_asset_materialization(asset_key=params["asset_key"], metadata=params["metadata"],
                                           data_version=params["data_version"])


def session_launch(argv, env, pipes, run=subprocess.run):
    """Runs the command under a Pipes session of its own: its context inline (the assets and the extras of the task's
    session `pipes`), its messages to a file, which `pipes` reports on (relay). Its output is the task's (CloudWatch
    keeps it).

    The command's environment is the task's own, the lane's `env` over it, then the session's, as Dagster's
    PipesSubprocessClient builds it (1.13.27 dagster/_core/pipes/subprocess.py: os.environ, the client's env, the
    call's env, the bootstrap variables): without the task's own, the command has no PATH."""
    with tempfile.TemporaryDirectory(prefix="pipes-") as scratch:
        messages = pathlib.Path(scratch) / "messages"
        messages.touch()
        session = {**os.environ,
                   **{k: v for k, v in env.items() if k not in (CONTEXT_ENV, MESSAGES_ENV)},
                   CONTEXT_ENV: encoded({"data": {"asset_keys": list(pipes.asset_keys),
                                                 "extras": dict(pipes.extras)}}),
                   MESSAGES_ENV: encoded({"path": str(messages)})}
        completed = run(argv, env=session, check=False)
        lines = [json.loads(line) for line in messages.read_text(encoding="utf-8").splitlines() if line.strip()]
    relay(lines, pipes)
    return report_of(lines, completed.returncode, pipes.extras)


def main(argv):
    if len(argv) != 3:
        sys.exit(f"usage: {argv[0]} <job id> <run id>")
    import boto3
    from dagster_pipes import open_dagster_pipes

    job_id, run_id = argv[1:]
    region = collect_lane.contract()["region"]
    with open_dagster_pipes() as pipes:
        try:
            result = collect_lane.collect(job_id, run_id, boto3.client("secretsmanager", region_name=region),
                                          boto3.client("ssm", region_name=region),
                                          boto3.client("lambda", region_name=region), print,
                                          lambda command, env: session_launch(command, env, pipes))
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
