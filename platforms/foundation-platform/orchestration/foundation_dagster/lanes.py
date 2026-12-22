"""The AWS code location: Dagster on ECS, and the collectors that have moved in.

Every collector here is made by one factory from its lane in the contract (collect.lanes), which the location's one
Component (components.ContractLanes, definitions.py its entry) calls; collect_lane.py runs it:

- it starts by its condition, never by a plain schedule: the tick of its beat (schedule.py), kept
  until it is handled, and only when no run of it is in progress; a load (`started_by: inputs`, a
  Silver or Gold lane) starts when a lane here that produces its inputs changes its data version (eager() with
  data_version_changed() for its inputs' update, §1-2 and its 2026-12-02 addendum), its assets are the tables it
  writes (`iceberg/<namespace>/<table>`), and a collector that has not run yet does not hold it
  back; a new or missing lane starts on its first evaluation, with no hand start (W109f);
- its own automation sensor carries its run's tags: the lane's role and size class, and the kind and lane tags
  (labels, the run queue limits by neither); it is evaluated every
  `dagster.automation.minimum_interval_seconds` of the contract, not Dagster's 30 s: a tick costs the same for every
  lane, so its count is what grows with lanes;
- one run of a lane at a time, whatever starts it: the lane's asset op is in the Dagster pool
  named for the lane, or for the login it signs in with (one run of the login's lanes at a time), and the instance gives every pool one slot (dagster.yaml `concurrency.pools`), so a second
  run of a lane waits in the queue, be it the sensor's, a backfill's or one started in the UI;
- a person starts a lane by its job, `<lane>_job`, which carries the same run tags; a run
  started from the asset graph has none, so it has no lane role and fails at its first read (the pool still holds
  it);
- a run whose command ran materializes the lane's assets, at a data version that changes only when it wrote
  something new: the run's id then, else the asset's previous version (under Dagster Pipes
  every run materializes, so "nothing new" is an unchanged data version); a run that read its
  source to the end also reports the check `collected` passed; a lane that asked nothing because it is not ready
  (vendor inert, a source key not placed, no state to start from, or its command said so) reports `ready` failed
  and names what it waits for;
- the command runs under a Dagster Pipes session (W119c; Dagster's open_pipes_session, launched as its
  PipesSubprocessClient launches): it reports those checks and its materializations itself, with its run summary as
  their metadata (foundation_publisher_core::pipes); the step adds the run's own facts (the state read and written,
  the seconds) and the data version, and reports what the command did not; what a command that failed reported
  stands beside the step's own verdict (addendum 2026-12-09 on stage 5); a stopped run forwards the
  stop to the command, so the step still saves the lane's state (contract dagster.pipes);
- a load's tables carry the checks of the acceptance gates the gate list names them for (its
  addendum on stage 5), blocking when the gate's severity is an error: the command reports each verdict where it
  judges it, so a refused gate is a failed check of the table and its run fails;
- a collector of a source that drops what ended is held to its reads: the same `source_read/<job>`
  asset and bound as on the host (source_read_checks), here with a FreshnessPolicy the daemon evaluates, so no
  schedule starts a task to check it; alerts.py reports a FAIL;
- a load's tables are held to their data contracts: one blocking check per rule of each table's
  contract (contract_rules.py), run in the load's own run after it materializes (a run that wrote nothing, its
  tables at their previous data version, skips them), so a failure fails the run and alerts.py's run failure alarm
  reports it (W109f);
- each table of the Lakekeeper catalog is maintained by Iceberg's own procedures the day it changed (maintenance.py);
- the masked-lot models are trained only when prod-check launch-training backfills them, a 시도 at a time (matching.py);
- a lane whose contract has `files` (the HUB titles collector) runs its plan at its beat and adds the plan's provider
  files as the dynamic partitions of `collect/<job>/files`; on_missing() starts a run of each new one, which records
  each file as its partition with its Bronze object, and Dagster's run retries run a failed one again
  (2026-12-03 W101e note: the JobBus's lease and attempts are Dagster's partitions and retries);
- a lane whose files have a `task` (the V-World sweep's RAON archives) has its
  plan add those files (`task_files`) as partitions with the task's key prefix, and its files step runs them in that
  ECS task, started through Pipes (task_lane.py): the one step off Graviton the contract names. An attended plan run's
  tag task_lane.MAX_TASK_FILES_TAG limits the files that plan gives the task;
- a lane whose `files` state `unfetched_within_hours` (the V-World sweep) is held to what Bronze lacks of what it
  lists (the host's "listed but not in Bronze" page, gone with the host's sweep in #1949): its plan
  reports per source the files Bronze lacks, whatever its limits, with the oldest provider date among them, and the
  plan's blocking check `unfetched` fails when one is older than the bound (`unfetched_result`), so its run fails
  and alerts.py's run failure alarm reports it, as a load's contract check does.
"""

import datetime
import hashlib
import json
import os
import pathlib
import signal
import subprocess

from dagster import (AssetCheckKey, AssetCheckResult, AssetSelection, AssetCheckSeverity, AssetCheckSpec, AssetKey, MetadataValue,
                     AssetMaterialization, AssetPartitionStatus, AssetSpec, AutomationCondition,
                     AutomationConditionSensorDefinition,
                     Backoff, BackfillPolicy, DagsterExecutionInterruptedError, DagsterRunStatus, DataVersion,
                     Definitions, DynamicPartitionsDefinition, Failure, FreshnessPolicy, Jitter,
                     MaterializeResult, Output, PipesTempFileContextInjector, PipesTempFileMessageReader, RetryPolicy, RunRequest,
                     RunsFilter, SkipReason, TableColumn, TableColumnConstraints, TableSchema,
                     define_asset_job, job as dagster_job, multi_asset, multi_asset_check, op, open_pipes_session, sensor)
# The tag a materialization carries its data version in; every materialization has one (dagster 1.13.27 exports the
# name from no public module).
from dagster._core.definitions.data_version import (DATA_VERSION_TAG, extract_data_provenance_from_entry,
                                                    extract_data_version_from_entry)
from dagster._core.storage.asset_check_execution_record import (COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES,
                                                                AssetCheckExecutionRecordStatus)
# The smallest interval of a cron, the bound Dagster's cron freshness policy holds its lower bound to.
from dagster._utils.schedules import get_smallest_cron_interval

HERE = pathlib.Path(__file__).resolve().parent
from foundation_dagster import alerts  # noqa: E402
from foundation_dagster import audit  # noqa: E402
from foundation_dagster import code_change  # noqa: E402
from foundation_dagster import collect_lane  # noqa: E402
from foundation_dagster import instigators  # noqa: E402
from foundation_dagster import contract_rules  # noqa: E402
from foundation_dagster import edition_lane  # noqa: E402
from foundation_dagster import findings  # noqa: E402
from foundation_dagster import maintenance  # noqa: E402
from foundation_dagster import matching  # noqa: E402
from foundation_dagster import service_redeploy  # noqa: E402
from foundation_dagster import observed  # noqa: E402
from foundation_dagster import operator_requests  # noqa: E402
from foundation_dagster import member_standing  # noqa: E402
from foundation_dagster import privacy  # noqa: E402
from foundation_dagster import approved_rebuilds  # noqa: E402
from foundation_dagster import outbox  # noqa: E402
from foundation_dagster import restored_database  # noqa: E402
from foundation_dagster import sido_partitions  # noqa: E402
from foundation_dagster import source_read_checks  # noqa: E402
from foundation_dagster import task_lane  # noqa: E402
from foundation_dagster import tile_lane  # noqa: E402
from foundation_dagster import acceptance_gates  # noqa: E402

GROUP = "collect"
READY = "ready"
COLLECTED = "collected"
LOADED = "loaded"
UNFETCHED = "unfetched"
# A load's table whose run did not end on a rule (a deterministic stop, contract collect.step_retry_reason): failed only
# when one did, so failed_again() never asks again for what a retry would only meet again.
NOT_STOPPED = "not_stopped"
# A failure that comes back with nothing changed is treated as a rule's stop (coordinator 2026-12-10, W134): once a
# table's runs failed past the lanes' one retry budget (contract collect.step_retry max_retries, the runs after the
# first, as alerts.py counts them) while its code version and its inputs' data versions stayed (versions_seen), its
# NOT_STOPPED fails and failed_again() asks no more until one of them moves, which starts it anyway (CODE_CHANGED)
# with a new count. The count and the versions ride on the failed run's NOT_STOPPED metadata: Dagster's check history
# holds the streak, no ledger of ours.
FAILED_RUNS = "failed runs"
SEEN = "versions seen"
# A table stopped on a spent budget (not on a rule) is asked for again once when the release changes (coordinator
# 2026-12-10, W134): 78 of the 103 lanes run only the publisher's Rust and have no code version of their own
# (collect_lane.code_version digests platform_files), so a fix of the Rust alone left a stopped lane stopped until an
# input moved (industrial_complex_edge_export spent its budget at 12:20Z, the fix #2252 deployed after). The release is
# the image the code server runs (DAGSTER_CURRENT_IMAGE, infra/aws/code-servers.tf), which the ECS run launcher gives
# every run it starts. A code version per command is the ledger's (W134 2026-12-10 row).
SPENT = "retry budget spent"
CURRENT_IMAGE_ENV = "DAGSTER_CURRENT_IMAGE"
RELEASE_SENSOR = "spent_loads_on_new_release"


# What handles a start: a request or a materialization. Dagster 1.13.27's since_last_handled() also counts the asset's
# first evaluation, so eager() never starts a new asset (W109e: the first load and collectors waited for a hand start);
# Dagster's documented way to start what was missing before the condition saw it (docs: customizing on_missing).
HANDLED = (AutomationCondition.newly_requested() | AutomationCondition.newly_updated()).with_label("handled")

# A load's table that a run did not reach before its time limit (coordinator 2026-12-08, W121g). Each table is its own
# asset; a run that stops at its time limit (the HUB family: "the next run starts there") names the tables it finished,
# and every other selected table records this check failed and no materialization. The next tick asks for exactly the
# tables whose check newly failed, so the rest of the work is Dagster state, not a resume rule of ours; a waiting load
# and a failed run record it passed (they were not cut off: the waiting cron and the run's retries are theirs). One part
# for every load lane.
WITHIN_TIME_LIMIT = "within_time_limit"


def failed_again(key):
    """A load's table whose latest run failed with no rule ending it (its NOT_STOPPED check did not fail): asked for
    again at each tick of the waiting cron, until a run of it succeeds or its failures spend the retry budget with its
    code and inputs unchanged (FAILED_RUNS) (coordinator 2026-12-10, W134). The step's own
    retry (collect.step_retry, about 26 minutes) covers a short cut; an outage longer than that (the catalog's 503s,
    2026-12-09 15Z to 21Z, and the 20 HUB lanes on 12-04) left the load stale until its inputs changed. Dagster's own
    pieces: execution_failed() is true while the latest run that planned the table failed without materializing it
    (dagster 1.13.27 asset_graph_view._compute_execution_failed_unpartitioned) and false once a run of it is asked for,
    so each tick asks once and a run in progress asks nothing."""
    platform = collect_lane.contract()
    return (AutomationCondition.execution_failed()
            & ~AutomationCondition.any_checks_match(AutomationCondition.check_failed())
            .allow(AssetSelection.checks(AssetCheckKey(key, NOT_STOPPED)))
            & AutomationCondition.cron_tick_passed(*collect_lane.cron_of(platform["collect"]["waiting_load"]))
            ).with_label("failed_again")


