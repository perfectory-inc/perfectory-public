"""A Silver lane whose source comes in editions (contract `collect.lanes.<id>.editions`): each edition is
exported in a Dagster dynamic partition of its own, one run (one task) each, and the lane's tables commit the exported
editions in their order. Dagster holds which editions there are, which exported, what failed and what to retry; the
command holds no pool and no loop over editions (W144: the land lanes' regions pool and edition loop).

- `silver/<job>/editions`: the editions the lane's table lacks, oldest first (the command's step `editions`); one older
  than those it holds only when the run names it. Each becomes a partition of the exports (only added). Started as every load: its inputs' data version or its code changed
  (definitions.start_condition).
- `silver/<job>/exports`, one dynamic partition per edition (`<job>_editions`): one edition's handoffs in the work
  store (step `export`). Started when its partition is new (on_missing), and again at the waiting cron's tick after
  its run failed. No pool: the editions export side by side, each in its own task.
- the lane's tables (definitions.lane_definitions, in the lane's pool): step `commit`, after every export
  (AllPartitionMapping), started when one changes. It commits, oldest first, each edition the table lacks whose export
  materialized (`<prefix>_EXPORTED`: {edition: {rows, rejected_row_reasons, unread_values}}); the first without one ends the run, so no edition is committed
  before an older one.

A code change of the lane (code_change.py) goes the same way: under the owner's approval the editions step is given the
new code version, so it lists what that version owes, those export again and the tables commit them. The approved plan
asks for the three in turn (approved_rebuilds.stages) and a hand run launches them one by one (prod_check launch-run). A
handoff and an export's record are the code version's that made them (silver_refresh lane.rs `under`, lanes.lane_code_version):
neither an export nor a commit takes another version's, though it lives a week in the work store.
"""

import hashlib
import json

from dagster import (AllPartitionMapping, AssetDep, AssetKey, AssetRecordsFilter, AutomationCondition,
                     AutomationConditionSensorDefinition, DataVersion, DynamicPartitionsDefinition,
                     MaterializeResult, asset, define_asset_job)

from dagster._core.definitions.data_version import CODE_VERSION_TAG

from foundation_dagster import code_change
from foundation_dagster import collect_lane
from foundation_dagster import instigators
from foundation_dagster.collect_lane import EDITIONS, EXPORTS, by_edition

# The metadata an export's materialization records: the rows it converted (None: a handoff was already there), its
# handoffs, the rows its regions read and rejected, by reason, and the cells they read (the commit's row account); the
# editions asset's: the editions the table lacked and the environment of the rebuild it listed them under.
ROWS, HANDOFFS, REJECTED, UNREAD, REBUILD = "rows", "handoffs", "rejected_row_reasons", "unread_values", "rebuild"


def editions_key(job_id):
    return AssetKey(["silver", job_id, EDITIONS])


def exports_key(job_id):
    return AssetKey(["silver", job_id, EXPORTS])


def partitions(job_id):
    """The lane's editions: one dynamic partition each, only added (an edition loaded stays one)."""
    return DynamicPartitionsDefinition(name=f"{job_id}_editions")


def step_environment(lane, step, **settings):
    """The command's step and its settings, under the lane's prefix (silver_refresh.rs LandStep)."""
    prefix = lane["env_prefix"]
    return {f"{prefix}_STEP": step, **{f"{prefix}_{name.upper()}": value for name, value in settings.items()}}


def commit_deps(job_id):
    """What the lane's tables depend on: every edition's export."""
    return [AssetDep(exports_key(job_id), partition_mapping=AllPartitionMapping())]


def digest(value):
    return hashlib.sha256(json.dumps(value, sort_keys=True).encode("utf-8")).hexdigest()


def stage_job(job_id, step):
    """The name of the job of lane `job_id`'s EDITIONS or EXPORTS."""
    return f"{job_id}_{step}"


def latest(instance, key, partition=None):
    """`key`'s (or its `partition`'s) last materialization; None without one."""
    records = instance.fetch_materializations(
        AssetRecordsFilter(asset_key=key, asset_partitions=None if partition is None else [partition]), limit=1).records
    return records[0].asset_materialization if records else None


