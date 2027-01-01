"""Runs a lane's own Dagster jobs in the code location's image for one of the runs its folder describes (run.py), and holds
it to what it says: the runs and every check pass, the command's summary, and the rows a reader finds after it. A lane by
edition is asked for as the approved plan asks (approved_rebuilds.stages): its listing, an export for each edition that
lacks one, its commit. A lane cut into 시도 is asked for all of them in one run. A run's `code` names the lane's code
version, `past` the older editions a person named for it, `asked` what a person closes or opens, `alone` starts the lane's
last job alone, and `fails` says that it must. `before` are the rows a reader finds before it, and `unmet` the checks by
which a run that ended well says what it waits for. `asks` are what a person asks after it (contract_check.py): the tables
named, and each question with the rows of its answer, none when it must be refused, or the name their answers are kept under
(`keep`)."""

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
    """{table: what a reader finds in it now}, by the publisher as the lane: as `tables` asks, how many rows or their
    named columns."""
    import boto3
    from foundation_dagster import collect_lane, contract_judge

    client = collect_lane.run_catalog_client(boto3.client("ssm"), job_id)
    asked = [(table, f"SELECT {'count(*) AS n' if isinstance(rows, int) else ', '.join(rows[0])} FROM {{current}} ORDER BY ALL", None)
             for table, rows in tables.items()]
    with tempfile.TemporaryDirectory() as work:
        def run(lines, arguments):
            subprocess.run([collect_lane.PUBLISHER, "lakehouse-query", *arguments], input="".join(f"{line}\n" for line in lines),
                           text=True, check=True, env={**os.environ, **client, collect_lane.env_name("LAKEHOUSE_QUERY_WORK"): work,
                                                       collect_lane.ALLOWED_TABLES_ENV: collect_lane.tables_setting(job_id)})
        answers = {answer["table"]: answer for answer in contract_judge.lakehouse(asked, run)}
    return {table: (answers[table]["rows"][0]["n"] if isinstance(rows, int) else answers[table]["rows"])
            if answers[table]["rows"] else answers[table] for table, rows in tables.items()}


def answered(job_id, asks):
    """The rows of each answer to the questions of `asks`, asked in turn as the lane; none of a question refused."""
    import boto3
    from foundation_dagster import collect_lane, contract_check

    return [None if "error" in answer else answer["rows"] for each in asks for answer in contract_check.ask(
        each["tables"], [question for question, _ in each["questions"]], collect_lane.contract(), boto3.client("ssm"),
        each.get("keep"), principal=job_id)]


def jobs(job_id, lane, instance, alone):
    """(the job, its partition) of each run that builds the lane, asked for one after another: an edition is listed by the
    run before it."""
    from foundation_dagster import collect_lane, edition_lane, lanes

    if edition_lane.by_edition(lane) and not alone:
        yield edition_lane.stage_job(job_id, edition_lane.EDITIONS), None
        version = lanes.lane_code_version(job_id, lane, collect_lane.lakekeeper_declaration())
        for edition in edition_lane.unexported(instance, job_id, version):
            yield edition_lane.stage_job(job_id, edition_lane.EXPORTS), edition
    yield lanes.lane_job_name(job_id), None


def main(job_id, number):
    from foundation_dagster import alerts, code_versions, collect_lane, public_closing

    expected = json.loads((SHARED / "runs.json").read_text(encoding="utf-8"))[number - 1]
    dagster_aws.pipes.PipesECSClient = TaskOfTheHost
    # The image holds a version of each lane by its entry in the contract, and ours has this run's settings in it.
    code_versions.of = lambda _: expected.get("code", "e2e")
    collect_lane.child_task_kwargs = lambda *_: {}
    from foundation_dagster.definitions import defs

    lane, storage = collect_lane.contract()["collect"]["lanes"][job_id], SHARED / "dagster"
    storage.mkdir(exist_ok=True)
    tags = {collect_lane.APPROVED_TAG: "e2e", collect_lane.PAST_EDITIONS_TAG: ",".join(expected.get("past", [])),
            **(collect_lane.every_sido(collect_lane.contract()) if collect_lane.cut_into_sido(job_id, lane) else {})}
    before = found(job_id, expected["before"]) if "before" in expected else None
    success, checks, summary = True, [], {}
    # Dagster's usage statistics go to its makers, by way of a home folder this container's user has not.
    quiet = {"telemetry": {"enabled": False}}
    with dagster.DagsterInstance.local_temp(str(storage), overrides=quiet) as instance:
        for name, partition in jobs(job_id, lane, instance, expected.get("alone", False)):
            # Dagster runs no partitioned job in process while it carries what starts it.
            result = defs.resolve_job_def(name)._copy(_automation_condition=None).execute_in_process(
                instance=instance, raise_on_error=False, partition_key=partition, tags=tags,
                run_config=public_closing.run_config(job_id, expected.get("asked", {})))
            print(f"lanes: {job_id} run {number}: {name} {partition or ''} success {result.success}", flush=True)
            success = result.success
            checks += [event.asset_check_evaluation_data for event in result.all_events
                       if event.event_type_value == "ASSET_CHECK_EVALUATION"]
            if not success:
                break
        summary = next((event.materialization.metadata["summary"].value for event in result.get_asset_materialization_events()
                        if "summary" in event.materialization.metadata), {})
    failed = sorted((check.check_name, check.asset_key.to_user_string(),
                     str({name: value.value for name, value in check.metadata.items()}))
                    for check in checks if not check.passed and alerts.NOT_JUDGED not in check.metadata)
    fails = expected.get("fails", False)
    said = {name: summary.get(name) for name in expected.get("summary", {})}
    rows = found(job_id, expected["rows"]) if success != fails else {}
    asks = expected.get("asks", [])
    answers = answered(job_id, asks) if success else []
    print(f"lanes: {job_id} run {number}: success {success}, checks {len(checks)}, said {said}, rows {rows}, answers {answers}", flush=True)
    if (success == fails or ([name for name, *_ in failed] != expected.get("unmet", []) and not fails)
            or said != expected.get("summary", {}) or rows != expected["rows"] or before != expected.get("before")
            or answers != [rows for each in asks for _, rows in each["questions"]]):
        print(f"lanes: {job_id} run {number}: expected {expected}; before it {before}; checks that failed: {failed}", flush=True)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1], int(sys.argv[2])))