def versions_seen(instance, assets_def, tables):
    """What could change a failed run's outcome, per table: a digest of its code version and its inputs' latest data
    versions (what Dagster records as a materialization's provenance, dagster/code_version and
    dagster/input_data_version)."""
    seen = {}
    for each in tables:
        inputs = {}
        for upstream in sorted(assets_def.asset_deps.get(each, ()), key=AssetKey.to_user_string):
            record = instance.get_latest_data_version_record(upstream)
            version = extract_data_version_from_entry(record.event_log_entry) if record else None
            inputs[upstream.to_user_string()] = version.value if version else None
        text = json.dumps({"code": assets_def.code_versions_by_key.get(each), "inputs": inputs}, sort_keys=True)
        seen[each] = hashlib.sha256(text.encode("utf-8")).hexdigest()
    return seen


def failed_runs(instance, run_id, seen):
    """This run's place in its tables' streak of failed runs with nothing changed (FAILED_RUNS): one more than a table's
    previous failed run counted when that run saw the same versions (`seen`, versions_seen), the count an earlier
    attempt of this run gave, else 1. A run that waited or succeeded ends a streak: its NOT_STOPPED carries no count."""
    count = 1
    for each, versions in seen.items():
        for record in instance.event_log_storage.get_asset_check_execution_history(
                AssetCheckKey(each, NOT_STOPPED), limit=1, status=COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES):
            event = record.event.dagster_event if record.event else None
            evaluation = event.event_specific_data if event else None
            metadata = {name: value.value for name, value in ((evaluation.metadata or {}) if evaluation else {}).items()}
            if FAILED_RUNS in metadata and metadata.get(SEEN) == versions:
                count = max(count, int(metadata[FAILED_RUNS]) + (record.run_id != run_id))
    return count


def cut_off(key):
    """The table's within-time-limit check newly failed, and no run of it is in progress. Not on a lane's first table,
    which a family run reaches first (its members run in name order). (A check operand beside waiting() kept the
    waiting cron's tick from asking only in process: Dagster narrows the in-process graph's check set in place, the
    daemon's graph builds a new one; test_dagster_aws_collectors TheConditionStartsIt.setUp.)"""
    return (AutomationCondition.any_checks_match(
        AutomationCondition.check_failed() & AutomationCondition.newly_updated())
            .allow(AssetSelection.checks(AssetCheckKey(key, WITHIN_TIME_LIMIT)))
            & ~AutomationCondition.in_progress()).with_label("cut_off")


# What starts a load: an input whose data version changed, not any materialization of it (2026-12-02
# addendum). Every lane run materializes, and eager()'s newly_updated() counts a materialization
# at the same data version as an update; data_version_changed() does not (dagster 1.13.27,
# probed: the same version twice starts nothing, a new one starts the load once).
INPUTS_CHANGED = AutomationCondition.any_deps_match(AutomationCondition.data_version_changed()).with_label(
    "any_deps_changed")


# What else starts a load: its own logic changed. A lane's code version is the
# digest of the release files it runs (collect_lane.code_version: platform_files and their imports), so a release that
# changes only the pairing rules re-pairs, as the host did when the rules' digest changed, and no other release does.
# A table the reconciler made again, empty, by a declared rebuild is such a change of its asset
# (collect_lane.code_version). Dagster's code_version_changed() is an event, true on one tick: inside eager() a run of
# the old code in progress then kept it from asking, and that run's materialization handled it, so the new code never
# ran (W129, 2026-12-10: the ownership load's run of 15:35-15:56Z materialized and code 53903972 never did; coordinator
# W134). So the change is a status until this lane's sensor next asks (two events made a status with since(), docs:
# declarative automation, status vs events); Dagster 1.13.27 has no state operand of a code version not yet
# materialized. It asks once no run of the table or of its inputs is in progress. A request on the tick that sees the
# change does not end it, as that run may have run the old code: the change asks once more.
CODE_CHANGED = (AutomationCondition.code_version_changed().since(
    AutomationCondition.newly_requested() & ~AutomationCondition.code_version_changed())
    & ~AutomationCondition.in_progress() & ~AutomationCondition.any_deps_in_progress()).with_label("code_changed")


def waiting(key):
    """A load that waits: its ready check failed in its last run (not ready, nothing read), and the contract's
    waiting load cadence ticked since (contract collect.waiting_load_reason, W109g). Dagster 1.13.27's
    any_checks_match(...).allow() keeps the checks of the selection only (check_operators.py _get_check_keys)."""
    platform = collect_lane.contract()
    return (AutomationCondition.any_checks_match(AutomationCondition.check_failed())
            .allow(AssetSelection.checks(AssetCheckKey(key, READY)))
            & AutomationCondition.cron_tick_passed(*collect_lane.cron_of(platform["collect"]["waiting_load"]))
            ).with_label("waiting")


def start_condition(lane, key=None, table=None):
    """Every lane's one condition: eager() without its wait for missing inputs, since a collector that
    has not run yet must not stop the load of the others' objects; a new or missing asset starts on its own (HANDLED).
    A load's trigger is its inputs' data version change, or, while it waits for the catalog, the waiting cron's tick
    (waiting; `key` is the lane's asset that holds its ready check: the lane's assets run together, so starting it
    starts them all), or, while its latest run failed, the same tick (failed_again, each table, `key` or `table`); its
    own code version change starts it beside that, once no run of it is in progress (CODE_CHANGED). A collector's
    trigger is its source's beat instead: at the beat, kept until it is handled, only when no run of the lane is in
    progress; its code version starts nothing, since each source is collected once a day (owner 2026-11-26). A load
    that also has a beat (a computed current table, whose answer moves with the day) starts at it too."""
    if collect_lane.started_by_inputs(lane):
        trigger = INPUTS_CHANGED if key is None else (INPUTS_CHANGED | waiting(key))
        if "beat" in lane:
            cron, timezone = collect_lane.beat(lane)
            trigger = trigger | AutomationCondition.cron_tick_passed(cron, cron_timezone=timezone).with_label("beat")
        if (key or table) is not None:
            trigger = trigger | failed_again(key or table)
        started = (inputs_changed(trigger) | CODE_CHANGED).with_label("inputs_or_code_changed")
        return started if table is None else (started | cut_off(table)).with_label("inputs_changed_or_cut_off")
    condition = AutomationCondition.eager().without(~AutomationCondition.any_deps_missing()).replace("handled", HANDLED)
    cron, timezone = collect_lane.beat(lane)
    return condition.replace("any_deps_updated", AutomationCondition.cron_tick_passed(cron, cron_timezone=timezone)
                             ).with_label("beat")


def inputs_changed(trigger=INPUTS_CHANGED):
    """A load's condition on its inputs (start_condition, which adds its own code's change: CODE_CHANGED), and the outbox
    relay's (outbox.py: its inputs' change)."""
    return (AutomationCondition.eager().without(~AutomationCondition.any_deps_missing()).replace("handled", HANDLED)
            .replace("any_deps_updated", trigger).with_label("inputs_changed"))


def selected_tables_environment(lane, keys, selected):
    """`<env_prefix>_SELECTED_TABLES` when Dagster asked for some of a load's tables: the command runs only what writes
    them (the HUB family's members, W121g); `<env_prefix>_SELECTED_SLICES` when it asked for some slices of a lane cut
    into slices (collect_lane.slices). Nothing when it asked for all of them, or for a lane that is no load."""
    chosen = [each for each in keys if each in selected]
    if not collect_lane.started_by_inputs(lane) or len(chosen) == len(keys):
        return {}
    if "slices" in lane:
        return {f"{lane['env_prefix']}_SELECTED_SLICES": ",".join(each.path[-1] for each in chosen)}
    return {f"{lane['env_prefix']}_SELECTED_TABLES": ",".join(".".join(each.path[1:]) for each in chosen
                                                            if each.path[0] == "iceberg")}


def subsets(lane, keys):
    """Whether Dagster may ask a lane for some of its assets (the contract's selects_tables_reason): a lane of tables
    only when its command reads the selection (selects_tables) or it is cut into slices; a lane of other assets as
    before."""
    if "slices" in lane or lane.get("selects_tables", False):
        return True
    return not any(each.path[0] == "iceberg" for each in keys)


def finished_keys(keys, selected, report):
    """The tables a run materializes: those Dagster selected, and of them the ones the command says it finished when it
    names them (`tables` in its outcome's summary: a family run stopped at its time limit, W121g), and of a lane's
    slices the ones it says it placed when it names them (`slices`)."""
    chosen = [each for each in keys if each in selected]
    summary = {} if report is None else (report.summary or {})
    tables, placed = summary.get("tables"), summary.get("slices")
    done = None if tables is None else {table_key(table) for table in tables}

    def finished(each):
        if each.path[0] == "iceberg":
            return done is None or each in done
        return placed is None or each.path[-1] in placed

    return [each for each in chosen if finished(each)]


def in_selection(results, context, unjudged=None):
    """The step's results Dagster can take: a subset run (can_subset) records only its selected assets and checks.

    With `unjudged` (why), then each selected check the results gave nothing of, as not judged (WARN,
    alerts.NOT_JUDGED, raises no alarm; WARN fails no step, even a blocking check's): Dagster wants a result of every
    check the step was asked for and fails a step that gave none after its table committed (2026-12-10: the gold
    versions builds' acceptance gates, a first version judged against nothing, W135 #2213; the contract ops' checks
    of a run that changed no table, W134). One default for every declared check of every op: a reported verdict
    comes first and wins. A failed run gives none (its step raises): there what it decided stands alone."""
    # A check op's context (multi_asset_check) has checks alone.
    assets, checks = getattr(context, "selected_asset_keys", frozenset()), context.selected_asset_check_keys
    given = set()
    for result in results:
        if isinstance(result, AssetCheckResult):
            check = AssetCheckKey(result.asset_key, result.check_name)
            if check in checks:
                given.add(check)
                yield result
        elif result.asset_key in assets:
            yield result
    if unjudged is None:
        return
    for check in sorted(checks - given, key=lambda each: (each.asset_key.to_user_string(), each.name)):
        yield AssetCheckResult(check_name=check.name, asset_key=check.asset_key, passed=False,
                               severity=AssetCheckSeverity.WARN, metadata={alerts.NOT_JUDGED: unjudged})


def freshness_policy(lane, entry=None):
    """A collector's freshness: its asset fails when no run read its source to the end in time. Every such run
    materializes, changed or not (collector() below). In time is the days its source contract states (`freshness`, a
    window from the last materialization), else its beat: the run of each beat has materialized by the next one
    (Dagster's cron policy, a deadline at each beat and a lower bound of the beat's smallest interval). W134,
    coordinator 2026-12-10: 18 of the 19 collectors stated no freshness, so one that stopped running failed nothing.

    A load runs when its inputs change, so its age alone says nothing, and alerts.py holds it to its inputs
    (judge_behind, which also counts one never made though its inputs were). A load whose job entry `entry` states how
    often its outcome changes (`expected_outcome.changes_within_hours`: its sources change that often) is also held to
    that window, so a served output whose inputs stop moving altogether is late too (coordinator 2026-12-16, W136: a
    served output had no producer for 20 days and nothing noticed). A load that states none (a by-PNU bake) has the
    behind judge alone. dagster 1.13 freshness_evaluator.py; alerts.py posts a FAIL."""
    if collect_lane.started_by_inputs(lane) or lane.get("started_by") == collect_lane.HAND:
        hours = ((entry or {}).get("expected_outcome") or {}).get("changes_within_hours")
        return FreshnessPolicy.time_window(fail_window=datetime.timedelta(hours=hours)) if hours else None
    days = collect_lane.freshness_days(lane)
    if days is not None:
        return FreshnessPolicy.time_window(fail_window=datetime.timedelta(days=days))
    cron, timezone = collect_lane.beat(lane)
    return FreshnessPolicy.cron(deadline_cron=cron, lower_bound_delta=get_smallest_cron_interval(cron), timezone=timezone)


