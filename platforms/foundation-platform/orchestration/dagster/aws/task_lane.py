"""A lane whose command runs in an ECS task of its own (root ADR-0170, 2026-12-03 W123h note): the contract's
`collect.lanes.<id>.task`. The one there is the RAON archives' lane, on X86_64 because the vendor's RAON K agent is
amd64 only; the contract names that exception with its reason, and orchestration/tests/test_task_lane.py allows no
other task definition off Graviton.

- `collect(context, job_id, lane, platform)`, in the lane's run (the AWS location's own run task, with the lane's role
  and the lane's size): starts one task of the lane's task definition (infra/aws/task-lanes.tf) through Dagster Pipes
  (dagster_aws.pipes.PipesECSClient, as maintenance.py starts its Spark task), in the run's own cluster and network,
  and answers as collect_lane.collect answers, from the task's one custom message. An attended run's tag MAX_FILES_TAG
  limits that run's files (the measurement of one file before the backlog, coordinator 2026-12-03).
- `python task_lane.py <job id> <run id> [max files]`, the task's command: collect_lane.collect in the task itself, with
  the lane's role (the task's), so the lane's keys are vended and renewed there and never pass through RunTask's
  overrides; the lane's command runs under a Pipes session of its own (a message file, as Dagster's
  PipesSubprocessClient gives the other lanes), whose checks and materialization give its Report. The task ends 0
  once it reported; a task that ends otherwise could not report, and its run fails.
"""

import base64
import json
import pathlib
import subprocess
import sys
import tempfile
import zlib

import collect_lane

# An attended run's limit of files (a positive whole number), which the task passes to the command as
# `<env_prefix>_MAX_FILES`.
MAX_FILES_TAG = "perfectory-platform/max-files"
PROGRAM = pathlib.Path(__file__).resolve()
# The Pipes bootstrap variables (dagster-pipes 1.13.27 DAGSTER_PIPES_CONTEXT_ENV_VAR, DAGSTER_PIPES_MESSAGES_ENV_VAR).
CONTEXT_ENV = "DAGSTER_PIPES_CONTEXT"
MESSAGES_ENV = "DAGSTER_PIPES_MESSAGES"


def task_lanes(platform):
    """{job id: lane} of the contract's lanes that run in a task of their own."""
    return {job_id: lane for job_id, lane in platform["collect"]["lanes"].items() if "task" in lane}


def task_params(platform, lane, job_id, run_id, network, max_files=None):
    """run_task's parameters: the run's cluster and network (`network`, dagster-aws's
    get_task_kwargs_from_current_task) and the lane's task definition, whose role is the lane's."""
    task = lane["task"]
    command = [task["python"], str(PROGRAM), job_id, run_id, *([str(max_files)] if max_files else [])]
    return {**network, "taskDefinition": task["family"],
            "overrides": {"containerOverrides": [{"name": task["container"], "command": command}]}}


def answer(job_id, messages):
    """collect_lane.collect's answer from the task's custom messages (its last), or its NotReady or RunFailed."""
    if not messages:
        raise collect_lane.RunFailed(f"{job_id}: its task reported nothing")
    message = messages[-1]
    report = collect_lane.Report(outcome=message.get("outcome"), waiting=message.get("waiting"),
                                 failed=message.get("failed"), summary=message.get("summary"))
    ran = report if message.get("ran") else None
    if message.get("failed"):
        raise collect_lane.RunFailed(message["failed"], ran)
    if message.get("waiting"):
        raise collect_lane.NotReady(message["waiting"], ran)
    return {"outcome": message["outcome"], "state_read": message.get("state_read"),
            "state_written": message.get("state_written"), "seconds": message.get("seconds"), "report": report}


