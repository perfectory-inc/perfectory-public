"""The data contract checks of named tables as they stand, by hand: `contract_check_job` (prod-check launch-run's
`tables`; contract contract_check).

A lane's contract step judges a table only after a load that changed it, so rows published by a run that skipped the
step were never judged, and no later run judges them until they change. This run asks the same checks (collect_lane.contract_checks) of the table's `main`, as the checks' reader
principal, which selects every declared table and writes none, and records each verdict as the table's own check, where
its next load finds it. It is an op's job and no run of a lane's assets: it settles nothing and starts no lane."""

import json
import subprocess
from functools import partial

from foundation_dagster import (building_comparison, collect_lane, deals_comparison, document_comparison, door_comparison,
                                free_text_numbers, papers_named, personal_number_count, register_links, shown_files,
                                unplaced_titles)

NAME = "contract_check"
OP = f"{NAME}_judge"
# {table: what a run that names it asks once beside its checks, as ask(read, log)}. Each goes with its module once its
# answer is read.
ONCE = {door_comparison.NUMBERS: door_comparison.ask, unplaced_titles.TITLES: unplaced_titles.ask,
        document_comparison.ASKED_WITH: document_comparison.ask, register_links.REGISTER: register_links.ask,
        personal_number_count.ASKED_WITH: personal_number_count.ask, shown_files.ASKED_WITH: shown_files.ask,
        papers_named.ASKED_WITH: papers_named.ask,
        **deals_comparison.ONCE, **building_comparison.ONCE, **free_text_numbers.ONCE}


def writers():
    """{table: the lane that writes it} of every table a contract step judges."""
    return {table: job_id for job_id, lane in collect_lane.contract()["collect"]["lanes"].items()
            for table in collect_lane.judged_tables(job_id, lane)}


def run_config(lane, args):
    """launch-run's run config of a run of this job (`tables`), else empty; ValueError when `tables` names none it judges
    or is another lane's."""
    if (lane == NAME) != ("tables" in args):
        raise ValueError(f"tables names what {NAME} judges, and is its alone")
    if lane != NAME:
        return {}
    tables = args["tables"]
    if not isinstance(tables, list) or not tables or not all(isinstance(each, str) for each in tables) \
            or not set(tables) <= set(writers()):
        raise ValueError("tables is a list of tables with a data contract that a lane writes")
    return {"ops": {OP: {"config": {"tables": sorted(set(tables))}}}}


def run_tags(platform):
    """Its run's task: its role, under the run path Dagster may pass (infra/aws contract-check.tf), and its size."""
    block = platform[NAME]
    size = platform["collect"]["size_classes"][block["size"]]
    return {
        "ecs/task_overrides": json.dumps({"taskRoleArn": (
            f"arn:aws:iam::{platform['account']['id']}:role{platform['ecs']['run_role_path']}"
            f"{platform['tags']['project']}-{block['role']}")}),
        "ecs/cpu": str(size["cpu"]),
        "ecs/memory": str(size["memory"]),
        "ecs/ephemeral_storage": str(size["ephemeral_storage_gib"]),
        collect_lane.KIND_TAG: NAME,
    }


def contract_check_job(platform, latest_of):
    """The job; `latest_of` is lanes.latest_evaluations."""
    from dagster import AssetCheckEvaluation, AssetCheckSeverity, AssetKey, job, op

    from foundation_dagster import contract_judge  # reads YAML, which the image's code-versions stage has not

    @op(name=OP, pool=NAME, config_schema={"tables": [str]})
    def judge(context):
        import boto3

        parameters = boto3.client("ssm", region_name=platform["region"])
        writer, refused = writers(), []
        for table in context.op_config["tables"]:
            once = ONCE.get(table)
            try:
                found = collect_lane.contract_checks(writer[table], [table], parameters, latest_of(context.instance),
                                                     settings={**collect_lane.engine_log_environment(), **(
                                                         document_comparison.settings()
                                                         if table == document_comparison.ASKED_WITH else {})},
                                                     principal=platform["checks"]["catalog_principal"],
                                                     beside=once and partial(once, log=context.log.info))
            except (contract_judge.NotCounted, subprocess.CalledProcessError) as error:
                # The next table is judged all the same, and the run fails at its end.
                refused.append(f"{table}: {error}")
                continue
            if not found:
                refused.append(f"{table}: the catalog has no such table")
            for _, check, passed, severity, metadata in found:
                context.instance.report_runless_asset_event(AssetCheckEvaluation(
                    asset_key=AssetKey(["iceberg", *table.split(".")]), check_name=check, passed=passed,
                    severity=AssetCheckSeverity(severity), metadata=metadata))
                # The line a person reads through prod-check logs-query.
                context.log.info(f"{NAME}: " + json.dumps({"table": table, "check": check, "passed": passed,
                                                           "severity": severity, **metadata}, ensure_ascii=False))
                if not passed and severity == AssetCheckSeverity.ERROR.value:
                    refused.append(contract_judge.refusal(writer[table], table, check, metadata))
        if refused:
            raise collect_lane.deterministic_failure(context, "; ".join(refused))

    @job(name=f"{NAME}_job", run_tags=run_tags(platform),
         description="Judges the named tables by their data contracts as they stand, by hand; writes no row.")
    def judged():
        judge()

    return judged