def lane_job_name(job_id):
    """The lane's job: not the lane's own name, which its op has (a job's graph takes the job's name, and Dagster
    refuses two node definitions of one name in a repository)."""
    return f"{job_id}_job"


def asset_key(job_id):
    return AssetKey(["collect", job_id])


def files_key(job_id):
    """The asset of the provider files of lane `job_id`, one dynamic partition per file."""
    return AssetKey(["collect", job_id, "files"])


def files_partitions(job_id):
    return DynamicPartitionsDefinition(name=f"{job_id}_files")


def output_keys(job_id, lane, declaration):
    """What a lane's readers depend on: its files' asset when it has files (they land there), else its own assets
    (lane_keys: a load's tables, a collector's own key). A load lane that read the own key of a load producer depended
    on an asset nothing makes and never started on its inputs (W129, 2026-12-04: the B5 Gold builds behind the Silver
    loads)."""
    return [files_key(job_id)] if "files" in lane else lane_keys(job_id, lane, declaration)


def reported_summary(invocation):
    """The summary a command reported with its outcome (foundation_publisher_core::pipes::outcome); None without one."""
    for result in invocation.get_results(implicit_materializations=False):
        entry = (result.metadata or {}).get("summary")
        if entry is not None:
            return entry.value
    return None


def table_key(table):
    namespace, name = table.split(".", 1)
    return AssetKey(["iceberg", namespace, name])


def table_contract(key):
    """The data contract of the Lakekeeper table asset `key` (contract_rules.contracts), or None."""
    if key.path[0] != "iceberg":
        return None
    return contract_rules.contracts(collect_lane.CONTRACTS).get(".".join(key.path[1:]))


def table_metadata(key):
    """Dagster's own table metadata of a table asset, from its data contract: the catalog's table name and the columns
    (its documented keys dagster/table_name and dagster/column_schema; dagster 1.13.27 exports no TableMetadataSet), so
    the catalog shows and compares the schema the contract declares, with no list of ours."""
    contract = table_contract(key)
    if contract is None:
        return {}
    return {"dagster/table_name": f"lakehouse.{'.'.join(key.path[1:])}", "dagster/column_schema": TableSchema(columns=[
        TableColumn(name, type=kind, description=text or None,
                    constraints=TableColumnConstraints(nullable=not required, unique=unique))
        for name, kind, text, required, unique in contract_rules.columns(contract)])}


def table_owners(key):
    """The table asset's owner, the team its data contract names (ODCS team.name), as Dagster's `team:` owner."""
    contract = table_contract(key)
    team = contract and contract_rules.team(contract)
    return [f"team:{team}"] if team else None



def step_retry_policy(platform):
    """The one retry of every lane's step (contract collect.step_retry): a failed
    step runs again in the same run after waits growing exponentially with jitter. A step that would only meet the
    same stop raises a Failure that allows no retry; Dagster's run retries take only a run whose worker died."""
    retry = collect_lane.step_retry(platform)
    return RetryPolicy(max_retries=retry["max_retries"], delay=retry["delay"], backoff=Backoff[retry["backoff"]],
                       jitter=Jitter[retry["jitter"]])


def lane_keys(job_id, lane, declaration):
    """The lane's assets: a collector's own key; a load's tables (its write grants in the Lakekeeper declaration); a lane
    started by its inputs that writes no table of the catalog (a by-PNU bake and the profile export, which read it and
    write serving objects, W129; the old Gongzzang's listing import, which writes the listing store), its own key; a tile lane, its five (tile_lane.py); a lane cut into slices, one key
    a slice (collect_lane.slices)."""
    if "tiles" in lane:
        return tile_lane.keys(lane)
    if "slices" in lane:
        return [slice_key(lane, cut) for cut in collect_lane.slices(lane)]
    if not collect_lane.started_by_inputs(lane):
        return [asset_key(job_id)]
    grants = declaration["lanes"].get(job_id, {})
    if grants.get("write"):
        return [table_key(table) for table in grants["write"]]
    return [asset_key(job_id)]


def slice_key(lane, cut):
    """The asset of one slice of a lane cut into slices: `<key_prefix>/<name>` (contract collect.lanes.<id>.slices)."""
    return AssetKey([lane["slices"]["key_prefix"], cut["name"]])


def slice_deps(lane, deps, reads):
    """Each asset's own deps: a slice depends on the lane's shared inputs and its own table, not the other slices'
    tables, so a change of one source asks for its slice alone and a change of a shared input (the bridge) for all.
    The same deps for every asset of a lane cut into none."""
    cuts = {slice_key(lane, cut): table_key(cut["input"]) for cut in collect_lane.slices(lane)}
    unread = sorted(".".join(table.path[1:]) for table in cuts.values() if table not in reads)
    if unread:
        raise ValueError(f"a slice reads {unread}, which the lane's Lakekeeper grants do not select")
    own = set(cuts.values())
    return lambda each: deps if each not in cuts else [dep for dep in deps if dep not in own or dep == cuts[each]]


def gate_specs(keys):
    """The acceptance gates' checks of a lane's tables (addendum 2026-12-09 on stage 5): each gate the
    gate list names one of `keys`' tables for, on that table, blocking when the gate's severity is an error, with the
    gate's numbers and their reasons as metadata. The command reports each verdict where it judges the gate
    (foundation_publisher_core::pipes::gate_verdict); none is written here. A gate no command judges is no lane's
    check (`commanded`): no run of a lane could give it a verdict."""
    return [AssetCheckSpec(gate, asset=key, blocking=acceptance_gates.blocking(gate),
                           description=acceptance_gates.gate(gate)["description"],
                           metadata=acceptance_gates.check_metadata(gate))
            for key in keys if key.path[0] == "iceberg"
            for gate in acceptance_gates.on_table(".".join(key.path[1:])) if commanded(gate)]


# The Dagster check modules (the acceptance gates' guard, rule 3): a gate only they judge is no lane run's.
CHECK_MODULES = "platforms/foundation-platform/orchestration/foundation_dagster/"
# What a run's commits of a table said became of the rows they read, on its materialization
# (foundation_publisher_core lakehouse_data_commit::row_account::ROW_ACCOUNT).
ROW_ACCOUNT = "row_account"


def commanded(gate):
    """Whether a lane's run judges `gate`: the gate list names, among the code that reads it
    (`implementation.evaluatedBy`), code a lane's command runs: the publisher, or a module it starts as its child, which
    hands the verdict over (pipes::child_of_the_run, acceptance_gates.relay_verdict). test_dagster_aws_gates holds that
    code to report it. A gate only a Dagster check judges (parcel_source_resolution, place_identity_checks.py's Trino
    query on the host) is not."""
    return any(not path.startswith(CHECK_MODULES) for path in acceptance_gates.gate(gate)["implementation"]["evaluatedBy"])


def data_version(instance, key, wrote, run_id, partition=None):
    """The data version a run whose command ran gives asset `key`: the run's id when
    it wrote something new or the asset has none yet; otherwise the asset's previous one (of its partition `partition`,
    sido_partitions), so nothing downstream starts."""
    if not wrote:
        previous = version_of(sido_partitions.latest(instance, key, partition))
        if previous:
            return DataVersion(previous)
    return DataVersion(run_id)


# The owner's approval of a load's national run under a code version it has not settled (owner 2026-12-17: a code change
# alone never starts a national run; it waits for a cost estimate and approval): its reason, a tag of the run a person
# starts. Without it such a run is held (held); with a 시도 in the run's config it lets one 시도 run (no national table).
APPROVED_TAG = collect_lane.APPROVED_TAG
# The same approval lets a run build a current table never built whose history is over the first-fill ceiling (a
# smaller one is built by its writer's next run). The committer reads it (FIRST_BUILD_ENV).
FIRST_BUILD_ENV = collect_lane.env_name("CURRENT_TABLE_FIRST_BUILD")


def first_build_environment(reason, sido=""):
    """The owner's approval (code_change.approval) as FIRST_BUILD_ENV for a national run; nothing for a run of one 시도
    (sido_partitions.RunScope), which builds no national table, or one without the approval."""
    return {FIRST_BUILD_ENV: reason} if reason and not sido else {}


# A load's run that held instead of running its command (code_change.held), or whose versions build held for an input's
# current table not built yet (collect_lane.HELD): its outcome.
HELD = collect_lane.HELD


# A probe (owner 2026-12-17): a held run of a table cut into 시도 (sido_partitions) whose partition is the contract's one
# 시도 (collect.probe) builds it under the new code instead of holding. No key added, changed or removed (the build diffs
# against the head) is the same result: the code version the table was built under stays the lane's effective one
# (EFFECTIVE), which the other 시도' held runs then build under (code_environment of the probe's 시도), so the build sees
# no code change and stays incremental. Rows appended are another result: the other 시도 stay held, and the lane stays
# on the owner's January list (prod_check code-changed-lanes reads PROBE).
EFFECTIVE = "perfectory-platform/effective-code-version"
PROBE = "perfectory-platform/probe"


def code_environment(instance, key, versions, partition=None):
    """The code version a run gives its build when its tables (partition `partition`) settled under their current code
    by a probe that changed nothing: the one they were built under (EFFECTIVE); nothing otherwise."""
    if not versions or any(now != before for now, before in versions):
        return {}
    record = alerts.settled(instance, key, partition)
    effective = (record.asset_materialization.metadata or {}).get(EFFECTIVE) if record is not None else None
    return {collect_lane.CODE_VERSION_ENV: effective.value} if effective is not None else {}


def settled_code_version(instance, key, partition=None):
    """The code version of what asset `key` (partition `partition`) last settled (alerts.settled), None without it: a run
    that waited read nothing under its code version, so its next run rebuilds (code_change.environment)."""
    record = alerts.settled(instance, key, partition)
    provenance = extract_data_provenance_from_entry(record.event_log_entry) if record is not None else None
    return provenance.code_version if provenance is not None else None


def version_of(entry):
    """The data version of a materialization event; None without one."""
    materialization = entry.asset_materialization if entry else None
    return (materialization.tags or {}).get(DATA_VERSION_TAG) if materialization else None


def reported_text(result, name):
    """The text of metadata entry `name` of a reported result; None without the result or the entry."""
    value = None if result is None else result.metadata.get(name)
    return None if value is None else str(value.value)


