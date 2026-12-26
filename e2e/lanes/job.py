"""Runs a lane's own Dagster job in the code location's image, once for each run its folder describes (run.py), and holds
each to what it says: the run and every check pass, the command's summary, and the rows a reader finds after it."""

import json
import os
import pathlib
import subprocess
import sys
import tempfile
import time

import dagster
import dagster_aws.pipes
from dagster import PipesEnvContextInjector, PipesFileMessageReader, open_pipes_session
from dagster._core.pipes.client import PipesClientCompletedInvocation

SHARED = pathlib.Path("/shared")


class TaskOfTheHost:
    """dagster_aws's PipesECSClient, its task a container run.py starts and its messages a file, not CloudWatch's lines."""

    def __init__(self, **_):
        pass

    def run(self, *, context, extras, pipes_container_name, run_task_params):
        [container] = run_task_params["overrides"]["containerOverrides"]
        assert container["name"] == pipes_container_name
        name = f"{time.time_ns()}"
        messages = SHARED / f"{name}.messages"
        messages.touch()
        messages.chmod(0o666)
        with open_pipes_session(context=context, extras=extras, context_injector=PipesEnvContextInjector(),
                                message_reader=PipesFileMessageReader(str(messages))) as session:
            asked = SHARED / f"{name}.asked"
            asked.write_text(json.dumps({"command": container["command"], "environment": {
                **{each["name"]: each["value"] for each in container["environment"]}, **session.get_bootstrap_env_vars()}}))
            asked.rename(SHARED / f"{name}.task")
            while not (ended := SHARED / f"{name}.ended").exists():
                time.sleep(0.5)
            time.sleep(0.5)
            if ended.read_text() != "0":
                raise RuntimeError(f"the task ended with {ended.read_text()}")
        return PipesClientCompletedInvocation(session)


def found(job_id, tables):
    """{table: how many current rows of it a reader finds}, by the publisher as the lane."""
    import boto3
    from foundation_dagster import collect_lane, contract_judge

    client = collect_lane.run_catalog_client(boto3.client("ssm"), job_id)
    with tempfile.TemporaryDirectory() as work:
        def run(lines, arguments):
            subprocess.run([collect_lane.PUBLISHER, "lakehouse-query", *arguments], input="".join(f"{line}\n" for line in lines),
                           text=True, check=True, env={**os.environ, **client, collect_lane.env_name("LAKEHOUSE_QUERY_WORK"): work,
                                                       collect_lane.ALLOWED_TABLES_ENV: collect_lane.tables_setting(job_id)})
        answers = contract_judge.lakehouse([(table, "SELECT count(*) AS n FROM {current}", None) for table in tables], run)
    return {answer["table"]: answer["rows"][0]["n"] if answer["rows"] else answer for answer in answers}


def main(job_id):
    from foundation_dagster import alerts, code_versions, collect_lane, lanes

    dagster_aws.pipes.PipesECSClient = TaskOfTheHost
    # The image holds a version of each lane by its entry in the contract, and ours has this run's settings in it.
    code_versions.of = lambda _: "e2e"
    collect_lane.child_task_kwargs = lambda *_: {}
    from foundation_dagster.definitions import defs

    job, instance, wrong = defs.resolve_job_def(lanes.lane_job_name(job_id)), dagster.DagsterInstance.ephemeral(), []
    for number, expected in enumerate(json.loads((SHARED / "runs.json").read_text(encoding="utf-8")), 1):
        result = job.execute_in_process(instance=instance, raise_on_error=False, tags={collect_lane.APPROVED_TAG: "e2e"})
        checks = [event.asset_check_evaluation_data for event in result.all_events
                  if event.event_type_value == "ASSET_CHECK_EVALUATION"]
        failed = [f"{check.asset_key.to_user_string()} {check.check_name}: "
                  f"{({name: value.value for name, value in check.metadata.items()})}"
                  for check in checks if not check.passed and alerts.NOT_JUDGED not in check.metadata]
        summary = next((event.materialization.metadata["summary"].value for event in result.get_asset_materialization_events()
                        if "summary" in event.materialization.metadata), {})
        said = {name: summary.get(name) for name in expected["summary"]}
        rows = found(job_id, expected["rows"]) if result.success else {}
        print(f"lanes: {job_id} run {number}: success {result.success}, checks {len(checks)}, said {said}, rows {rows}", flush=True)
        if not result.success or failed or said != expected["summary"] or rows != expected["rows"]:
            wrong.append(f"run {number}: expected {expected}; checks that failed: {failed}")
            break
    print("\n".join(f"lanes: {job_id} {each}" for each in wrong), flush=True)
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1]))