def said(instance, job_id, name):
    """What the last editions run recorded as `name`; None without one."""
    last = latest(instance, editions_key(job_id))
    value = (last.metadata if last else {}).get(name)
    return value.value if value is not None else None


def listed(instance, job_id):
    """The editions the table lacked at the last editions run, oldest first."""
    return said(instance, job_id, EDITIONS) or []


def unexported(instance, job_id, version):
    """The listed editions a commit still waits for: those without an export at `version`."""
    done = exported(instance, job_id, version)
    return [edition for edition in listed(instance, job_id) if edition not in done]


def exported(instance, job_id, version):
    """{edition: {rows, rejected_row_reasons, unread_values}} of each edition the table lacked at the last editions run whose export materialized at the
    exports' code version `version`: what a commit may commit. An export of another version is not one: other code
    wrote its handoffs, and they may be gone. An edition the table holds is not read again."""
    found = {}
    for edition in listed(instance, job_id):
        export = latest(instance, exports_key(job_id), edition)
        if export is None or HANDOFFS not in export.metadata or (export.tags or {}).get(CODE_VERSION_TAG) != version:
            continue
        told = {name: export.metadata[name].value for name in (ROWS, REJECTED, UNREAD) if name in export.metadata}
        found[edition] = {ROWS: None, REJECTED: {}, UNREAD: {}, **told}
    return found


def commit_environment(instance, job_id, lane, version):
    """The lane run's step: `commit` of the editions exported at `version` (lanes.lane_code_version), for a lane by edition;
    nothing for another lane."""
    if not by_edition(lane):
        return {}
    return step_environment(lane, "commit", exported=json.dumps(exported(instance, job_id, version), sort_keys=True))


def export_condition():
    """A new partition exports (on_missing); a failed one again when its editions are listed again (the lane's inputs
    changed), never on a clock: a passing failure was retried in its run (step_failure), and one that would meet the
    same stop must not run every quarter hour (W145). A change of the exports' code version (a declared rebuild of the
    lane's table, lanes.lane_code_version) exports nothing by itself: every edition again is a national run, which a person
    starts with the owner's approval (owner 2026-12-17, definitions.APPROVED_TAG)."""
    retry = (AutomationCondition.execution_failed() & AutomationCondition.any_deps_updated()
             & ~AutomationCondition.in_progress()).with_label("failed_and_listed_again")
    return (AutomationCondition.on_missing() | retry).with_label("new_or_failed_listed_again")