def run_under_pipes(context, argv, env, extras, termination_timeout):
    """Runs command `argv` in a Dagster Pipes session of its own; answers the session and the command's exit code.

    The launch is Dagster's PipesSubprocessClient's (1.13.27 _core/pipes/subprocess.py): its default context injector
    and message reader, the environment os.environ, then `env`, then the session's bootstrap variables, the command's
    output forwarded, and a stopped run's interruption forwarded as SIGINT and waited for at most
    `termination_timeout` seconds. The session is Dagster's own open_pipes_session, documented for a launch of one's
    own: the client raises on a non-zero exit inside its session and never hands the session back, so what a command
    reported before it failed (a refused acceptance gate's check) was lost; the session keeps it
    (addendum 2026-12-09 on stage 5)."""
    with open_pipes_session(context=context, context_injector=PipesTempFileContextInjector(),
                            message_reader=PipesTempFileMessageReader(), extras=extras) as session:
        process = subprocess.Popen(argv, env={**os.environ, **env, **session.get_bootstrap_env_vars()})
        try:
            process.wait()
        except DagsterExecutionInterruptedError:
            context.log.info("[pipes] execution interrupted, sending SIGINT to subprocess.")
            process.send_signal(signal.SIGINT)
            process.wait(timeout=termination_timeout)
            raise
    return session, process.returncode


def pipes_launcher(context, platform, key, done, checks=True):
    """The launcher collect_lane.collect runs a lane's command with: a Dagster Pipes session (W119c, run_under_pipes).

    The command's output goes to the run's log stream as it is (the launch forwards it; ECS keeps it); what it reports
    comes back as Pipes messages, read here into collect_lane's Report. The extras name the checks the command reports
    (foundation_publisher_core::pipes). A stopped run sends the command SIGINT and waits for it at most the contract's
    dagster.pipes.termination_timeout_seconds, then collect_lane saves the state before the step ends. A command that
    exits non-zero failed, whatever it said; the Report keeps the session, so what it reported stands beside the step's
    own verdict (step_results)."""
    termination_timeout = platform["dagster"]["pipes"]["termination_timeout_seconds"]
    # A step without checks (a lane's files) names none, so the command reports none.
    extras = {"check_asset_key": key.to_escaped_user_string(), "ready_check": READY, "done_check": done} if checks else {}

    def launch(argv, env):
        invocation, code = run_under_pipes(context, argv, env, extras, termination_timeout)
        if code != 0:
            return collect_lane.Report(failed=f"External execution process failed with code {code}", record=invocation,
                                       code=code)
        results = invocation.get_results(implicit_materializations=False)
        checks = {result.check_name: result for result in results if isinstance(result, AssetCheckResult)}
        ready = checks.get(READY)
        waiting = None
        if ready is not None and not ready.passed:
            waiting = reported_text(ready, "waits for") or "an input the command does not name"
        # A step without checks (a lane's files) reads the outcome from the materialization the command reported.
        said = checks.get(done) or next((result for result in results if isinstance(result, MaterializeResult)), None)
        return collect_lane.Report(outcome=reported_text(said, "outcome"), waiting=waiting, record=invocation,
                                   summary=reported_summary(invocation))

    return launch


def step_results(report, defaults, facts, version=None, decided=False):
    """The step's results: what the command reported through Pipes, each with the run's own `facts` added, then each
    of `defaults` (a declared check, a materialization) that the command did not report.

    A materialization is at `version(key)` (data_version); without `version` the run materializes nothing (it failed,
    or it asked nothing before its command), and what the command reported of it is dropped. With `decided` (a run that
    failed) the step's own verdict on each of `defaults` stands over what the command reported of it, and what else the
    command reported stands beside it: a refused acceptance gate's check (addendum on stage 5)."""
    invocation = None if report is None else report.record

    def with_facts(result):
        metadata = {**(result.metadata or {}), **facts}
        if isinstance(result, AssetCheckResult):
            return AssetCheckResult(asset_key=result.asset_key, check_name=result.check_name, passed=result.passed,
                                    severity=result.severity, metadata=metadata, description=result.description)
        return MaterializeResult(asset_key=result.asset_key, metadata=metadata, data_version=version(result.asset_key))

    reported = () if invocation is None else tuple(
        with_facts(result) for result in invocation.get_results(implicit_materializations=False)
        if version is not None or isinstance(result, AssetCheckResult))

    def identity(result):
        return type(result).__name__, result.asset_key, getattr(result, "check_name", None)

    if decided:
        own = {identity(result) for result in defaults}
        return [*(result for result in reported if identity(result) not in own), *defaults]
    said = {identity(result) for result in reported}
    return [*reported, *(result for result in defaults if identity(result) not in said)]


def unfetched_result(key, summary, hours, fetching=frozenset(), task_prefix="", now=None):
    """The plan's check UNFETCHED: no source lacks in Bronze a file it listed whose provider date is older than `hours`
    and that no run is fetching (`fetching`, the partitions of `fetching_files`; collect_lane.unfetched_late). A plan
    that reported no `unfetched` fails it: what it cannot see is late."""
    now = now or datetime.datetime.now(datetime.timezone.utc)
    late = collect_lane.unfetched_late(summary, hours, now, fetching, task_prefix)
    if late is None:
        return AssetCheckResult(check_name=UNFETCHED, asset_key=key, passed=False, severity=AssetCheckSeverity.ERROR,
                                metadata={"missing": "the plan reported no unfetched"})
    lacking = summary["unfetched"].values()
    return AssetCheckResult(check_name=UNFETCHED, asset_key=key, passed=not late, severity=AssetCheckSeverity.ERROR,
                            metadata={"bound hours": hours, "files lacking": sum(entry["files"] for entry in lacking),
                                      "bytes lacking": sum(entry["bytes"] for entry in lacking),
                                      "fetching": len(fetching), "late sources": len(late), "late": late})


def fetching_files(instance, job_id, added):
    """The partitions of lane `job_id`'s files a run is fetching: the ones its plan `added` (the files' automation
    starts them, AutomationCondition.on_missing) and those a run not yet finished is materializing, queued ones too
    (Dagster's IN_PROGRESS: a planned materialization of an unfinished run; dagster 1.13.27
    DagsterInstance.get_status_by_partition, _core/storage/partition_status_cache.py). A failed partition is neither:
    no condition starts it again, so the check counts it (W123m)."""
    partitions = files_partitions(job_id)
    keys = instance.get_dynamic_partitions(partitions.name)
    status = instance.get_status_by_partition(files_key(job_id), keys, partitions) or {}
    return {*added, *(key for key, value in status.items() if value == AssetPartitionStatus.IN_PROGRESS)}


def lane_inputs(job_id, lane, platform, job_list, granted):
    """What a lane reads, as its assets' deps, and the tables of them: a load depends on what its producers write that it
    reads (a load producer's tables it selects, else the producer's own asset: a collector's, its files', a bake's), and
    a lane on each observed source it reads (observed.py: a sensor records the store's head when it moves, W135)."""
    lanes = platform["collect"]["lanes"]
    reads = {table_key(table) for table in collect_lane.input_tables(job_id, lane, granted)}
    deps = [key for other in collect_lane.producers(job_id, platform, job_list, granted)
            for key in output_keys(other, lanes[other], granted)
            if key.path[0] != "iceberg" or key in reads] if collect_lane.started_by_inputs(lane) else []
    deps += [observed.key(name) for name in lane.get("observes", [])]
    return deps, reads


def lane_code_version(lane, tables):
    """One version of a lane's tables (collect_lane.asset_code_version of each): a lane by edition's editions run again
    when any changes, a declared rebuild included, so a table made again lists every edition again."""
    return edition_lane.digest([collect_lane.asset_code_version(lane, each) for each in tables])


def export_version(job_id, lane, declaration):
    """The code version of a lane's exports by edition (edition_lane.export_version)."""
    tables = [".".join(each.path[1:]) for each in lane_keys(job_id, lane, declaration) if each.path[0] == "iceberg"]
    return edition_lane.export_version(tables, collect_lane.rebuilds())