def collect(context, job_id, lane, platform, extras):
    """One run of task lane `job_id`: its task, and collect_lane.collect's answer from it. `extras` name the checks the
    command reports (definitions.py pipes_launcher's)."""
    import boto3
    from dagster_aws.ecs.tasks import (get_current_ecs_task, get_current_ecs_task_metadata,
                                       get_task_kwargs_from_current_task)
    from dagster_aws.pipes import PipesCloudWatchMessageReader, PipesECSClient

    region = platform["region"]
    ecs = boto3.client("ecs", region_name=region)
    current = get_current_ecs_task_metadata()
    task = get_current_ecs_task(ecs, current.task_arn, current.cluster)
    network = get_task_kwargs_from_current_task(boto3.resource("ec2", region_name=region), current.cluster, task)
    max_files = context.run.tags.get(MAX_FILES_TAG)
    if max_files is not None and not (max_files.isdigit() and int(max_files) > 0):
        raise collect_lane.RunFailed(f"{job_id}: the tag {MAX_FILES_TAG} is not a positive whole number")
    client = PipesECSClient(client=ecs, message_reader=PipesCloudWatchMessageReader(
        client=boto3.client("logs", region_name=region)))
    invocation = client.run(context=context, extras=extras,
                            run_task_params=task_params(platform, lane, job_id, context.run.run_id, network, max_files))
    return answer(job_id, invocation.get_custom_messages())


def encoded(value):
    """A Pipes bootstrap parameter: base64 of zlib-compressed JSON."""
    return base64.b64encode(zlib.compress(json.dumps(value).encode("utf-8"))).decode("ascii")


def metadata_text(params, name):
    entry = ((params or {}).get("metadata") or {}).get(name)
    return None if entry is None else str(entry.get("raw_value"))


def report_of(messages, returncode, extras):
    """The command's Report from its Pipes messages, read as definitions.py pipes_launcher reads its invocation."""
    checks = {m["params"]["check_name"]: m["params"] for m in messages if m.get("method") == "report_asset_check"}
    ready = checks.get(extras.get("ready_check"))
    waiting = None
    if ready is not None and not ready.get("passed"):
        waiting = metadata_text(ready, "waits for") or "an input the command does not name"
    materializations = [m["params"] for m in messages if m.get("method") == "report_asset_materialization"]
    said = checks.get(extras.get("done_check")) or next(iter(materializations), None)
    summary = next((entry["raw_value"] for params in (*checks.values(), *materializations)
                    for name, entry in (params.get("metadata") or {}).items() if name == "summary"), None)
    failed = None if returncode == 0 else f"the command exited {returncode}"
    return collect_lane.Report(outcome=metadata_text(said, "outcome"), waiting=waiting, failed=failed, summary=summary)


def session_launch(argv, env, asset_keys, extras, run=subprocess.run):
    """Runs the command under a Pipes session of its own: its context inline, its messages to a file. Its output is
    the task's (CloudWatch keeps it)."""
    with tempfile.TemporaryDirectory(prefix="pipes-") as scratch:
        messages = pathlib.Path(scratch) / "messages"
        messages.touch()
        session = {**{k: v for k, v in env.items() if k not in (CONTEXT_ENV, MESSAGES_ENV)},
                   CONTEXT_ENV: encoded({"data": {"asset_keys": list(asset_keys), "extras": dict(extras)}}),
                   MESSAGES_ENV: encoded({"path": str(messages)})}
        completed = run(argv, env=session, check=False)
        lines = [json.loads(line) for line in messages.read_text(encoding="utf-8").splitlines() if line.strip()]
    return report_of(lines, completed.returncode, extras)


def main(argv):
    if len(argv) not in (3, 4):
        sys.exit(f"usage: {argv[0]} <job id> <run id> [max files]")
    import boto3
    from dagster_pipes import open_dagster_pipes

    job_id, run_id = argv[1], argv[2]
    max_files = argv[3] if len(argv) == 4 else None
    platform = collect_lane.contract()
    lane = platform["collect"]["lanes"][job_id]
    region = platform["region"]
    with open_dagster_pipes() as pipes:
        def launch(command, env):
            if max_files:
                env = {**env, f"{lane['env_prefix']}_MAX_FILES": max_files}
            return session_launch(command, env, pipes.asset_keys, pipes.extras)

        try:
            result = collect_lane.collect(job_id, run_id, boto3.client("secretsmanager", region_name=region),
                                          boto3.client("lambda", region_name=region), print, launch)
            message = {"outcome": result["outcome"], "seconds": result["seconds"], "ran": True,
                       "state_read": result["state_read"], "state_written": result["state_written"],
                       "summary": result["report"].summary}
        except (collect_lane.NotReady, collect_lane.RunFailed) as stopped:
            said = stopped.report
            key = "waiting" if isinstance(stopped, collect_lane.NotReady) else "failed"
            message = {key: str(stopped), "ran": said is not None, "summary": None if said is None else said.summary}
        pipes.report_custom_message(message)


if __name__ == "__main__":
    main(sys.argv)
