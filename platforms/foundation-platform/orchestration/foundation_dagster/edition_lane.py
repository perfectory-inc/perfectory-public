"""A Silver lane whose source comes in editions (contract `collect.lanes.<id>.editions`): each edition is
exported in a Dagster dynamic partition of its own, one run (one task) each, and the lane's tables commit the exported
editions in their order. Dagster holds which editions there are, which exported, what failed and what to retry; the
command holds no pool and no loop over editions (W144: the land lanes' regions pool and edition loop).

- `silver/<job>/editions`: the editions the lane's table lacks, oldest first (the command's step `editions`). Each
  becomes a partition of the exports (only added). Started as every load: its inputs' data version or its code changed
  (definitions.start_condition).
- `silver/<job>/exports`, one dynamic partition per edition (`<job>_editions`): one edition's handoffs in the work
  store (step `export`). Started when its partition is new (on_missing), and again at the waiting cron's tick after
  its run failed. No pool: the editions export side by side, each in its own task.
- the lane's tables (definitions.lane_definitions, in the lane's pool): step `commit`, after every export
  (AllPartitionMapping), started when one changes. It commits, oldest first, each edition the table lacks whose export
  materialized (`<prefix>_EXPORTED`: {edition: {rows, rejected_row_reasons}}); the first without one ends the run, so no edition is committed
  before an older one.
"""

import hashlib
import json

from dagster import (AllPartitionMapping, AssetDep, AssetKey, AssetRecordsFilter, AutomationCondition,
                     AutomationConditionSensorDefinition, DataVersion, DynamicPartitionsDefinition,
                     MaterializeResult, asset, define_asset_job)

from dagster._core.definitions.data_version import CODE_VERSION_TAG

from foundation_dagster import collect_lane
from foundation_dagster import findings
from foundation_dagster import instigators

EDITIONS, EXPORTS = "editions", "exports"
# The metadata an export's materialization records: the rows it converted (None: a handoff was already there), its
# handoffs and the rows its regions read and rejected, by reason (the commit's row account); the editions asset's: the
# editions the table lacked.
ROWS, HANDOFFS, REJECTED = "rows", "handoffs", "rejected_row_reasons"


def by_edition(lane):
    """Whether the lane's source comes in editions it exports in partitions (contract `editions`)."""
    return bool(lane.get("editions"))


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


def latest(instance, key, partition=None):
    """`key`'s (or its `partition`'s) last materialization; None without one."""
    records = instance.fetch_materializations(
        AssetRecordsFilter(asset_key=key, asset_partitions=None if partition is None else [partition]), limit=1).records
    return records[0].asset_materialization if records else None


def exported(instance, job_id, version):
    """{edition: {rows, rejected_row_reasons}} of each edition the table lacked at the last editions run whose export materialized at the
    exports' code version `version`: what a commit may commit. An export of an older version (before a rebuild) is not
    one: its handoffs may be gone, and its edition is exporting again. An edition the table holds is not read again."""
    listed = latest(instance, editions_key(job_id))
    owed = (listed.metadata if listed else {}).get(EDITIONS)
    found = {}
    for edition in (owed.value if owed is not None else []):
        export = latest(instance, exports_key(job_id), edition)
        if export is None or HANDOFFS not in export.metadata or (export.tags or {}).get(CODE_VERSION_TAG) != version:
            continue
        rows, rejected = export.metadata.get(ROWS), export.metadata.get(REJECTED)
        found[edition] = {"rows": rows.value if rows is not None else None,
                          "rejected_row_reasons": rejected.value if rejected is not None else {}}
    return found


def commit_environment(instance, job_id, lane, version):
    """The lane run's step: `commit` of the editions exported at `version` (export_version), for a lane by edition;
    nothing for another lane."""
    if not by_edition(lane):
        return {}
    return step_environment(lane, "commit", exported=json.dumps(exported(instance, job_id, version), sort_keys=True))