def lane_definitions(job_id, lane, platform, job_list, declaration=None):
    """The assets, the automation sensor and the job of lane `job_id`. A lane by edition's tables commit its exports
    (edition_lane.py): they depend on those, and its inputs are its editions'."""
    load = collect_lane.started_by_inputs(lane)
    hand = lane.get("started_by") == collect_lane.HAND
    job_entry = next((entry for entry in collect_lane.all_jobs(job_list) if entry["id"] == job_id), None)
    keys = lane_keys(job_id, lane, declaration or {"lanes": {}})
    key = keys[0]
    group = collect_lane.kind(job_id, lane, job_list)
    granted = declaration or {"lanes": {}}
    deps, reads = lane_inputs(job_id, lane, platform, job_list, granted)
    if edition_lane.by_edition(lane):
        def deps_of(_each):
            return edition_lane.commit_deps(job_id)
    else:
        deps_of = slice_deps(lane, deps, reads)
    cuts = {slice_key(lane, cut): cut for cut in collect_lane.slices(lane)}
    done = LOADED if load else COLLECTED
    unfetched_hours = collect_lane.unfetched_within_hours(lane)
    unfetched_specs = [AssetCheckSpec(UNFETCHED, asset=key, blocking=True, description=(
        f"Bronze holds every file the lane lists within {unfetched_hours} hours of its provider date: "
        "a failure fails the run, which the run failure alarm reports."))] if unfetched_hours else []

    # Every table of a load: whether its run reached it before its time limit (WITHIN_TIME_LIMIT, cut_off).
    time_limit_specs = [AssetCheckSpec(WITHIN_TIME_LIMIT, asset=each, description=(
        "The run reached this table before its time limit; a table it did not reach is asked for again "
        "(the HUB family's members, W121g).")) for each in keys] if load else []

    def reached(finished, why):
        """WITHIN_TIME_LIMIT of every table: failed for the ones a run that names its finished tables did not reach;
        passed otherwise (a waiting load, a failed run: not cut off)."""
        return [AssetCheckResult(check_name=WITHIN_TIME_LIMIT, asset_key=each, passed=finished is None or each in finished,
                                 severity=AssetCheckSeverity.WARN, metadata=why) for each in keys] if load else []

    # Every table of a load: whether its run ended on a rule or spent the retry budget (NOT_STOPPED, failed_again).
    stop_specs = [AssetCheckSpec(NOT_STOPPED, asset=each, description=(
        "The run did not end on a rule (a deterministic stop), nor fail past the lanes' retry budget with its code and "
        "inputs unchanged. A table whose run failed otherwise is asked for again at the waiting cron's tick until a run "
        "of it succeeds.")) for each in keys] if load else []

    def unstopped(passed, why, seen=None):
        """NOT_STOPPED of every table: failed when a rule ended the run or its failures spent the retry budget; a failed
        run's carries the versions it saw (FAILED_RUNS)."""
        return [AssetCheckResult(check_name=NOT_STOPPED, asset_key=each, passed=passed, severity=AssetCheckSeverity.WARN,
                                 metadata={**why, **({SEEN: seen[each]} if seen and each in seen else {})})
                for each in keys] if load else []

    # The lane's own findings in its run's summary (contract collect.lanes.<id>.summary_checks): each check passes
    # while its summary field is 0; a failure reaches the alarm channel through the shared check route (alerts.py).
    summary_checks = lane.get("summary_checks", {})
    summary_specs = [AssetCheckSpec(name, asset=key, blocking=False, description=check["description"])
                     for name, check in summary_checks.items()]

    def not_checked(why):
        """The check UNFETCHED and the summary checks of a run whose plan did not run to its end: not judged (WARN),
        as `done` is."""
        unjudged = [AssetCheckResult(check_name=name, asset_key=key, passed=False, severity=AssetCheckSeverity.WARN,
                                     metadata={alerts.NOT_JUDGED: next(iter(why.values()))}) for name in summary_checks]
        return [AssetCheckResult(check_name=UNFETCHED, asset_key=key, passed=False, severity=AssetCheckSeverity.WARN,
                                 metadata=why)] * bool(unfetched_hours) + unjudged

    def summary_results(summary):
        """Each summary check of a run that ran: its field's count, 0 to pass."""
        return [AssetCheckResult(check_name=name, asset_key=key, passed=not (summary or {}).get(check["field"], 0),
                                 severity=AssetCheckSeverity.WARN,
                                 metadata={check["field"]: int((summary or {}).get(check["field"], 0))})
                for name, check in summary_checks.items()]

    parts = sido_partitions.definition(platform) if sido_partitions.partitioned(job_id, lane, job_list) else None
    @multi_asset(name=job_id, pool=collect_lane.pool(job_id, lane, platform), can_subset=subsets(lane, keys),
                 retry_policy=step_retry_policy(platform), partitions_def=parts,
                 specs=[AssetSpec(each, group_name=group, skippable=True, deps=deps_of(each),
                                  description=collect_lane.description(job_id, lane, job_list),
                                  kinds={"iceberg"} if each.path[0] == "iceberg" or each in cuts
                                  else {"serving"} if load else {"bronze"},
                                  automation_condition=None if hand else start_condition(
                                      lane, key if each == key else None, each if load and each != key else None),
                                  code_version=collect_lane.asset_code_version(lane, each, cuts.get(each)),
                                  freshness_policy=freshness_policy(lane, job_entry),
                                  owners=table_owners(each),
                                  metadata={"handover": lane["handover"], "command": lane["command"],
                                            **table_metadata(each)})
                        for each in keys],
                 check_specs=[AssetCheckSpec(READY, asset=key, description=(
                                  "The lane had what it needs: the vendor's token, its source keys, its catalog "
                                  "client, a state to start from.")),
                              AssetCheckSpec(done, asset=key, description=(
                                  "The run loaded what its inputs owed (changed or unchanged)." if load else
                                  "The run read its source to the end (changed or unchanged) and saved its state.")),
                              *unfetched_specs, *time_limit_specs, *stop_specs, *summary_specs, *gate_specs(keys),
                              # Whether a serving run left the service behind its Gold (findings.py, W134).
                              *findings.specs(key, lane["command"]), *sido_partitions.specs(key, parts)])
    def collector(context, config: sido_partitions.RunScope):
        import boto3

        secrets = boto3.client("secretsmanager", region_name=platform["region"])
        parameters = boto3.client("ssm", region_name=platform["region"])
        vendor = boto3.client("lambda", region_name=platform["region"])
        run_id = context.run.run_id
        launch = pipes_launcher(context, platform, key, done)
        partition, probe_sido = sido_partitions.run_partition(context), platform["collect"]["probe"]["sido"]
        def versions_in(part):
            return [(collect_lane.asset_code_version(lane, each, cuts.get(each)), settled_code_version(context.instance, each, part))
                    for each in keys if each in context.selected_asset_keys]
        versions = versions_in(partition)
        approved = code_change.approval(platform, job_id, context.run.tags, versions)
        hold = code_change.held(lane, bool(approved), versions)
        probe = partition if hold is not None and partition == probe_sido else None
        # Another held 시도 builds under the code its tables were built under once the probe's 시도 changed nothing.
        probed = code_environment(context.instance, key, versions_in(probe_sido), probe_sido) \
            if hold is not None and partition is not None and probe is None else {}
        if hold is not None and probe is None and not probed:
            # A load under a code version it has not settled waits for the owner's approved national run
            # (held). It asks nothing, so it opens no Pipes session and materializes nothing: Dagster keeps
            # the asset's code version unsynced, and what it last settled stays the run before.
            # Not judged (alerts.NOT_JUDGED): a hold raises no alarm on each input change; the owner's list is the
            # held lanes' runs.
            text = (f"held: code version {hold} not settled; a national run needs the owner's approval "
                    f"({APPROVED_TAG} or checks.code_changed.approved)")
            why = {alerts.NOT_JUDGED: text, HELD: hold}
            context.log.warning(f"{job_id}: {text}")
            yield from in_selection(step_results(None, [
                AssetCheckResult(check_name=READY, asset_key=key, passed=True, metadata=why),
                AssetCheckResult(check_name=done, asset_key=key, passed=False, severity=AssetCheckSeverity.WARN,
                                 metadata=why),
                *not_checked(why), *reached(None, why), *unstopped(True, why)], {}), context,
                unjudged=text)
            return
        try:
            # An attended plan run's limit of the files its task takes (task_lane.MAX_TASK_FILES_TAG), an attended
            # bake's reason for a full generation (collect_lane.FULL_BAKE_REASON_TAG), a load's code version while
            # it rebuilds (code_change.environment: the selected assets' code versions against what they last
            # settled, Dagster's provenance), and the log filter of the publisher's DuckDB engine
            # line (collect_lane.engine_log_environment).
            extra = {**task_lane.plan_environment(lane, context.run.tags),
                     **collect_lane.attended_environment(lane, context.run.tags),
                     **first_build_environment(approved, config.sido),
                     **code_change.environment(lane, versions),
                     **collect_lane.engine_log_environment(),
                     **selected_tables_environment(lane, keys, context.selected_asset_keys),
                     # A lane by edition commits the editions Dagster recorded exported (edition_lane.py).
                     **edition_lane.commit_environment(context.instance, job_id, lane,
                                                       export_version(job_id, lane, granted))}
            extra.update(sido_partitions.environment(lane, partition, config.sido))
            extra.update(probed or code_environment(context.instance, key, versions, partition))
            if "task" in lane:
                # The lane's whole command runs in its own task (W135: the tile bakes' tools are only in the tiles
                # image), which reports back to this run through Pipes (task_lane.py).
                result = task_lane.run(context, job_id, lane, platform, extra)
            else:
                # A lane that reads a snapshot restored for this run alone gets its address; the restored copy is
                # deleted when the run ends, however it ends (restored_database.py).
                rds = boto3.client("rds", region_name=platform["region"]) if restored_database.spec(lane) else None
                with restored_database.lease(rds, platform, job_id, run_id, lane, context.log.info) as source:
                    if source is not None:
                        extra[f"{lane['env_prefix']}_SOURCE_DATABASE_URL"] = source
                    result = collect_lane.collect(job_id, run_id, secrets, parameters, vendor, context.log.info,
                                                  lambda argv, env: launch(argv, {**env, **extra}))
                    if source is not None and restored_database.hands_off(platform, lane):
                        # The copy goes on to the task the lane hands it to (the member import), before it is deleted.
                        restored_database.hand_off(
                            platform, lane, source, context.log.info,
                            boto3.client("secretsmanager", region_name=platform["region"]),
                            boto3.client("stepfunctions", region_name=platform["region"]))
        except collect_lane.NotReady as waiting:
            context.log.warning(f"{job_id}: not ready: {waiting}")
            # A lane whose command ran and said it waits is materialized at its unchanged version, as every run whose
            # command ran: under Dagster Pipes the step owes each selected asset (1.13.27 open_pipes_session sets
            # requires_typed_event_stream, which makes a skippable output required; a versions build that waited for
            # its Silver failed its run so, 2026-12-10, W129). Nothing downstream starts on the unchanged version, and
            # what the asset last settled is the materialization before (alerts.settled). A lane that asked nothing
            # before its command opened no session and materializes nothing.
            materializes = waiting.ran

            def unchanged(each):
                # An asset with no version yet gets the waiting one: a run that read nothing is no run that wrote, so
                # the contract checks (they judge the tables a run committed, changed_in) leave the empty table be.
                return data_version(context.instance, each, False, collect_lane.WAITING, partition)

            # Dagster wants every declared check of the step: this run read nothing, which the readiness says.
            yield from in_selection(step_results(waiting.report, [
                AssetCheckResult(check_name=READY, asset_key=key, passed=False, severity=AssetCheckSeverity.ERROR,
                                 metadata={"waits for": str(waiting)}),
                AssetCheckResult(check_name=done, asset_key=key, passed=False, severity=AssetCheckSeverity.WARN,
                                 metadata={"not run": str(waiting)}),
                *not_checked({"not run": str(waiting)}),
                *(MaterializeResult(asset_key=each, metadata={"outcome": collect_lane.WAITING, "waits for": str(waiting)},
                                    data_version=unchanged(each)) for each in keys if materializes),
                *reached(None, {"not run": str(waiting)}), *unstopped(True, {"not run": str(waiting)})],
                {}, unchanged if materializes else None), context, unjudged=str(waiting))
            # A load waits too: its failed ready check starts it again at the waiting cron's tick (start_condition,
            # contract collect.waiting_load_reason); a collector waits for its beat.
            return
        except collect_lane.RunFailed as error:
            stopped = error.report is not None and error.report.outcome == collect_lane.STOPPED
            # A load's failure that came back past the retry budget with nothing changed stops as a rule's (FAILED_RUNS).
            seen = versions_seen(context.instance, context.assets_def,
                                 [each for each in keys if each in context.selected_asset_keys]) if load else {}
            count = failed_runs(context.instance, run_id, seen) if load else 1
            spent = load and not stopped and count > collect_lane.step_retry(platform)["max_retries"]
            retried = collect_lane.retried_in_run(load, error.report)
            if stopped:
                # A rule ended the run (contract collect.step_retry_reason): a retry would only meet it again.
                context.log.info(f"{job_id}: stopped by a rule; this step is not retried")
            elif spent:
                context.log.info(f"{job_id}: run {count} to fail with its code and inputs unchanged, past the retry "
                                 "budget; this step is not retried, and the lane is asked for again when they change")
            elif not retried:
                context.log.info(f"{job_id}: its command failed (exit {error.report.code}); this step is not retried in "
                                 "this run" + (", and the waiting cron's next tick asks for the load again" if load else ""))
            yield from in_selection(step_results(error.report, [
                AssetCheckResult(check_name=READY, asset_key=key, passed=True),
                AssetCheckResult(check_name=done, asset_key=key, passed=False, severity=AssetCheckSeverity.ERROR,
                                 metadata={"failed": str(error)}),
                *not_checked({"not run": str(error)}), *reached(None, {"failed": str(error)}),
                *unstopped(not (stopped or spent), {"failed": str(error), FAILED_RUNS: count, SPENT: spent}, seen)],
                collect_lane.memory_facts(platform, lane, error.report, context.log.warning, job_id),
                decided=True), context)
            # Dagster's RetryPolicy passes over a Failure that allows no retry (1.13.27 plan/utils.py).
            if retried and not (stopped or spent):
                raise Failure(str(error), allow_retries=True) from None
            raise collect_lane.deterministic_failure(context, str(error)) from None
        # A command that wrote nothing under a rebuild did not read the version (code_change.outcome); a probe judges
        # its own result.
        word = result["outcome"] if probe is not None else code_change.outcome(result["outcome"], extra, result["report"].summary)
        if result["report"].outcome is None:
            context.log.warning(f"{job_id}: the command reported no outcome; it counts as {word}, as on the host")
        read = None if load else source_read_checks.read(job_id, word)
        if read is not None:
            context.log_event(read)
        facts = {name: result[name] for name in ("state_read", "state_written", "seconds") if result[name] is not None}
        facts.update(collect_lane.memory_facts(platform, lane, result["report"], context.log.warning, job_id))
        metadata = {"outcome": word, **facts}
        if (redeployed := service_redeploy.after(platform, lane, result["report"])) is not None:
            context.log.info(f"{job_id}: started a new deployment of {redeployed}, whose tasks take what this run left")
            metadata["redeployed"] = redeployed
        sido = config.sido
        if probe is not None:
            summary = result["report"].summary or {}
            # A 시도 built under new code that appends no row still commits its state (kind_versions_build state_owed),
            # so its outcome is a change: the diff it reports says whether a key moved. No diff is no proof.
            diff = summary.get("diff")
            same = word != collect_lane.MATERIALIZES or (
                isinstance(diff, dict) and not any(diff.get(each) for each in ("added", "changed", "removed")))
            metadata[PROBE] = f"{'same' if same else 'differs'} in 시도 {probe}"
            if same and summary.get("base_code_version"):
                metadata[EFFECTIVE] = summary["base_code_version"]
        elif collect_lane.CODE_VERSION_ENV in extra:
            metadata[EFFECTIVE] = extra[collect_lane.CODE_VERSION_ENV]
        if sido:
            # A run of one 시도 settles nothing for the whole table (alerts.settled passes over it).
            metadata[sido_partitions.ONE_SIDO] = sido
        wrote = word == collect_lane.MATERIALIZES
        if "files" in lane:
            # The plan's files that are no partition yet become partitions; the plan changed when one did.
            # The files the plan gives its files' task are partitions with that task's key prefix (task_lane.py).
            summary = result["report"].summary or {}
            added = add_files(context.instance, job_id,
                              [*summary.get("files", []), *task_lane.task_keys(lane, summary.get("task_files", []))])
            metadata["files added"] = len(added)
            endpoints = file_endpoints(lane, summary, added)
            if endpoints:
                metadata[FILE_ENDPOINTS] = MetadataValue.json(endpoints)
            wrote = bool(added)
            widen_for_backlog(context, job_id, lane, added)
        # Last, after the materialization: a failed blocking check fails the step once its events are logged
        # (dagster 1.13.27 execute_step: DagsterAssetCheckFailedError after the step's events).
        unfetched = [unfetched_result(
            key, result["report"].summary, unfetched_hours, fetching_files(context.instance, job_id, added),
            lane["files"].get("task", {}).get("key_prefix", ""))] if unfetched_hours else []
        if any(not check.passed for check in unfetched):
            # What Bronze lacks is the same on a retry minutes later: the plan's verdict, not a cut by the platform.
            # Its blocking check fails the step, and Dagster retries no check failure (1.13.27 plan/utils.py: a
            # DagsterError passes the RetryPolicy by), so the run failure alarm reports it once (W123n).
            context.log.info(f"{job_id}: files lacking past the bound; this step is not retried")
            collect_lane.no_run_retry(context)

        heads = reported_heads(result["report"])

        def version(each):
            if each.path[0] != "iceberg":
                return data_version(context.instance, each, wrote, run_id, partition)
            # A table is at the newest snapshot that changed its rows; one the run did not commit keeps its version,
            # whatever else the run wrote.
            return DataVersion(heads[each]) if each in heads else data_version(context.instance, each, False, run_id, partition)

        finished = finished_keys(keys, context.selected_asset_keys, result["report"])
        if word == HELD:
            # An input's current table is not built yet: shown as a hold, judged nothing and raising
            # no alarm, until the owner's approved national run builds it; it settles nothing (alerts.settled).
            text = (result["report"].summary or {}).get(collect_lane.CURRENT_TABLE_UNBUILT) or "current-table-unbuilt"
            context.log.warning(f"{job_id}: held: {text}")
            done_result = AssetCheckResult(check_name=done, asset_key=key, passed=False, severity=AssetCheckSeverity.WARN,
                                           metadata={**metadata, alerts.NOT_JUDGED: text, HELD: text})
        elif word == code_change.NOT_REBUILT:
            # The command left the new code version unread (code_change.outcome): no alarm, the lane stays held and
            # on the owner's January list until it rebuilds.
            text = f"not rebuilt: the command reported {result['outcome']} under {extra[code_change.REBUILD_ENV]}"
            context.log.warning(f"{job_id}: {text}")
            done_result = AssetCheckResult(check_name=done, asset_key=key, passed=False, severity=AssetCheckSeverity.WARN,
                                           metadata={**metadata, alerts.NOT_JUDGED: text})
        else:
            done_result = AssetCheckResult(check_name=done, asset_key=key, passed=word in source_read_checks.READ
                                           or word in ("waiting", "skipped"), metadata=metadata)

        yield from in_selection(step_results(result["report"], [
            AssetCheckResult(check_name=READY, asset_key=key, passed=True),
            done_result,
            *(MaterializeResult(asset_key=each, metadata=metadata, data_version=version(each)) for each in finished),
            *reached(set(finished), {"outcome": word}), *unstopped(True, {"outcome": word}),
            *unfetched, *summary_results(result["report"].summary),
            *findings.results(key, result["report"].summary),
            *sido_partitions.results(key, result["report"].summary, parts)],
            facts, version), context, unjudged=f"the run reported no verdict of it ({word}); a table's first version is "
                                               "judged against nothing")
        context.log.info(f"{job_id}: {word}")

    tags = collect_lane.run_tags(platform, job_id, lane, job_list)
    sensor = None if hand else AutomationConditionSensorDefinition(
        f"{job_id}_automation", target=keys, run_tags=tags, default_status=instigators.default_status(platform),
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description=f"Starts {job_id} by its condition with its run's tags.")
    job = define_asset_job(lane_job_name(job_id), selection=keys, run_tags=tags, partitions_def=parts, description=(
        f"Starts {job_id} by hand with its run's tags. One run of the lane at a time: a second "
        "waits in the queue."))
    return collector, sensor, job