def definitions(job_id, lane, platform, job_list, deps, version, rebuild, started, launcher, retry_policy):
    """The editions and exports assets of lane `job_id`, their automation sensor and their jobs, in their order. `deps` are the lane's
    inputs; `version` their code version, its tables' (lanes.lane_code_version); `rebuild(context)` the environment of the code version an
    approved run rebuilds under ({} for any other, None while the lane is held); `started` the editions' condition (definitions.start_condition);
    `launcher(context, key)` the Pipes launcher of a step (definitions.pipes_launcher), `retry_policy` every lane
    step's."""
    group = collect_lane.kind(job_id, lane, job_list)
    parts = partitions(job_id)
    owed_key, export_key = editions_key(job_id), exports_key(job_id)

    def run(context, key, environment):
        import boto3

        region = platform["region"]
        launch = launcher(context, key)
        try:
            return collect_lane.collect(
                job_id, context.run.run_id, boto3.client("secretsmanager", region_name=region),
                boto3.client("ssm", region_name=region), boto3.client("lambda", region_name=region), context.log.info,
                lambda argv, env: launch(argv, {**env, **collect_lane.engine_log_environment(), **environment}))
        except (collect_lane.NotReady, collect_lane.RunFailed) as error:
            # Both steps are idempotent (an export finds its handoffs in the work store), so a failure retries in the
            # run as a collector's does, unless it would meet the same stop (collect_lane.retried_in_run, W145).
            raise collect_lane.step_failure(context, job_id, key.path[-1], error, load=False) from None

    def held(context):
        """Whether the step waits for the owner's approval of the lane's new code. It then yields nothing: a None returned
        for an optional output materializes the asset (1.13.27), which would settle the new code."""
        if rebuild(context) is not None:
            return False
        text = "held: its new code version needs the owner's approval"
        context.log.warning(f"{job_id}: {text}")
        code_change.refuse_in_plan(context, job_id, text)
        return True

    @asset(key=owed_key, group_name=group, deps=deps, code_version=version, retry_policy=retry_policy, output_required=False,
           automation_condition=started, kinds={"iceberg"},
           description=f"The editions {job_id}'s table lacks, oldest first: each a partition of its exports.")
    def editions(context):
        if held(context):
            return
        under = rebuild(context)
        # The older editions a person named for this run are listed with the new ones (collect_lane.PAST_EDITIONS_TAG).
        answer = run(context, owed_key, {**step_environment(lane, EDITIONS), **under,
                                         **collect_lane.attended_environment(lane, context.run.tags)})
        summary = answer["report"].summary or {}
        owed = summary.get(EDITIONS)
        if not isinstance(owed, list):
            raise collect_lane.deterministic_failure(context, f"{job_id}: the editions step reported {summary!r}")
        known = set(context.instance.get_dynamic_partitions(parts.name))
        added = [edition for edition in owed if edition not in known]
        if added:
            context.instance.add_dynamic_partitions(parts.name, added)
            context.log.info(f"{job_id}: new editions {added}")
        # What the lane's one table lacks and no run can list yet (alerts.behind_loads tells it after a day).
        lacks = ", ".join(sum((summary.get(collect_lane.LEFT_OUT) or {}).values(), []))
        yield MaterializeResult(data_version=DataVersion(digest(owed)),
                                metadata={EDITIONS: owed, REBUILD: under, "added": added, "outcome": answer["outcome"],
                                          **({collect_lane.LEFT_OUT: lacks} if lacks else {})})

    @asset(key=export_key, group_name=group, partitions_def=parts, deps=[owed_key], code_version=version,
           retry_policy=retry_policy, automation_condition=export_condition(), kinds={"parquet"}, output_required=False,
           description=f"One edition of {job_id} exported to the work store, in its own task.")
    def exports(context):
        if held(context):
            return
        edition = context.partition_key
        # Which daily changes an edition holds is told by what the table lacks (silver_refresh land.rs `change_releases`),
        # so it is read under the rebuild it was listed under, whoever started this run.
        answer = run(context, export_key, {**step_environment(lane, "export", edition=edition),
                                           **(said(context.instance, job_id, REBUILD) or {})})
        summary = answer["report"].summary or {}
        if summary.get("edition") != edition or not summary.get(HANDOFFS):
            raise collect_lane.deterministic_failure(context, f"{job_id}: the export of {edition} reported {summary!r}")
        reported = {ROWS: summary.get(ROWS), HANDOFFS: summary[HANDOFFS]}
        # The same handoffs and rows are the same version: a retry that found them starts no commit.
        yield MaterializeResult(data_version=DataVersion(digest({"edition": edition, **reported})),
                                metadata={**reported, REJECTED: summary.get(REJECTED) or {},
                                          UNREAD: summary.get(UNREAD) or {}, "outcome": answer["outcome"]})

    tags = collect_lane.run_tags(platform, job_id, lane, job_list)
    sensor = AutomationConditionSensorDefinition(
        f"{job_id}_editions_automation", target=[owed_key, export_key], run_tags=tags,
        default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description=f"Lists {job_id}'s editions and exports each new one with the lane's run tags.")
    jobs = [define_asset_job(stage_job(job_id, step), selection=[key], run_tags=tags, description=text)
            for step, key, text in (
                (EDITIONS, owed_key, f"Lists the editions {job_id} owes, by hand or for the approved plan."),
                (EXPORTS, export_key, f"Exports an edition of {job_id}, by hand or for the approved plan."))]
    return [editions, exports], sensor, jobs