def export_condition():
    """A new partition exports (on_missing); a failed one again when its editions are listed again (the lane's inputs
    changed), never on a clock: a passing failure was retried in its run (step_failure), and one that would meet the
    same stop must not run every quarter hour (W145). A change of the exports' code version (a declared rebuild of the
    lane's table, export_version) exports nothing by itself: every edition again is a national run, which a person
    starts with the owner's approval (owner 2026-12-17, definitions.APPROVED_TAG)."""
    retry = (AutomationCondition.execution_failed() & AutomationCondition.any_deps_updated()
             & ~AutomationCondition.in_progress()).with_label("failed_and_listed_again")
    return (AutomationCondition.on_missing() | retry).with_label("new_or_failed_listed_again")


def export_version(tables, rebuilds):
    """The exports' code version: the declared rebuilds of the lane's tables (collect_lane.rebuilds), so a table made
    again, empty, has every edition exported again for its replay (the handoffs live a week, contract
    collect.work_store), and no other release re-exports what the table holds."""
    return digest(["editions", *sorted(filter(None, (rebuilds.get(table) for table in tables)))])


def definitions(job_id, lane, platform, job_list, deps, versions, started, launcher, retry_policy):
    """The editions and exports assets of lane `job_id`, their automation sensor and their job. `deps` are the lane's
    inputs; `versions` (editions, exports) their code versions: the editions' is its tables' (a table made again lists
    every edition again), the exports' export_version; `started` the editions' condition
    (definitions.start_condition);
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

    @asset(key=owed_key, group_name=group, deps=deps, code_version=versions[0], retry_policy=retry_policy,
           automation_condition=started, kinds={"iceberg"}, check_specs=findings.specs(owed_key, lane["command"]),
           description=f"The editions {job_id}'s table lacks, oldest first: each a partition of its exports.")
    def editions(context):
        answer = run(context, owed_key, step_environment(lane, EDITIONS))
        owed = (answer["report"].summary or {}).get(EDITIONS)
        if not isinstance(owed, list):
            raise collect_lane.deterministic_failure(context, f"{job_id}: the editions step reported {answer['report'].summary!r}")
        known = set(context.instance.get_dynamic_partitions(parts.name))
        added = [edition for edition in owed if edition not in known]
        if added:
            context.instance.add_dynamic_partitions(parts.name, added)
            context.log.info(f"{job_id}: new editions {added}")
        return MaterializeResult(data_version=DataVersion(digest(owed)),
                                 metadata={EDITIONS: owed, "added": added, "outcome": answer["outcome"]},
                                 check_results=findings.results(owed_key, answer["report"].summary))

    @asset(key=export_key, group_name=group, partitions_def=parts, deps=[owed_key], code_version=versions[1],
           retry_policy=retry_policy, automation_condition=export_condition(), kinds={"parquet"},
           description=f"One edition of {job_id} exported to the work store, in its own task.")
    def exports(context):
        edition = context.partition_key
        answer = run(context, export_key, step_environment(lane, "export", edition=edition))
        summary = answer["report"].summary or {}
        if summary.get("edition") != edition or not summary.get(HANDOFFS):
            raise collect_lane.deterministic_failure(context, f"{job_id}: the export of {edition} reported {summary!r}")
        reported = {ROWS: summary.get(ROWS), HANDOFFS: summary[HANDOFFS]}
        # The same handoffs and rows are the same version: a retry that found them starts no commit.
        return MaterializeResult(data_version=DataVersion(digest({"edition": edition, **reported})),
                                 metadata={**reported, REJECTED: summary.get(REJECTED) or {},
                                           "outcome": answer["outcome"]})

    tags = collect_lane.run_tags(platform, job_id, lane, job_list)
    sensor = AutomationConditionSensorDefinition(
        f"{job_id}_editions_automation", target=[owed_key, export_key], run_tags=tags,
        default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description=f"Lists {job_id}'s editions and exports each new one with the lane's run tags.")
    job = define_asset_job(f"{job_id}_exports_job", selection=[export_key], run_tags=tags,
                           description=f"Exports an edition of {job_id} by hand with the lane's run tags.")
    return [editions, exports], sensor, job