# A run waiting or running (Dagster's statuses before an end).
UNFINISHED = [DagsterRunStatus.QUEUED, DagsterRunStatus.NOT_STARTED, DagsterRunStatus.STARTING,
              DagsterRunStatus.STARTED, DagsterRunStatus.CANCELING]


def widen_for_backlog(context, job_id, lane, added):
    """An attended plan run that gave the files' task a backlog runs it task_lane.backlog_width at a time: the lane's
    pool gets that many slots (W123n). `restore_width` sets it back once the lane drained."""
    width = task_lane.backlog_width(lane, context.run.tags, added)
    if width is None:
        return
    pool = collect_lane.pool(job_id, lane)
    context.instance.event_log_storage.set_concurrency_slots(pool, width)
    context.instance.add_run_tags(context.run_id, {task_lane.BACKLOG_WIDTH_TAG: f"{pool}={width}"})
    context.log.info(f"{job_id}: pool {pool} runs {width} at a time until the lane's runs drain")


def restore_width(instance, job_id, lane, run_id, log):
    """A files run of a lane with a backlog width, as it ends: when no other run of the lane waits or runs, a slot count
    set on the lane's pool goes back to the instance's default (dagster.yaml `concurrency.pools.default_limit`), so a
    backlog's width cannot outlive it (W123n)."""
    if "backlog_width" not in lane.get("files", {}).get("task", {}):
        return
    pool = collect_lane.pool(job_id, lane)
    if not any(limit.name == pool and not limit.from_default for limit in instance.event_log_storage.get_pool_limits()):
        return
    others = instance.get_run_records(RunsFilter(statuses=UNFINISHED, tags={collect_lane.LANE_TAG: job_id}))
    if any(record.dagster_run.run_id != run_id for record in others):
        return
    # A backfill of the lane's files does not hold it either: the backfill is still REQUESTED when its own last run
    # ends, so waiting on it kept the width after the backlog (backfill spgrlvvq, 2026-12-04 11:26Z; W123o). Its runs are
    # all made in its first iterations, for the files' one upstream, the plan, is materialized (18 runs within a minute).
    instance.event_log_storage.delete_concurrency_limit(pool)
    log(f"{job_id}: its runs drained; pool {pool} is back to the default slots")


# The plan's record of the listing endpoint of each partition it added, {endpoint: [partition key]} (W123n).
FILE_ENDPOINTS = "file endpoints"


def file_endpoints(lane, summary, added):
    """{endpoint: [partition key]} of the partitions in `added`, from the plan command's `endpoints` ({endpoint:
    [release]}): the files run of those partitions lists only those endpoints (W123n: each RAON file's run listed every
    endpoint, 108 s of its 270 s, 2026-12-03)."""
    task = set(summary.get("task_files", []))
    prefix = lane["files"].get("task", {}).get("key_prefix", "")
    new = set(added)
    found = {}
    for endpoint, releases in (summary.get("endpoints") or {}).items():
        keys = [key for key in (prefix + release if release in task else release for release in releases) if key in new]
        if keys:
            found[endpoint] = keys
    return found


def endpoints_of(instance, job_id, wanted):
    """The listing endpoints of the partitions `wanted`, as the plans that added them recorded (FILE_ENDPOINTS), newest
    plan first; None when a partition's plan recorded none (its files command then lists every endpoint)."""
    missing, endpoints, cursor = set(wanted), set(), None
    while missing:
        page = instance.fetch_materializations(asset_key(job_id), limit=ENDPOINTS_PAGE, cursor=cursor)
        for record in page.records:
            entry = (record.asset_materialization.metadata if record.asset_materialization else {}).get(FILE_ENDPOINTS)
            for endpoint, keys in ((entry.value or {}) if entry else {}).items():
                if missing & set(keys):
                    endpoints.add(endpoint)
                    missing -= set(keys)
        if not page.has_more:
            break
        cursor = page.cursor
    return None if missing else sorted(endpoints)


# The plan materializations read at a time while looking for a partition's endpoint (a page, not a bound).
ENDPOINTS_PAGE = 50


def add_files(instance, job_id, files):
    """Adds the files of the plan that are not partitions of lane `job_id`'s files yet, in the plan's order; returns
    them."""
    name = files_partitions(job_id).name
    known = set(instance.get_dynamic_partitions(name))
    added = [file for file in dict.fromkeys(files) if file not in known]
    if added:
        instance.add_dynamic_partitions(name, added)
    return added


def file_metadata(entry):
    """What a file's partition records of it: its outcome and its Bronze object."""
    return {name: entry[name] for name in ("status", "object_key", "size_bytes", "checksum_sha256")
            if entry.get(name) is not None}


def files_version(landed):
    """The data version of a run's files: a digest of each file's Bronze checksum. Dagster gives every partition of a
    run's output one version (dagster 1.13.27 execute_step._get_output_asset_events), so the same files are the same
    version and a retry or a re-run starts nothing downstream; a run with a new file is a new one."""
    pairs = sorted((file, entry["checksum_sha256"]) for file, entry in landed.items())
    return DataVersion(hashlib.sha256(json.dumps(pairs).encode("utf-8")).hexdigest())


def files_definitions(job_id, lane, platform, job_list):
    """The files asset of lane `job_id` (one dynamic partition per provider file), its automation sensor and its job
   ."""
    key = files_key(job_id)
    # A lane whose plan gives its files' task many files runs them in runs of that many (task_lane.files_per_run, W123o):
    # its sensor emits backfills, whose runs follow this policy and carry the sensor's tags. Without backfills the
    # sensor makes one run per file and reads no policy (dagster 1.13.27 automation_tick_evaluation_context).
    per_run = task_lane.files_per_run(lane)

    @multi_asset(name=f"{job_id}_files", pool=collect_lane.pool(job_id, lane, platform), partitions_def=files_partitions(job_id),
                 retry_policy=step_retry_policy(platform),
                 backfill_policy=(BackfillPolicy.single_run() if per_run is None
                                  else BackfillPolicy.multi_run(max_partitions_per_run=per_run)),
                 specs=[AssetSpec(key, group_name=collect_lane.kind(job_id, lane, job_list), skippable=True,
                                  deps=[asset_key(job_id)], kinds={"bronze"},
                                  description=f"The provider files of {job_id}, one partition per file.",
                                  automation_condition=AutomationCondition.on_missing().replace("handled", HANDLED),
                                  metadata={"command": lane["files"]["command"]})])
    def files(context):
        try:
            yield from files_step(context)
        finally:
            # The run's own end: a backlog's width goes with the lane's last run (W123n).
            restore_width(context.instance, job_id, lane, context.run.run_id, context.log.info)

    def files_step(context):
        import boto3

        secrets = boto3.client("secretsmanager", region_name=platform["region"])
        parameters = boto3.client("ssm", region_name=platform["region"])
        vendor = boto3.client("lambda", region_name=platform["region"])
        wanted = list(context.partition_keys)
        # The partitions the lane's files' task takes (its key prefix) run there; the rest run here (task_lane.py).
        here, tasked = task_lane.split(lane, wanted)
        # Only the endpoints their plan named are listed (W123n), or all when a plan named none.
        endpoints = endpoints_of(context.instance, job_id, wanted)
        listing = task_lane.listing_environment(lane, endpoints)
        answers = []
        try:
            if here:
                launch = pipes_launcher(context, platform, key, COLLECTED, checks=False)
                answers.append(collect_lane.collect(job_id, context.run.run_id, secrets, parameters, vendor, context.log.info,
                                                    lambda argv, env: launch(argv, {**env, **listing}), files=here))
            if tasked:
                answers.append(task_lane.collect(context, job_id, lane, platform, tasked, endpoints))
        except (collect_lane.NotReady, collect_lane.RunFailed) as error:
            raise collect_lane.step_failure(context, job_id, "files", error, load=False) from None
        result = answers[0] if len(answers) == 1 else task_lane.merged(answers, "")
        summary = result["report"].summary or {}
        reported = summary.get("files", {})
        landed, failed = {}, {}
        for file in wanted:
            entry = reported.get(file) or {"status": "failed", "error": "the command reported nothing of the file"}
            if entry.get("status") == "failed" or not entry.get("checksum_sha256"):
                failed[file] = entry.get("error") or "no checksum"
            else:
                landed[file] = entry
        version = files_version(landed)
        unmeasured = (summary.get("measured") or {}).get("failed", 0)
        if failed or unmeasured:
            # The files that landed are recorded before the run fails, so only a failed file shows failed (its
            # partition was planned and not materialized) and Dagster's retry runs the range again.
            for file, entry in landed.items():
                context.log_event(AssetMaterialization(asset_key=key, partition=file, metadata=file_metadata(entry),
                                                       tags={DATA_VERSION_TAG: version.value}))
            raise Failure(f"{job_id}: {len(failed)} of {len(wanted)} files failed, {unmeasured} objects unmeasured",
                          metadata={"failed": failed, "unmeasured": unmeasured}, allow_retries=True)
        for file, entry in landed.items():
            context.add_asset_metadata(file_metadata(entry), asset_key=key, partition_key=file)
        # A step that ran a Pipes session yields its output (dagster 1.13.27 requires_typed_event_stream).
        yield MaterializeResult(asset_key=key, data_version=version,
                                metadata={"outcome": result["outcome"], "files": len(landed)})

    tags = collect_lane.files_run_tags(platform, job_id, lane, job_list)
    sensor = AutomationConditionSensorDefinition(
        f"{job_id}_files_automation", target=[key], run_tags=tags, default_status=instigators.default_status(platform),
        emit_backfills=per_run is not None,
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description=f"Starts the new files of {job_id} once its plan added them, with its run's tags.")
    job = define_asset_job(f"{job_id}_files_job", selection=[key], partitions_def=files_partitions(job_id),
                           run_tags=tags, description=(
                               f"Materializes a file partition of {job_id} by hand with its run's tags: the one way "
                               "to start a file that failed twice again."))
    return files, sensor, job


# The job of a lane that builds its table's every row and commits nothing (contract checks.launch.lanes `job`).
REHEARSAL = "rehearsal"
# What a rehearsal records of its build's summary (kind_versions_build run_by_sido): counts and versions, no row.
REHEARSAL_FACTS = ("table", "served_edition", "code_version", "moved_inputs", "moved_code_or_edition", "rows", "diff",
                   "seconds", "phase_millis", "memory_peak_bytes", "duckdb_memory_limit_bytes", "pins")


def rehearsal_job(job_id, lane, platform, job_list):
    """`<lane>_rehearsal`: the lane's versions build with its keys, size and pool, every row built, checked and compared
    with the table's head, nothing committed. It is an op's job and no run of the lane's assets: a materialization would
    take the moved inputs and the new code version as handled, and the lane would not build them."""
    @op(name=f"{job_id}_rehearse", pool=collect_lane.pool(job_id, lane, platform))
    def rehearse(context):
        import boto3

        launch = pipes_launcher(context, platform, None, None, checks=False)
        extra = {f"{lane['env_prefix']}_REHEARSAL": "1", **collect_lane.engine_log_environment()}

        def rehearsed(argv, env):
            report = launch(argv, {**env, **extra})
            if report.failed:
                return report
            # The run's folder goes with the run, and an op's session carries no summary (pipes::outcome).
            summary = pathlib.Path(env[f"{lane['env_prefix']}_OUTPUT_DIR"]) / "summary.json"
            return report._replace(summary=json.loads(summary.read_text(encoding="utf-8")))

        def failure(why, report):
            return collect_lane.deterministic_failure(
                context, f"{job_id} rehearsal: {why}",
                collect_lane.memory_facts(platform, lane, report, context.log.warning, job_id))

        try:
            report = collect_lane.collect(
                job_id, context.run.run_id, boto3.client("secretsmanager", region_name=platform["region"]),
                boto3.client("ssm", region_name=platform["region"]),
                boto3.client("lambda", region_name=platform["region"]), context.log.info, rehearsed)["report"]
        except (collect_lane.NotReady, collect_lane.RunFailed) as error:
            raise failure(error, error.report) from None
        if report.summary["outcome"] != "rehearsed":
            raise failure(f"the build says {report.summary['outcome']}, not rehearsed", report)
        facts = {**{name: report.summary.get(name) for name in REHEARSAL_FACTS},
                 **collect_lane.memory_facts(platform, lane, report, context.log.warning, job_id)}
        # The line a person reads through prod-check logs-query.
        context.log.info(f"{job_id} rehearsal: {json.dumps(facts, ensure_ascii=False, sort_keys=True)}")
        return Output(None, metadata={"rehearsal": MetadataValue.json(facts)})

    @dagster_job(name=f"{job_id}_{REHEARSAL}", run_tags=collect_lane.run_tags(platform, job_id, lane, job_list),
                 description=f"Builds every row of {job_id} by hand, compares it with the head and commits nothing.")
    def rehearsal():
        rehearse()

    return rehearsal


def latest_evaluations(instance):
    """The quality job's `latest` (data-quality-check.py): {(table, check): (passed, {label: value})} of each check's
    newest completed evaluation."""
    def latest(wanted):
        found = {}
        for table, check in wanted:
            for record in instance.event_log_storage.get_asset_check_execution_history(
                    AssetCheckKey(table_key(table), check), limit=1, status=COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES):
                event = record.event.dagster_event if record.event else None
                if event is not None and event.event_specific_data is not None:
                    evaluation = event.event_specific_data
                    found[(table, check)] = (evaluation.passed, {name: value.value
                                                                 for name, value in (evaluation.metadata or {}).items()})
        return found
    return latest


def run_image(run):
    """The release image `run` ran in: its code origin's container_image, what the ECS run launcher starts
    (dagster-aws 1.13.27 EcsRunLauncher); None for a run launched otherwise, or none."""
    origin = run.job_code_origin if run is not None else None
    return origin.repository_origin.container_image if origin is not None else None


def spent_budget(metadata, max_retries):
    """Whether a failed NOT_STOPPED's `metadata` says the retry budget was spent: its SPENT, or, on a check a release
    before SPENT wrote (#2228 to #2292: only FAILED_RUNS), its count past `max_retries`, which is how that release
    decided it. Such a lane stopped before the marker existed and is asked again too (industrial_complex_edge_export,
    last failed 2026-12-10 12:20Z, was never asked: coordinator 2026-12-11). A rule's stop of that time with a count past
    the budget is asked once as well, and meets its rule again; that run writes SPENT, so it is not asked again."""
    if SPENT in metadata:
        return bool(metadata[SPENT].value)
    return FAILED_RUNS in metadata and int(metadata[FAILED_RUNS].value) > max_retries


def spent_before(instance, loads, image, max_retries):
    """{job_id: (its tables, the run's 시도 partition or None)} of `loads` ({job_id: its tables}) whose latest NOT_STOPPED
    check failed on a spent retry budget (spent_budget) in a run of another release than `image`. A table a run plans now, or one a rule stopped, is not.
    One read of every load's checks and one of their runs, whatever the number of lanes: the code server's ticks share a
    60 s limit (alarm_on_lane_incidents timed out on every tick from 2026-12-10 19:50Z on about 160 single reads, W136)."""
    latest = instance.event_log_storage.get_latest_asset_check_execution_by_key(
        [AssetCheckKey(key, NOT_STOPPED) for keys in loads.values() for key in keys])
    spent = {}
    for check, record in latest.items():
        if record.status != AssetCheckExecutionRecordStatus.FAILED or record.event is None:
            continue
        if spent_budget(record.event.dagster_event.event_specific_data.metadata or {}, max_retries):
            spent[check.asset_key] = record.run_id
    runs = {run.run_id: run for run in instance.get_runs(RunsFilter(run_ids=sorted(set(spent.values()))))} if spent else {}
    found = {}
    for job_id, keys in loads.items():
        stopped = [key for key in keys if key in spent and run_image(runs.get(spent[key])) not in (None, image)]
        if stopped:
            found[job_id] = (stopped, sido_partitions.of_run(runs.get(spent[stopped[0]])))
    return found


def release_sensor(loads, platform):
    """Asks again, once per release, for each load's tables stopped on a spent budget in a run of an earlier release
    (SPENT); `loads` is {job_id: (its tables, its job, whether it runs some of them alone: subsets)}. Dagster keeps a sensor's run keys, so a release asks a table
    once: a run of it that fails again spends the budget again and waits for the next release, its inputs or its code."""
    @sensor(name=RELEASE_SENSOR, jobs=[job for _, job, _ in loads.values()], default_status=instigators.default_status(platform),
            minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
            description="Asks again, once per release, for a load's tables stopped on a spent retry budget in a run of "
                        "an earlier release.")
    def ask(context):
        image = os.environ.get(CURRENT_IMAGE_ENV)
        if not image:
            yield SkipReason(f"no {CURRENT_IMAGE_ENV} here: no release to compare")
            return
        stopped = spent_before(context.instance, {job_id: keys for job_id, (keys, _, _) in loads.items()}, image,
                               collect_lane.step_retry(platform)["max_retries"])
        for job_id, (keys, partition) in sorted(stopped.items()):
            every, job, alone = loads[job_id]
            yield RunRequest(run_key=f"{job_id}@{image}", job_name=job.name, asset_selection=keys if alone else every,
                             partition_key=partition)
    return ask


# The materialization metadata entry the publisher records of each table a run committed: the newest snapshot that
# changed its rows (foundation_publisher_core lakehouse_data_commit::commit_line::SNAPSHOT_ID), the table's data version.
SNAPSHOT_ID = "snapshot_id"


def reported_heads(report):
    """{asset key: the snapshot the command recorded of it} of the tables the run changed: their data versions."""
    invocation = None if report is None else report.record
    return {} if invocation is None else {
        result.asset_key: str(result.metadata[SNAPSHOT_ID].value)
        for result in invocation.get_results(implicit_materializations=False)
        if isinstance(result, MaterializeResult) and SNAPSHOT_ID in (result.metadata or {})}


def changed_in(event, run_id):
    """Whether materialization `event` is of run `run_id` and that run changed the table: it recorded the snapshot it
    committed (SNAPSHOT_ID)."""
    materialization = event.asset_materialization if event else None
    return materialization is not None and event.run_id == run_id and SNAPSHOT_ID in materialization.metadata


def row_accounts(instance, tables, run_id):
    """{table: what this run's commits of it said became of the rows they read}: the `row_account` the shared commit
    records on the table's materialization (foundation_publisher_core lakehouse_data_commit::row_account), {} for a
    table the run did not commit (none of its rows may have changed)."""
    found = {}
    for table in tables:
        event = instance.get_latest_materialization_event(table_key(table))
        entry = (event.asset_materialization.metadata.get(ROW_ACCOUNT)
                 if event and event.asset_materialization and changed_in(event, run_id) else None)
        found[table] = entry.value if entry is not None else {}
    return found


def contract_definitions(job_id, lane, platform, declaration):
    """The blocking contract checks of the Lakekeeper tables load lane `job_id` writes, or None for a lane that writes
    none. The region rule is declared only once the 법정동 code tables it reads are on the catalog."""
    if not collect_lane.started_by_inputs(lane):
        return None
    rules = contract_rules.contract_rules(collect_lane.CONTRACTS)
    # A table with a data contract: a current table (<table>__current) has none, its parent's is judged.
    tables = [table for table in declaration["lanes"].get(job_id, {}).get("write", []) if table in rules]
    region = collect_lane.region_rule_here(declaration)
    pairs = [(table, check) for table in tables for check in rules.get(table, [])
             if region or check != contract_rules.REGION_CODES_PAIRED]
    if not pairs:
        return None

    # can_subset: a subset run judges its selected checks. Each one the op gives no verdict of is not judged
    # (in_selection), so a run that changed no table still gives Dagster every check it was asked for.
    @multi_asset_check(name=f"{job_id}_contract", can_subset=True, specs=[
        AssetCheckSpec(check, asset=table_key(table), blocking=True,
                       description=f"{check} of the data contract of {table} (contract_rules.py), after each load.")
        for table, check in pairs])
    def contract(context):
        import boto3

        # A run that left its tables at their previous data version wrote nothing to judge: the checks are skipped, as
        # they were when such a run did not materialize. A load gives each table it
        # committed that commit's snapshot (changed_in).
        run_id = context.run.run_id
        # Such a run gives no result of them: Dagster records each as skipped (a check op that is no typed event
        # stream may omit a check; 1.13.27 compute.py logs it, AssetCheckExecutionResolvedStatus.SKIPPED), so a WARN is
        # always a finding, never "not run" (coordinator 2026-12-16, W144).
        if not any(changed_in(context.instance.get_latest_materialization_event(table_key(table)), run_id)
                   for table in tables):
            context.log.info(f"{job_id}: no table changed in this run; its contract checks are skipped")
            return
        parameters = boto3.client("ssm", region_name=platform["region"])
        accounts = row_accounts(context.instance, tables, run_id)
        found = {(table, check): rest for table, check, *rest in collect_lane.contract_checks(
            job_id, tables, parameters, latest_evaluations(context.instance), accounts=accounts.__getitem__)}

        def verdict(table, check):
            passed, severity, metadata = found.get((table, check), (
                False, "ERROR", {"reason": "the catalog has no such table, though the load just materialized it"}))
            return AssetCheckResult(asset_key=table_key(table), check_name=check, passed=passed,
                                    severity=AssetCheckSeverity(severity), metadata=metadata)

        judged = [(table, verdict(table, check)) for table, check in pairs]
        if any(not result.passed and result.severity == AssetCheckSeverity.ERROR for _, result in judged):
            # A blocking check that refused fails the run; the same tables meet the same rule in a new run.
            collect_lane.no_run_retry(context)
        yield from in_selection((result for _, result in judged), context,
                                unjudged="the contract step gave no verdict of it")
        # A table the lane rebuilds was judged on its rebuild's branch (collect_lane.contract_checks): published when
        # none of its blocking checks refused it, `main` left as it is otherwise.
        rebuilt = collect_lane.rebuild_branches(job_id, declaration)
        refused = sorted({table for table, result in judged if table in rebuilt and not result.passed
                          and result.severity == AssetCheckSeverity.ERROR})
        if refused:
            context.log.warning(f"{job_id}: the rebuilds of {refused} stay on their branches: their contract refused them")
        elif rebuilt:
            try:
                for record in collect_lane.publish_rebuilds(job_id, parameters):
                    context.log.info(f"{job_id}: {json.dumps(record, ensure_ascii=False)}")
            except collect_lane.RunFailed as error:
                # A publish is a lakehouse write as a load is: its own exit is not retried in the run (W145).
                raise collect_lane.step_failure(context, job_id, "publish", error, load=True) from None

    return contract


def read_assets(job_ids, job_list):
    """`source_read/<job>` of each lane whose source drops what ended, at the job's landed bound."""
    held = [entry for entry in collect_lane.all_jobs(job_list) if entry["id"] in job_ids]
    return [spec.replace_attributes(freshness_policy=FreshnessPolicy.time_window(
                fail_window=datetime.timedelta(hours=spec.metadata["landed_within_hours"])))
            for spec in source_read_checks.assets(held)]


def definitions():
    platform = collect_lane.contract()
    job_list = collect_lane.jobs()
    lanes = collect_lane.lanes_here(platform)
    declaration = collect_lane.lakekeeper_declaration()
    # A load starts after the loads it reads (collect_lane.producers); a cycle of them is a contract error, named here
    # before Dagster refuses the ops' cycle without naming the lanes (W135, coordinator 2026-12-09).
    cycle = collect_lane.load_cycle(platform, job_list, declaration)
    if cycle:
        raise ValueError(f"the lanes {' -> '.join(cycle)} each read the one before as an input: one of them reads that "
                         "table at a pinned snapshot, and its lane says so in pinned_reads (config/aws-platform.contract.json)")
    assets, sensors, jobs, checks, loads = [], [], [], [], {}
    for job_id, lane in sorted(lanes.items()):
        if job_id in tile_lane.tile_lanes(lanes):
            # A tile lane is its five assets (tile_lane.py), not one lane asset.
            tile_assets, tile_sensor, tile_jobs, inputs_sensor = tile_lane.definitions(
                job_id, lane, platform, job_list, CODE_CHANGED,
                [table_key(table) for table in declaration["lanes"][job_id]["select"]])
            assets.extend(tile_assets)
            sensors.extend([tile_sensor, inputs_sensor])
            jobs.extend(tile_jobs)
            continue
        if edition_lane.by_edition(lane):
            # A lane by edition exports each edition in a partition of its own; its tables commit them.
            tables = lane_keys(job_id, lane, declaration)
            edition_assets, edition_sensor, edition_job = edition_lane.definitions(
                job_id, lane, platform, job_list, lane_inputs(job_id, lane, platform, job_list, declaration)[0],
                (lane_code_version(lane, tables), export_version(job_id, lane, declaration)),
                start_condition(lane),
                lambda context, key: pipes_launcher(context, platform, key, COLLECTED, checks=False),
                step_retry_policy(platform))
            assets.extend(edition_assets)
            sensors.append(edition_sensor)
            jobs.append(edition_job)
        asset, lane_sensor, job = lane_definitions(job_id, lane, platform, job_list, declaration)
        assets.append(asset)
        sensors.extend(filter(None, [lane_sensor]))
        jobs.append(job)
        if collect_lane.started_by_inputs(lane):
            keys = lane_keys(job_id, lane, declaration)
            loads[job_id] = (keys, job, subsets(lane, keys))
        if "files" in lane:
            files, files_sensor, files_job = files_definitions(job_id, lane, platform, job_list)
            assets.append(files)
            sensors.append(files_sensor)
            jobs.append(files_job)
        checks.extend(filter(None, [contract_definitions(job_id, lane, platform, declaration)]))
    if loads:
        sensors.append(release_sensor(loads, platform))
        sensors.extend(approved_rebuilds.sensors(loads, assets, platform, job_list, declaration))
    if any(restored_database.spec(lane) for lane in lanes.values()):
        sensors.append(restored_database.sweep_sensor(platform))
    # The console's run-now requests start the lane jobs here (operator_requests.py).
    sensors.extend(operator_requests.sensors(jobs, platform))
    # Started by launch-run alone (contract checks.launch.lanes), never by the console.
    rehearsals = [rehearsal_job(job_id, lanes[job_id], platform, job_list)
                  for job_id, entry in sorted(platform["checks"]["launch"]["lanes"].items())
                  if entry.get("job") == REHEARSAL and job_id in lanes]
    collectors = Definitions(assets=[*assets, *read_assets(set(lanes), job_list)], asset_checks=checks, sensors=sensors,
                             jobs=[*jobs, *rehearsals])
    # Each Lakekeeper table a lane here writes (its write grants: one writer each) is maintained the day
    # it changed, after the assets that materialize it. Read from the lanes' asset keys alone, the three tables of the
    # place-link lane, cut into slices, had no maintenance (W134 2026-12-10, retiring the host's lakehouse_maintenance).
    materialized_by = {}
    for job_id, lane in lanes.items():
        keys = lane_keys(job_id, lane, declaration)
        for table in declaration["lanes"].get(job_id, {}).get("write", []):
            materialized_by[table] = [table_key(table)] if table_key(table) in keys else keys
    tables = sorted(materialized_by)
    # The catalog outbox is delivered after a collector here wrote (its orphan_candidate.displaced rows),
    # and after a load whose job writes a node the pipeline graph says emits outbox events (W130).
    relay = outbox.definitions([asset_key(job_id) for job_id, lane in sorted(lanes.items())
                                if not collect_lane.started_by_inputs(lane) or collect_lane.emits_events(job_id)],
                               inputs_changed(), platform)
    # The audit chain's import and witness, defined once the contract's audit.enabled is on.
    # W135: the stores outside the catalog that a lane observes (observed.py).
    return Definitions.merge(collectors, alerts.definitions(), maintenance.definitions(tables, materialized_by=materialized_by), relay,
                             audit.definitions(platform), observed.definitions(observed.observed_by(lanes), platform),
                             matching.definitions(platform), privacy.definitions(platform),
                             member_standing.definitions(platform))
