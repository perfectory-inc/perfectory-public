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
  judges it, so a refused gate is a failed check of the table and its run fails, after what else it loaded is published
  when the load left out what the gate refused (past_what_it_left_out);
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
  files as the dynamic partitions of `collect/<job>/files`; LACKING starts a run of each new one, which records each
  file as its partition with its Bronze object, and at each later plan of each one still lacking, whatever ended its
  run (2026-12-03 W101e note: the JobBus's lease and attempts are Dagster's partitions and retries);
- a lane whose files have a `task` (the V-World sweep's RAON archives) has its
  plan add those files (`task_files`) as partitions with the task's key prefix, and its files step has that ECS task bring
  them before it lands them (task_lane.bring): the one step off Graviton the contract names. An attended plan run's
  tag task_lane.MAX_TASK_FILES_TAG limits the files that plan gives the task;
- a lane whose `files` state `unfetched_within_hours` (the V-World sweep) is held to what Bronze lacks of what it
  lists (the host's "listed but not in Bronze" page, gone with the host's sweep in #1949): its plan
  reports per source the files Bronze lacks, whatever its limits, with the oldest provider date among them, and the
  plan's blocking check `unfetched` fails when one is older than the bound (`unfetched_result`), so its run fails
  and alerts.py's run failure alarm reports it, as a load's contract check does.
"""

import contextlib
import datetime
import functools
import hashlib
import json
import operator
import os
import pathlib
import signal
import subprocess

from dagster import (AssetCheckEvaluation, AssetCheckKey, AssetCheckResult, AssetSelection, AssetCheckSeverity, AssetCheckSpec,
                     AssetKey, MetadataValue, Output,
                     AssetMaterialization, AssetPartitionStatus, AssetSpec, AutomationCondition,
                     AutomationConditionSensorDefinition,
                     Backoff, BackfillPolicy, DagsterExecutionInterruptedError, DagsterRunStatus, DataVersion,
                     Definitions, DynamicPartitionsDefinition, Failure, FreshnessPolicy, Jitter,
                     MaterializeResult, PipesTempFileContextInjector, PipesTempFileMessageReader, RetryPolicy,
                     RunsFilter, TableColumn, TableColumnConstraints, TableSchema,
                     define_asset_job, multi_asset, multi_asset_check, open_pipes_session)

HERE = pathlib.Path(__file__).resolve().parent
from foundation_dagster import alerts  # noqa: E402
from foundation_dagster import audit  # noqa: E402
from foundation_dagster import code_change  # noqa: E402
from foundation_dagster import collect_lane  # noqa: E402
from foundation_dagster import instigators  # noqa: E402
from foundation_dagster import contract_judge  # noqa: E402
from foundation_dagster import contract_rules  # noqa: E402
from foundation_dagster import court_sale_days  # noqa: E402
from foundation_dagster import data_status  # noqa: E402
from foundation_dagster import edition_lane  # noqa: E402
from foundation_dagster import findings  # noqa: E402
from foundation_dagster import maintenance  # noqa: E402
from foundation_dagster import matching  # noqa: E402
from foundation_dagster import service_redeploy  # noqa: E402
from foundation_dagster import observed  # noqa: E402
from foundation_dagster import operator_requests  # noqa: E402
from foundation_dagster import event_log_cleanup  # noqa: E402
from foundation_dagster import member_standing  # noqa: E402
from foundation_dagster import privacy  # noqa: E402
from foundation_dagster import approved_rebuilds  # noqa: E402
from foundation_dagster import contract_check, refetch, rehearsal_lane, table_move, table_release  # noqa: E402
from foundation_dagster import restored_database  # noqa: E402
from foundation_dagster import serving_clearing  # noqa: E402
from foundation_dagster import sido_partitions  # noqa: E402
from foundation_dagster import source_delivery  # noqa: E402
from foundation_dagster import source_read_checks  # noqa: E402
from foundation_dagster import task_lane  # noqa: E402
from foundation_dagster import tile_lane  # noqa: E402
from foundation_dagster import acceptance_gates  # noqa: E402
from foundation_dagster.dagster_internals import (  # noqa: E402
    COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES, DATA_VERSION_TAG, SYSTEM_METADATA_KEY_SOURCE_ASSET_OBSERVATION,
    AssetCheckEvaluationTargetMaterializationData, PartitionKeyFilter, _get_output_asset_events,
    extract_data_provenance_from_entry, extract_data_version_from_entry)

GROUP = "collect"
READY = "ready"
COLLECTED = "collected"
LOADED = "loaded"
# The assets of the Bronze sources the files' lanes land (bronze_key).
BRONZE = "bronze"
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
# Failed beside NOT_STOPPED when the budget, not a rule, stopped the table: released() asks for it once more when the
# release changes. 78 of the 103 lanes run only the publisher's Rust and have no code version of their own
# (collect_lane.code_version digests platform_files), so a fix of the Rust alone left a stopped lane stopped until an
# input moved.
WITHIN_BUDGET = "within_retry_budget"
# The release as an asset nothing runs: its code version is the image the code server runs (DAGSTER_CURRENT_IMAGE,
# infra/aws/code-servers.tf), so a new release is a code version change that any condition can read.
RELEASE = AssetKey(["release"])
CURRENT_IMAGE_ENV = "DAGSTER_CURRENT_IMAGE"


# What handles a start: a request or a materialization. Dagster 1.13.27's since_last_handled() also counts the asset's
# first evaluation, so eager() never starts a new asset (W109e: the first load and collectors waited for a hand start);
# Dagster's documented way to start what was missing before the condition saw it (docs: customizing on_missing).
HANDLED = (AutomationCondition.newly_requested() | AutomationCondition.newly_updated()).with_label("handled")

# A provider's file: asked for when its plan adds it and again at every later plan while Bronze lacks it, unless a run of
# it is in progress, so what a failed or cancelled run left comes at the lane's next beat, not by hand.
LACKING = (AutomationCondition.missing() & ~AutomationCondition.in_progress()
           & (AutomationCondition.newly_missing() | AutomationCondition.any_deps_updated())).with_label("lacking")

# A load's table that a run did not reach before its time limit (coordinator 2026-12-08, W121g). Each table is its own
# asset; a run that stops at its time limit (the HUB family: "the next run starts there") names the tables it finished,
# and every other selected table records this check failed and nothing built (WAITING). The next tick asks for exactly the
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


def until_asked(event):
    """`event` (true on one tick) as a status that holds until the lane's sensor next asks (two events made a status
    with since(), docs: declarative automation, status vs events). A request on the tick that sees the event does not
    end it, as that run may have run the old code: the event asks once more."""
    return event.since(AutomationCondition.newly_requested() & ~event)


def released(key):
    """A load's table whose latest run failed on a spent retry budget (WITHIN_BUDGET), not on a rule, and a release has
    changed since the lane's sensor last asked: asked for once a release. The first evaluation sees no change
    (code_version_changed() has nothing to compare), so sensors switched on ask nothing by it."""
    return (AutomationCondition.any_checks_match(AutomationCondition.check_failed())
            .allow(AssetSelection.checks(AssetCheckKey(key, WITHIN_BUDGET)))
            & AutomationCondition.execution_failed()
            & until_asked(AutomationCondition.asset_matches(RELEASE, AutomationCondition.code_version_changed()))
            ).with_label("released")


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


def failed_runs(instance, run_id, seen, partition=None):
    """This run's place in its tables' streak of failed runs with nothing changed (FAILED_RUNS; of a lane cut into 시도,
    its partition's alone): one more than a table's previous failed run counted when that run saw the same versions
    (`seen`, versions_seen), the count an earlier attempt of this run gave, else 1. A run that waited or succeeded ends a streak: its NOT_STOPPED carries no count."""
    count = 1
    for each, versions in seen.items():
        for record in instance.event_log_storage.get_asset_check_execution_history(
                AssetCheckKey(each, NOT_STOPPED), limit=1, status=COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES,
                partition_filter=PartitionKeyFilter(key=partition)):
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
# W134). So the change is a status until this lane's sensor next asks (until_asked); Dagster 1.13.27 has no state
# operand of a code version not yet materialized. It asks once no run of the table or of its inputs is in progress.
CODE_CHANGED = (until_asked(AutomationCondition.code_version_changed())
    & ~AutomationCondition.in_progress() & ~AutomationCondition.any_deps_in_progress()).with_label("code_changed")


# A run is landing files of a source the load reads: the load waits for its end, as eager() waits for an input's run.
# No run makes the source's own asset (bronze_key), so the files' asset above it is asked.
RECEIVING = (AutomationCondition.any_deps_match(AutomationCondition.any_deps_in_progress())
             .allow(AssetSelection.key_prefixes(BRONZE, include_sources=True))).with_label("receiving")


def once_received(condition, deps):
    """`condition` of a lane with the inputs `deps`, held while files of a source among them land (RECEIVING)."""
    return condition & ~RECEIVING if any(isinstance(dep, AssetKey) and dep.path[0] == BRONZE for dep in deps) else condition


def waiting(key):
    """A load that waits: its ready check failed in its last run (not ready, nothing read), and the contract's
    waiting load cadence ticked since (contract collect.waiting_load_reason, W109g). Dagster 1.13.27's
    any_checks_match(...).allow() keeps the checks of the selection only (check_operators.py _get_check_keys)."""
    platform = collect_lane.contract()
    return (AutomationCondition.any_checks_match(AutomationCondition.check_failed())
            .allow(AssetSelection.checks(AssetCheckKey(key, READY)))
            & AutomationCondition.cron_tick_passed(*collect_lane.cron_of(platform["collect"]["waiting_load"]))
            ).with_label("waiting")


def start_condition(lane, key=None, table=None, gathered=None):
    """Every lane's one condition: eager() without its wait for missing inputs, since a collector that
    has not run yet must not stop the load of the others' objects; a new or missing asset starts on its own (HANDLED).
    A load's trigger is its inputs' data version change, or, while it waits for the catalog, the waiting cron's tick
    (waiting; `key` is the lane's asset that holds its ready check: the lane's assets run together, so starting it
    starts them all), or, while its latest run failed, the same tick (failed_again, each table, `key` or `table`), or, once
    its failures spent the retry budget, a new release (released); its
    own code version change starts it beside that, once no run of it is in progress (CODE_CHANGED). A collector's
    trigger is its source's beat instead: at the beat, kept until it is handled, only when no run of the lane is in
    progress; its code version starts nothing, since each source is collected once a day (owner 2026-11-26). A load
    that also has a beat (a computed current table, whose answer moves with the day) starts at it too. With `gathered`
    (cron, timezone), its inputs' changes start it once a tick of that together, not each: its run reads the nation
    whole however little moved (contract collect.sido_partitions.starts)."""
    if collect_lane.started_by_inputs(lane):
        trigger = INPUTS_CHANGED
        if gathered is not None:
            cron, timezone = gathered
            trigger = (trigger.since(HANDLED) & AutomationCondition.cron_tick_passed(cron, cron_timezone=timezone).since(HANDLED)
                       ).with_label("gathered")
        if key is not None:
            trigger = trigger | waiting(key)
        if "beat" in lane:
            cron, timezone = collect_lane.beat(lane)
            trigger = trigger | AutomationCondition.cron_tick_passed(cron, cron_timezone=timezone).with_label("beat")
        if (key or table) is not None:
            trigger = trigger | failed_again(key or table) | released(key or table)
        started = (inputs_changed(trigger) | CODE_CHANGED).with_label("inputs_or_code_changed")
        return started if table is None else (started | cut_off(table)).with_label("inputs_changed_or_cut_off")
    condition = AutomationCondition.eager().without(~AutomationCondition.any_deps_missing()).replace("handled", HANDLED)
    cron, timezone = collect_lane.beat(lane)
    return condition.replace("any_deps_updated", AutomationCondition.cron_tick_passed(cron, cron_timezone=timezone)
                             ).with_label("beat")


def inputs_changed(trigger=INPUTS_CHANGED):
    """A load's condition on its inputs (start_condition, which adds its own code's change: CODE_CHANGED), and the
    sources' delivery read's (source_delivery.py: its inputs' change)."""
    return (AutomationCondition.eager().without(~AutomationCondition.any_deps_missing()).replace("handled", HANDLED)
            .replace("any_deps_updated", trigger).with_label("inputs_changed"))


def selected_tables_environment(lane, keys, selected):
    """`<env_prefix>_SELECTED_TABLES` when Dagster asked for some of a load's tables: the command runs only what writes
    them (the HUB family's members, W121g). Nothing when it asked for all of them, or for a lane that is no load."""
    chosen = [each for each in keys if each in selected]
    if not collect_lane.started_by_inputs(lane) or len(chosen) == len(keys):
        return {}
    return {f"{lane['env_prefix']}_SELECTED_TABLES": ",".join(".".join(each.path[1:]) for each in chosen
                                                            if each.path[0] == "iceberg")}


def sections_environment(lane, chosen, versions):
    """`<env_prefix>_SECTIONS`: the sections of its document a run makes, each with its code version, which the command
    keeps with what it made (land_sections_sync.rs)."""
    return {f"{lane['env_prefix']}_SECTIONS": ",".join(f"{each.path[-1]}={versions[each]}" for each in chosen)}


def subsets(lane, keys):
    """Whether Dagster may ask a lane for some of its assets (the contract's selects_tables_reason): a lane of tables
    only when its command reads the selection (selects_tables); a lane of other assets as before."""
    if lane.get("selects_tables", False):
        return True
    return not any(each.path[0] == "iceberg" for each in keys)


def finished_keys(keys, selected, report):
    """The tables a run finished: those Dagster selected, and of them the ones the command says it finished when it names
    them (`tables` in its outcome's summary: a family run stopped at its time limit, W121g), each with the current table
    its commit keeps."""
    chosen = [each for each in keys if each in selected]
    tables = None if report is None else (report.summary or {}).get("tables")
    done = None if tables is None else {table_key(f"{table}{role}") for table in tables for role in ("", "__current")}
    return [each for each in chosen if done is None or each.path[0] != "iceberg" or each in done]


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


def freshness_policy(lane):
    """A collector's freshness: its asset fails when no run read its source to the end in time. Every such run
    materializes, changed or not (collector() below). In time is the days its source contract states (`freshness`, a
    window from the last materialization), else its beat: the run of each beat has materialized by the next one
    (Dagster's cron policy, a deadline at each beat and a lower bound of the beat's smallest interval). W134,
    coordinator 2026-12-10: 18 of the 19 collectors stated no freshness, so one that stopped running failed nothing.

    A load runs when its inputs change, so its age alone says nothing: alerts.py holds it to its inputs (judge_behind,
    which also counts one never made though its inputs were), and a source that brings nothing new is named by the
    delivery check (source_delivery.py). dagster 1.13 freshness_evaluator.py; alerts.py posts a FAIL."""
    if collect_lane.started_by_inputs(lane) or lane.get("started_by") == collect_lane.HAND:
        return None
    days = collect_lane.freshness_days(lane)
    if days is not None:
        return FreshnessPolicy.time_window(fail_window=datetime.timedelta(days=days))
    return instigators.each_beat(lane["beat"])


def lane_job_name(job_id):
    """The lane's job: not the lane's own name, which its op has (a job's graph takes the job's name, and Dagster
    refuses two node definitions of one name in a repository)."""
    return f"{job_id}_job"


def asset_key(job_id):
    return AssetKey(["collect", job_id])


def files_key(job_id):
    """The asset of the provider files of lane `job_id`, one dynamic partition per file."""
    return AssetKey(["collect", job_id, "files"])


def bronze_key(source):
    """The asset of one Bronze source (`bronze/source=<slug>`) a files' lane lands. A lane's files are one asset whatever
    their source, so a load that read them started on every source's files; this one's data version moves only when its
    own files land (files_step)."""
    return AssetKey([BRONZE, source.rpartition("=")[2]])


def files_partitions(job_id):
    return DynamicPartitionsDefinition(name=f"{job_id}_files")


def output_keys(job_id, lane, declaration):
    """What a lane's readers depend on: its files' asset when it has files (they land there; lane_inputs names the
    sources of them it reads), else its own assets (lane_keys: a load's tables, a collector's own key). A load lane that
    read the own key of a load producer depended on an asset nothing makes and never started on its inputs (W129,
    2026-12-04: the B5 Gold builds behind the Silver loads). A tile lane's readers wait for its map, not for each archive
    the map is made of."""
    if "tiles" in lane:
        return [tile_lane.key(lane, tile_lane.MERGED)]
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
    """The lane's assets: a collector's own key; a load's tables (its write grants in the Lakekeeper declaration); each
    section of the document a lane makes (collect_lane.sections); a lane
    started by its inputs that writes no table of the catalog (the profile export, which reads it and writes serving
    objects, W129; the old Gongzzang's listing import, which writes the listing store), its own key; a tile lane, its three (tile_lane.py)."""
    if "tiles" in lane:
        return tile_lane.keys(lane)
    if "sections" in lane:
        return [AssetKey([*asset_key(job_id).path, name]) for name in collect_lane.sections(job_id, lane)]
    if not collect_lane.started_by_inputs(lane):
        return [asset_key(job_id)]
    grants = declaration["lanes"].get(job_id, {})
    if grants.get("write"):
        return [table_key(table) for table in grants["write"]]
    return [asset_key(job_id)]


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
    code to report it. A gate only a Dagster check judges (parcel_source_resolution, table_health.py) is not."""
    return any(not path.startswith(CHECK_MODULES) for path in acceptance_gates.gate(gate)["implementation"]["evaluatedBy"])


def data_version(instance, key, wrote, run_id, partition=None):
    """The data version a run whose command ran gives asset `key`: the run's id when
    it wrote something new or the asset has none yet; otherwise the asset's previous one (of its partition `partition`,
    sido_partitions; the newest of any for a run of several), so nothing downstream starts."""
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
    """The owner's approval (code_change.approval, or the approved plan's tag) as FIRST_BUILD_ENV for a national run;
    nothing for a run of one 시도 (sido_partitions.RunScope), which builds no national table, or one without it."""
    return {FIRST_BUILD_ENV: reason} if reason and not sido else {}


# A load's run that held instead of running its command (code_change.held), or whose versions build held for an input's
# current table not built yet (collect_lane.HELD): its outcome.
HELD = collect_lane.HELD


# A probe (owner 2026-12-17): a run that holds the contract's one 시도 (collect.probe) of a table cut into 시도
# (sido_partitions) builds it under the new code instead, before the others it holds. No key added, changed or removed (the
# build diffs against the head) is the same result: the code version the table was built under stays the lane's effective
# one (EFFECTIVE), which the other held 시도 are then built under (code_environment of the probe's 시도), so the build sees
# no code change and stays incremental. Rows appended are another result: the other 시도 stay held, and the lane stays
# on the owner's January list (prod_check code-changed-lanes reads PROBE). The approved rebuilds' runs (PLAN_TAG) probe
# nothing.
EFFECTIVE = "perfectory-platform/effective-code-version"
PROBE = "perfectory-platform/probe"


def code_environment(instance, key, versions, partitions=()):
    """The code version a run gives its build when its tables (partitions `partitions`) settled under their current code
    by a probe that changed nothing: the one they were all built under (EFFECTIVE); nothing otherwise."""
    if not versions or any(now != before for now, before in versions):
        return {}
    records = [alerts.settled(instance, key, each) for each in partitions or [None]]
    under = {getattr((record.asset_materialization.metadata or {}).get(EFFECTIVE), "value", None) if record is not None
             else None for record in records}
    return {collect_lane.CODE_VERSION_ENV: under.pop()} if len(under) == 1 and None not in under else {}


def candidate_facts(wrote_before, root, candidates, key, heads, first_build=None):
    """The metadata of table `key`'s materialization by a run whose rows of it stand on a candidate
    (collect_lane.candidate_setting) until its contract step judged them: alerts.CANDIDATE with the run's group `root`.
    `first_build` (first_build_environment) goes with it: the contract step builds the current tables. Nothing for a
    table without one, or one this run left alone. A failed attempt before this one (`wrote_before`) may
    have committed what it could not say (step_results drops a failed run's materializations), so then every one."""
    here = key.path[0] == "iceberg" and f"{'.'.join(key.path[1:])}=" in {
        pair[:pair.index("=") + 1] for pair in candidates.split(",") if "=" in pair}
    return {alerts.CANDIDATE: root, **(first_build or {})} if here and (key in heads or wrote_before) else {}


def left_out_of(summary, table):
    """The metadata of `table`'s materialization by a run whose command left something of it out (collect_lane.LEFT_OUT):
    what, in words. Nothing for a table that took all Bronze holds."""
    names = ((summary or {}).get(collect_lane.LEFT_OUT) or {}).get(table)
    return {collect_lane.LEFT_OUT: ", ".join(names)} if names else {}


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


def check_names(key, done):
    """The extras that name the checks of asset `key` a command reports (foundation_publisher_core::pipes)."""
    return {"check_asset_key": key.to_escaped_user_string(), "ready_check": READY, "done_check": done}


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
    extras = check_names(key, done) if checks else {}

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


def of_each_sido(context, results, built, stopped=frozenset()):
    """The step's `results` (in_selection) of a run of a table cut into 시도 (sido_partitions), said of each. Of a run of a
    range of them, Dagster 1.13.27 materializes every one it was asked for and gives none of them a check's verdict
    (execute_step, AssetCheckResult.to_asset_check_evaluation). So only the `built` ones ({asset: its 시도}) are
    materialized, by the function Dagster makes its own with, and the asset's output says no more than that what follows it
    may run; each check cut as the assets are is recorded for every 시도 of the run, NOT_STOPPED failed for the `stopped` ones
    ((asset, 시도)), whose rows a rule refused. What refused them warns here: a failed step would keep the contract step from
    publishing the others, after which it fails the run (findings.LOAD_CLEAN, which a lane without that step judges itself)."""
    asked = sido_partitions.run_partitions(context)
    # A verdict given before the materialization of its partition is of the one before to Dagster, and no condition reads it
    # (AssetCheckPartitionInfo.is_current): a 시도 that waited was never asked for again.
    results = sorted(results, key=lambda each: not isinstance(each, MaterializeResult))
    if not asked or (context.has_partition_key and all(built[each] == asked for each in context.selected_asset_keys)):
        yield from results
        return
    assets_def = context.assets_def
    cut = {spec.key for spec in assets_def.check_specs if spec.partitions_def is not None}

    @functools.cache
    def target(key, sido):
        # What the verdict is of: Dagster takes a failed check of an older materialization for none.
        records = sido_partitions.materializations(context.instance, key, sido, 1).records
        return AssetCheckEvaluationTargetMaterializationData(
            storage_id=records[0].storage_id, run_id=records[0].run_id, timestamp=records[0].timestamp) if records else None

    for result in results:
        if isinstance(result, MaterializeResult) and built[result.asset_key] != asked:
            if built[result.asset_key]:
                yield from _get_output_asset_events(
                    result.asset_key, built[result.asset_key],
                    Output(None, metadata=result.metadata, data_version=result.data_version), None, {},
                    context.get_step_execution_context(), assets_def.execution_type)
            # With this key Dagster records nothing of the output (_log_materialization_or_observation_events_for_asset).
            yield Output(None, assets_def.get_output_name_for_asset_key(result.asset_key),
                         metadata={SYSTEM_METADATA_KEY_SOURCE_ASSET_OBSERVATION: True})
        elif isinstance(result, AssetCheckResult) and (
                check := AssetCheckKey(result.asset_key, result.check_name)) in cut:
            yield from (AssetCheckEvaluation(
                asset_key=result.asset_key, check_name=result.check_name, partition=each, severity=result.severity,
                passed=result.passed and not ((result.asset_key, each) in stopped and result.check_name == NOT_STOPPED),
                metadata=result.metadata or {}, description=result.description,
                target_materialization_data=target(result.asset_key, each)) for each in asked)
            yield Output(None, assets_def.get_output_name_for_asset_check_key(check))
        elif isinstance(result, AssetCheckResult) and stopped and not result.passed and result.check_name != findings.LOAD_CLEAN:
            yield result._replace(severity=AssetCheckSeverity.WARN)
        else:
            yield result


def past_what_it_left_out(results, summary):
    """The load step's `results`, where the check of a gate that refused a file warns once the command went on without that
    file: a failed step would keep the contract step from publishing the tables that loaded, after which it fails the run
    (findings.LOAD_CLEAN). The check names its file, and `to_see` in the `summary` what was left out; a gate that refused
    rows that did load blocks as ever."""
    left_out = ((summary or {}).get(findings.SUMMARY_KEY) or {}).get("to_see") or {}

    def refused(check):
        return not check.passed and getattr((check.metadata or {}).get("file"), "value", None) in left_out

    return [each._replace(severity=AssetCheckSeverity.WARN)
            if isinstance(each, AssetCheckResult) and refused(each) else each for each in results]


def step_results(report, defaults, facts, version=None, decided=False, facts_of=lambda key: None):
    """The step's results: what the command reported through Pipes, each with the run's own `facts` added, then each
    of `defaults` (a declared check, a materialization) that the command did not report.

    A materialization is at `version(key)` (data_version); without `version` the run materializes nothing (it failed,
    or it asked nothing before its command), and what the command reported of it is dropped. With `decided` (a run that
    failed) the step's own verdict on each of `defaults` stands over what the command reported of it, and what else the
    command reported stands beside it: a refused acceptance gate's check (addendum on stage 5). `facts_of(key)`: what a
    materialization alone also says (candidate_facts)."""
    invocation = None if report is None else report.record

    def with_facts(result):
        metadata = {**(result.metadata or {}), **facts}
        if isinstance(result, AssetCheckResult):
            return AssetCheckResult(asset_key=result.asset_key, check_name=result.check_name, passed=result.passed,
                                    severity=result.severity, metadata=metadata, description=result.description)
        return MaterializeResult(asset_key=result.asset_key, metadata={**metadata, **(facts_of(result.asset_key) or {})},
                                 data_version=version(result.asset_key))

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
    starts them, LACKING) and those a run not yet finished is materializing, queued ones too
    (Dagster's IN_PROGRESS: a planned materialization of an unfinished run; dagster 1.13.27
    DagsterInstance.get_status_by_partition, _core/storage/partition_status_cache.py). A failed partition is neither:
    this plan asks for it again, and the check counts it until a run lands it (W123m)."""
    partitions = files_partitions(job_id)
    keys = instance.get_dynamic_partitions(partitions.name)
    status = instance.get_status_by_partition(files_key(job_id), keys, partitions) or {}
    return {*added, *(key for key, value in status.items() if value == AssetPartitionStatus.IN_PROGRESS)}


def lane_inputs(job_id, lane, platform, job_list, granted):
    """What a lane reads, as its assets' deps, and the tables of them: a load depends on what its producers write that it
    reads (a load producer's tables it selects, the sources of a collector's files it reads (bronze_key), else the
    producer's own asset: a collector's), and a lane on each observed source it reads (observed.py: a sensor records the store's head when it moves, W135)."""
    lanes = platform["collect"]["lanes"]
    reads = {table_key(table) for table in collect_lane.input_tables(job_id, lane, granted)}

    def outputs(other):
        read = collect_lane.bronze_read(job_id, other, platform) if "files" in lanes[other] else None
        return output_keys(other, lanes[other], granted) if read is None else map(bronze_key, read)

    deps = [key for other in collect_lane.producers(job_id, platform, job_list, granted)
            for key in outputs(other)
            if key.path[0] != "iceberg" or key in reads] if collect_lane.started_by_inputs(lane) else []
    deps += [observed.key(name) for name in lane.get("observes", [])]
    return deps, reads


def lane_code_version(job_id, lane, declaration):
    """One version of a lane's tables (collect_lane.asset_code_version of each): that of a lane by edition's editions and
    exports, so a table made again, empty, lists every edition again and none is committed from an export made before."""
    return edition_lane.digest([collect_lane.asset_code_version(lane, each)
                                for each in lane_keys(job_id, lane, declaration)])


def settled_versions(instance, lane, keys, partition=None):
    """[(its code version now, the one it last settled under)] of each asset of `keys`: what code_change judges."""
    return code_change.together(lane, [
        (collect_lane.asset_code_version(lane, each), settled_code_version(instance, each, partition)) for each in keys])


def edition_rebuild(job_id, lane, platform, tables):
    """`rebuild(context)` of edition_lane.definitions: what the lane's own run is given (code_change.environment), None
    while it is held (code_change.held): its commit would hold too, so nothing is listed or exported for it."""
    def rebuild(context):
        versions = settled_versions(context.instance, lane, tables)
        approved = code_change.approval(platform, job_id, context.run.tags, versions)
        return None if code_change.held(lane, bool(approved), versions) else code_change.environment(lane, versions)
    return rebuild


def tile_hold(job_id, lane, platform):
    """`held(context, key, prefixes)` of tile_lane.definitions: the code version a bake or a merge of `prefixes` of asset
    `key` is held at (code_change.held), judged by what each prefix last settled, None to run."""
    def held(context, key, prefixes):
        now = collect_lane.files_version(tile_lane.PARTITION_SHAPE)
        # A prefix a map already built gains is a day's input; a map never built waits like any first build.
        unbuilt = now if context.instance.get_latest_materialization_event(key) else None
        versions = [(now, settled_code_version(context.instance, key, prefix) or unbuilt) for prefix in prefixes]
        approved = code_change.approval(platform, job_id, context.run.tags, versions)
        return code_change.held(lane, bool(approved), versions)
    return held


def lane_definitions(job_id, lane, platform, job_list, declaration=None):
    """The assets, the automation sensor and the job of lane `job_id`. A lane by edition's tables commit its exports
    (edition_lane.py): they depend on those, and its inputs are its editions'."""
    load = collect_lane.started_by_inputs(lane)
    hand = lane.get("started_by") == collect_lane.HAND
    keys = lane_keys(job_id, lane, declaration or {"lanes": {}})
    key = keys[0]
    # A document's sections start, wait and fail each by itself, so each holds the checks that a lane's first asset holds
    # for them all.
    sections = collect_lane.sections(job_id, lane, job_list)
    leads = keys if sections else [key]
    group = collect_lane.kind(job_id, lane, job_list)
    granted = declaration or {"lanes": {}}
    deps, reads = lane_inputs(job_id, lane, platform, job_list, granted)
    if edition_lane.by_edition(lane):
        deps = edition_lane.commit_deps(job_id)

    def deps_of(each):
        """What asset `each` starts on: of a document's section, the tables its own folder reads and the files it is put
        beside; not a collector, whose rows it reads from those tables."""
        read = sections.get(each.path[-1])
        return deps if read is None else [
            dep for dep in deps if (".".join(dep.path[1:]).removesuffix("__current") in read if dep.path[0] == "iceberg"
                                    else collect_lane.started_by_inputs(platform["collect"]["lanes"][dep.path[1]]))]

    done = LOADED if load else COLLECTED
    unfetched_hours = collect_lane.unfetched_within_hours(lane)
    unfetched_specs = [AssetCheckSpec(UNFETCHED, asset=key, blocking=True, description=(
        f"Bronze holds every file the lane lists within {unfetched_hours} hours of its provider date: "
        "a failure fails the run, which the run failure alarm reports."))] if unfetched_hours else []

    parts = sido_partitions.definition(platform) if collect_lane.cut_into_sido(job_id, lane, job_list) else None
    # Its sensor asks for every 시도 that is to be built at once: Dagster makes a backfill of one run of them.
    one_run = job_id in collect_lane.in_one_run(platform, {job_id: lane}, job_list)
    gathered = collect_lane.cron_of(platform["collect"]["sido_partitions"]["starts"]) if one_run else None
    # The checks a condition reads are cut as the tables are: Dagster takes an unpartitioned check for the partition that
    # materialized last alone (AssetCheckExecutionRecord.targets_latest_materialization), so a 시도 a rule or its budget
    # stopped would be asked for again at every waiting tick.
    # Every table of a load: whether its run reached it before its time limit (WITHIN_TIME_LIMIT, cut_off).
    timed = keys if load and not sections else []
    time_limit_specs = [AssetCheckSpec(WITHIN_TIME_LIMIT, asset=each, partitions_def=parts, description=(
        "The run reached this table before its time limit; a table it did not reach is asked for again "
        "(the HUB family's members, W121g).")) for each in timed]

    def reached(finished, why):
        """WITHIN_TIME_LIMIT of every table: failed for the ones a run that names its finished tables did not reach;
        passed otherwise (a waiting load, a failed run: not cut off)."""
        return [AssetCheckResult(check_name=WITHIN_TIME_LIMIT, asset_key=each, passed=finished is None or each in finished,
                                 severity=AssetCheckSeverity.WARN, metadata=why) for each in timed]

    # Every table of a load: whether its run ended on a rule or spent the retry budget (NOT_STOPPED, failed_again).
    stop_specs = [AssetCheckSpec(NOT_STOPPED, asset=each, partitions_def=parts, description=(
        "The run did not end on a rule (a deterministic stop), nor fail past the lanes' retry budget with its code and "
        "inputs unchanged. A table whose run failed otherwise is asked for again at the waiting cron's tick until a run "
        "of it succeeds.")) for each in keys] if load else []
    stop_specs += [AssetCheckSpec(WITHIN_BUDGET, asset=each, partitions_def=parts, description=(
        "The run did not fail past the lanes' retry budget with its code and inputs unchanged. A table that did is asked "
        "for once more when the release changes.")) for each in keys] if load else []

    def unstopped(passed, why, seen=None, spent=False):
        """NOT_STOPPED of every table: failed when a rule ended the run or its failures spent the retry budget (then
        WITHIN_BUDGET failed too); a failed run's carries the versions it saw (FAILED_RUNS)."""
        return [each_result for each in keys for each_result in (
            AssetCheckResult(check_name=NOT_STOPPED, asset_key=each, passed=passed, severity=AssetCheckSeverity.WARN,
                             metadata={**why, **({SEEN: seen[each]} if seen and each in seen else {})}),
            AssetCheckResult(check_name=WITHIN_BUDGET, asset_key=each, passed=not spent,
                             severity=AssetCheckSeverity.WARN, metadata=why))] if load else []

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

    @multi_asset(name=job_id, pool=collect_lane.pool(job_id, lane, platform), can_subset=subsets(lane, keys),
                 retry_policy=step_retry_policy(platform), partitions_def=parts,
                 backfill_policy=BackfillPolicy.single_run() if one_run else None,
                 specs=[AssetSpec(each, group_name=group, skippable=True, deps=deps_of(each),
                                  description=collect_lane.description(job_id, lane, job_list),
                                  kinds={"iceberg"} if each.path[0] == "iceberg"
                                  else {"serving"} if load else {"bronze"},
                                  automation_condition=None if hand else once_received(start_condition(
                                      lane, each if each in leads else None, each if load and each not in leads else None,
                                      gathered), deps_of(each)),
                                  code_version=collect_lane.asset_code_version(lane, each),
                                  freshness_policy=freshness_policy(lane),
                                  owners=table_owners(each),
                                  metadata={"handover": lane["handover"], "command": lane["command"],
                                            **table_metadata(each)})
                        for each in keys],
                 check_specs=[*(spec for each in leads for spec in (
                                  AssetCheckSpec(READY, asset=each, partitions_def=parts, description=(
                                      "The lane had what it needs: the vendor's token, its source keys, its catalog "
                                      "client, a state to start from.")),
                                  AssetCheckSpec(done, asset=each, description=(
                                      "The run loaded what its inputs owed (changed or unchanged)." if load else
                                      "The run read its source to the end (changed or unchanged) and saved its state.")))),
                              *unfetched_specs, *time_limit_specs, *stop_specs, *summary_specs, *gate_specs(keys),
                              # Whether a serving run left the service behind its Gold (findings.py, W134).
                              *findings.specs(key, lane["command"]),
                              *(spec for each in leads for spec in sido_partitions.specs(each, parts)),
                              *(spec for each in leads if sections for spec in findings.load_specs(each, lane["command"], True))])
    def collector(context, config: sido_partitions.RunScope):
        import boto3

        code_change.refuse_past_cost(context)
        secrets = boto3.client("secretsmanager", region_name=platform["region"])
        parameters = boto3.client("ssm", region_name=platform["region"])
        vendor = boto3.client("lambda", region_name=platform["region"])
        run_id = context.run.run_id
        root = context.run.root_run_id or run_id
        candidates = collect_lane.candidate_setting(job_id, root, granted)
        asked, probe_sido = sido_partitions.run_partitions(context), platform["collect"]["probe"]["sido"]
        planned = collect_lane.PLAN_TAG in context.run.tags
        selected = [each for each in keys if each in context.selected_asset_keys]
        def versions_in(part):
            return settled_versions(context.instance, lane, selected, part)
        stood = {part: dict(zip(selected, versions_in(part), strict=True)) for part in asked or [None]}
        approved = code_change.approval(platform, job_id, context.run.tags,
                                        [each for some in stood.values() for each in some.values()])
        # A document's section whose code waits for an approval steps aside for the others, which go on without it; a run
        # of such ones alone is held, and one of the approved plan whole.
        aside = {} if planned or not sections else {each: version for each in selected if (version := code_change.held(
            lane, bool(approved), [some[each] for some in stood.values()])) is not None}
        aside = aside if len(aside) < len(selected) else {}
        chosen = [each for each in selected if each not in aside]
        leading = [each for each in leads if each in chosen] or [key]
        launch = pipes_launcher(context, platform, leading[0], done)
        moved = {part: [some[each] for each in chosen] for part, some in stood.items()}
        holds = {part: version for part, some in moved.items()
                 if (version := code_change.held(lane, bool(approved), some)) is not None}
        hold = next(iter(holds.values()), None)
        # A 시도 with a table never built has nothing to compare: it neither probes nor builds on the probe's word. Nor does
        # a document's section, which reports no diff a probe is judged by.
        known = [part for part in holds if not sections
                 and all(before is not None for now, before in moved[part] if now is not None)]
        # The held 시도 build under the code their tables were built under once the probe's 시도 changed nothing.
        probed = code_environment(context.instance, key, versions_in(probe_sido), [probe_sido]) if asked and known else {}
        # The probe's 시도 is built first and alone: what else is held waits for what it says, and what is not goes on. A run
        # of the approved plan probes nothing and holds whole: a lane below an approved one, itself not approved yet, writes
        # nothing.
        probe = probe_sido if probe_sido in known and not probed and not planned else None
        partitions = [probe] if probe else [] if holds and planned and not probed else [
            part for part in asked if part not in holds or (probed and part in known)]
        # The one 시도 the run builds; None for none, or for several, which none of them speaks for.
        partition = partitions[0] if len(partitions) == 1 else None
        versions = [each for part in partitions or [None] for each in moved.get(part, [])]
        def left_alone(of, version):
            """What the run says of the assets `of` it did not ask its command for, held at code version `version`. Not
            judged (alerts.NOT_JUDGED): a hold raises no alarm on each input change; the owner's list is the held lanes' runs."""
            text = (f"held: code version {version} not settled; a national run needs the owner's approval "
                    f"({APPROVED_TAG} or checks.code_changed.approved)")
            why = {alerts.NOT_JUDGED: text, HELD: version}
            context.log.warning(f"{job_id}: {', '.join(each.path[-1] for each in of) + ' ' if sections else ''}{text}")
            return why, [each_result for each in of for each_result in (
                AssetCheckResult(check_name=READY, asset_key=each, passed=True, metadata=why),
                AssetCheckResult(check_name=done, asset_key=each, passed=False, severity=AssetCheckSeverity.WARN, metadata=why))]
        # Under Pipes every asset asked for owes an output; one that stepped aside is built in no 시도, so its says nothing.
        alone = [*left_alone(aside, next(iter(aside.values())))[1],
                 *(MaterializeResult(asset_key=each) for each in aside)] if aside else []
        def told(results, stopped=frozenset(), **unjudged):
            built = {each: [part for part in partitions if (each, part) not in stopped] if each in chosen else [] for each in keys}
            return of_each_sido(context, in_selection([*results, *alone], context, **unjudged), built, stopped)
        if hold is not None and not partitions:
            # A load under a code version it has not settled waits for the owner's approved national run
            # (held). It asks nothing, so it opens no Pipes session and materializes nothing: Dagster keeps
            # the asset's code version unsynced, and what it last settled stays the run before.
            why, said = left_alone(leading, hold)
            yield from told(step_results(None, [*said, *not_checked(why), *reached(None, why), *unstopped(True, why)], {}),
                            unjudged=why[alerts.NOT_JUDGED])
            code_change.refuse_in_plan(context, job_id, why[alerts.NOT_JUDGED])
            return
        try:
            # An attended plan run's limit of the files its task takes (task_lane.MAX_TASK_FILES_TAG), what else a
            # person asked of the run (collect_lane.attended_environment), a load's code version while it rebuilds (code_change.environment: the selected assets' code versions against what they last
            # settled, Dagster's provenance), and the log filter of the publisher's DuckDB engine
            # line (collect_lane.engine_log_environment).
            first_build = first_build_environment(approved or context.run.tags.get(collect_lane.PLAN_TAG, ""), config.sido)
            extra = {**task_lane.plan_environment(lane, context.run.tags),
                     **collect_lane.attended_environment(lane, context.run.tags),
                     **refetch.environment(lane, context.run.tags),
                     # Past its hold, a run of the approved plan has the owner's approval too: a load whose own code
                     # stands is in the plan only for what lies above it, and no contract entry names it.
                     **first_build,
                     **code_change.environment(lane, versions),
                     **collect_lane.engine_log_environment(),
                     **(sections_environment(lane, chosen, context.assets_def.code_versions_by_key) if sections
                        else selected_tables_environment(lane, keys, context.selected_asset_keys)),
                     # A lane by edition commits the editions Dagster recorded exported (edition_lane.py).
                     **edition_lane.commit_environment(context.instance, job_id, lane,
                                                       lane_code_version(job_id, lane, granted))}
            extra[collect_lane.CANDIDATE_BRANCHES_ENV] = candidates
            extra.update(sido_partitions.environment(lane, partitions, config.sido, config.request))
            extra.update(probed or code_environment(context.instance, key, versions, partitions))
            if "task" in lane:
                # The lane's whole command runs in its own task (W135: the tile bakes' tools are only in the tiles
                # image), which reports back to this run through Pipes (task_lane.py).
                result = task_lane.run(context, job_id, lane, platform, extra, check_names(key, done))
            else:
                # A lane that reads snapshots restored for this run alone gets their addresses; the restored copies are
                # deleted when the run ends, however it ends (restored_database.py).
                rds = boto3.client("rds", region_name=platform["region"]) if restored_database.spec(lane) else None
                with restored_database.lease(rds, platform, job_id, run_id, lane, context.log.info) as copies:
                    extra.update(restored_database.environment(platform, lane, copies))
                    result = collect_lane.collect(job_id, run_id, secrets, parameters, vendor, context.log.info,
                                                  lambda argv, env: launch(argv, {**env, **extra}))
                    if copies and restored_database.hands_off(platform, lane):
                        # The copies go on to the task the lane hands them to (the member import), before they go.
                        restored_database.hand_off(
                            platform, lane, copies, context.log.info,
                            boto3.client("secretsmanager", region_name=platform["region"]),
                            boto3.client("stepfunctions", region_name=platform["region"]))
            refuse_unsaid(job_id, result, keys, context.retry_number > 0 or context.run.parent_run_id is not None)
            refused = sido_partitions.refused(job_id, result["report"], partitions,
                                              {each: each.path[-1] if sections else None for each in chosen})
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
            yield from told(step_results(waiting.report, [
                *(each_result for each in leading for each_result in (
                    AssetCheckResult(check_name=READY, asset_key=each, passed=False, severity=AssetCheckSeverity.ERROR,
                                     metadata={"waits for": str(waiting)}),
                    AssetCheckResult(check_name=done, asset_key=each, passed=False, severity=AssetCheckSeverity.WARN,
                                     metadata={"not run": str(waiting)}))),
                *not_checked({"not run": str(waiting)}),
                *(MaterializeResult(asset_key=each, metadata={"outcome": collect_lane.WAITING, "waits for": str(waiting)},
                                    data_version=unchanged(each)) for each in chosen if materializes),
                *reached(None, {"not run": str(waiting)}), *unstopped(True, {"not run": str(waiting)})],
                {}, unchanged if materializes else None), unjudged=str(waiting))
            code_change.refuse_unrebuilt(context, job_id, lane, approved, versions, f"it waits for {waiting}")
            code_change.refuse_in_plan(context, job_id, f"it waits for {waiting}")
            # A load waits too: its failed ready check starts it again at the waiting cron's tick (start_condition,
            # contract collect.waiting_load_reason); a collector waits for its beat.
            return
        except collect_lane.RunFailed as error:
            stopped = error.report is not None and error.report.outcome == collect_lane.STOPPED
            # A load's failure that came back past the retry budget with nothing changed stops as a rule's (FAILED_RUNS).
            seen = versions_seen(context.instance, context.assets_def, chosen) if load else {}
            # The 시도 of one run fail together: the first speaks for them.
            count = failed_runs(context.instance, run_id, seen, partitions[0] if partitions else None) if load else 1
            # One that would only be met again spends it at once: a new input, code or release asks for the load, no tick.
            again = collect_lane.met_again(error.report)
            spent = load and not stopped and (again or count > collect_lane.step_retry(platform)["max_retries"])
            retried = collect_lane.retried_in_run(load, error.report)
            # What a collector that a rule ended had landed starts the loads all the same (crates/collect run.rs).
            landed = (error.report.summary or {}).get("last_landed_at") if stopped and not load else None
            if stopped:
                # A rule ended the run (contract collect.step_retry_reason): a retry would only meet it again.
                context.log.info(f"{job_id}: stopped by a rule; this step is not retried")
                collect_lane.tell_blocked(context, error.report)
            elif spent and again:
                context.log.info(f"{job_id}: its command failed (exit {error.report.code}) in a way its code and inputs "
                                 "meet again; the lane is asked for again when they change or a release does")
            elif spent:
                context.log.info(f"{job_id}: run {count} to fail with its code and inputs unchanged, past the retry "
                                 "budget; this step is not retried, and the lane is asked for again when they change")
            elif not retried:
                context.log.info(f"{job_id}: its command failed (exit {error.report.code}); this step is not retried in "
                                 "this run" + (", and the waiting cron's next tick asks for the load again" if load else ""))
            yield from told(step_results(error.report, [
                *(each_result for each in leading for each_result in (
                    AssetCheckResult(check_name=READY, asset_key=each, passed=True),
                    AssetCheckResult(check_name=done, asset_key=each, passed=False, severity=AssetCheckSeverity.ERROR,
                                     metadata={"failed": str(error)}))),
                *not_checked({"not run": str(error)}), *reached(None, {"failed": str(error)}),
                *unstopped(not (stopped or spent), {"failed": str(error), FAILED_RUNS: count}, seen, spent),
                *(MaterializeResult(asset_key=each, data_version=DataVersion(landed),
                                    metadata={"outcome": collect_lane.STOPPED, "failed": str(error)})
                  for each in keys if landed)],
                collect_lane.memory_facts(platform, lane, error.report, context.log.warning, job_id),
                decided=True))
            # Dagster's RetryPolicy passes over a Failure that allows no retry (1.13.27 plan/utils.py).
            if retried and not (stopped or spent):
                raise Failure(str(error), allow_retries=True) from None
            raise collect_lane.deterministic_failure(
                context, str(error), report=None if stopped or spent else error.report) from None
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
            # Read back before the files are received (prod_check logs-query): how many, how large, of which source.
            lacking = {source: [entry["files"], entry["bytes"], entry["oldest_listed"]]
                       for source, entry in summary.get("unfetched", {}).items()}
            context.log.info(f"{job_id} plan: added {len(added)} ({added[:1]} to {added[-1:]}), lacking {lacking}")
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

        found = findings.results(key, result["report"].summary)
        # A document's sections have no contract step to judge what was refused of them: the failed check fails the step once
        # what it made is recorded, and a retry would only meet it again.
        for each in chosen if sections else ():
            found += findings.load_results(each, {"held": [
                one for one in (result["report"].summary or {}).get("held") or [] if one["section"] == each.path[-1]]})
        if any(check.check_name == findings.LOAD_CLEAN and not check.passed for check in found):
            context.log.info(f"{job_id}: some of its sections were refused; this step is not retried")
            collect_lane.no_run_retry(context)
        heads = reported_heads(result["report"])

        # The command reports every table it was asked for (Dagster Pipes wants each), so one it stopped before says it
        # waits: settled under this code, it would never be told to rebuild (alerts.settled).
        finished = finished_keys(keys, chosen, result["report"])
        unfinished = [each for each in chosen if each not in finished]
        waits = {each: {**candidate_facts(context.retry_number > 0 or context.run.parent_run_id is not None, root, candidates,
                                          each, heads, first_build),
                        **({"outcome": collect_lane.WAITING} if each in unfinished else {})} for each in keys}
        said_of = {each: {**metadata, **waits[each], **left_out_of(result["report"].summary, ".".join(each.path[1:]))}
                   for each in keys}

        def version(each):
            if each.path[0] != "iceberg":
                # A collection is at the newest landing Bronze holds of its sources (crates/collect run.rs), whichever run
                # landed it: what a run landed before it failed starts the loads at the next one that ends well.
                last = (result["report"].summary or {}).get("last_landed_at")
                return DataVersion(last) if last else data_version(context.instance, each, wrote, run_id, partition)
            # A table is at the newest snapshot that changed its rows; one the run did not commit keeps its version,
            # whatever else the run wrote, and so does one whose rows wait on a candidate: the contract step gives it
            # its new version once readers read them, and nothing downstream starts before.
            return DataVersion(heads[each]) if each in heads and not waits[each] \
                else data_version(context.instance, each, False, run_id, partition)

        text = f"the command reported {word}"
        if word == HELD:
            # An input's current table is not built yet: shown as a hold and judged nothing; it settles nothing
            # (alerts.settled), so a day of it is the lane's "behind its inputs" incident (alerts.waited).
            text = (result["report"].summary or {}).get(collect_lane.CURRENT_TABLE_UNBUILT) or "current-table-unbuilt"
            context.log.warning(f"{job_id}: held: {text}")
            done_result = AssetCheckResult(check_name=done, asset_key=key, passed=False, severity=AssetCheckSeverity.WARN,
                                           metadata={**metadata, alerts.NOT_JUDGED: text, HELD: text})
        elif word == code_change.NOT_REBUILT:
            # The command left the new code version unread, or an edition of it unexported (code_change.outcome): the
            # lane stays held and on the owner's January list until it rebuilds, and an approved run fails (below).
            waited = (result["report"].summary or {}).get(code_change.WAITS_FOR_EXPORT)
            text = f"not rebuilt: the command reported {result['outcome']} under {extra[code_change.REBUILD_ENV]}" + (
                f", and edition {waited} waits for its export (launch the lane's editions, then its exports)" if waited else "")
            context.log.warning(f"{job_id}: {text}")
            done_result = AssetCheckResult(check_name=done, asset_key=key, passed=False, severity=AssetCheckSeverity.WARN,
                                           metadata={**metadata, alerts.NOT_JUDGED: text})
        else:
            done_result = AssetCheckResult(check_name=done, asset_key=key, passed=word in source_read_checks.READ
                                           or word in ("waiting", "skipped"), metadata=metadata)

        yield from told(past_what_it_left_out(step_results(result["report"], [
            *(each_result for each in leading for each_result in (
                AssetCheckResult(check_name=READY, asset_key=each, passed=True), done_result._replace(asset_key=each))),
            *(MaterializeResult(asset_key=each, metadata=said_of[each], data_version=version(each)) for each in finished),
            *reached(set(finished), {"outcome": word}), *unstopped(True, {"outcome": word}),
            *unfetched, *summary_results(result["report"].summary),
            *found,
            *(each_result for each in leading
              for each_result in sido_partitions.results(each, result["report"].summary, parts))],
            # A table the command reported says what the run was, as one it did not: `settled` reads the word and the 시도.
            facts, version, facts_of=lambda each: said_of.get(each, metadata)), result["report"].summary), refused,
            unjudged=f"the run reported no verdict of it ({word}); a table's first version is judged against nothing")
        left = [part for part in asked if part not in partitions]
        context.log.info(f"{job_id}: {word}" + (f"; held, waiting for an approval or the probe: {', '.join(left)}" if left else ""))
        if unfinished:
            text = f"stopped before {len(unfinished)} of its tables, {'.'.join(unfinished[0].path[1:])} first"
        if unfinished or word in code_change.BUILT_NOTHING:
            report = result["report"] if unfinished else None
            code_change.refuse_unrebuilt(context, job_id, lane, approved, versions, text, report)
            code_change.refuse_in_plan(context, job_id, text, report)

    tags = collect_lane.run_tags(platform, job_id, lane, job_list)
    sensor = None if hand else AutomationConditionSensorDefinition(
        f"{job_id}_automation", target=keys, run_tags=tags, default_status=instigators.lane_status(platform, lane),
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


def bronze_landed(landed):
    """The materialization of each Bronze source the files `landed` are of (bronze_key), at the version of its own."""
    of = {}
    for file, entry in landed.items():
        of.setdefault("/".join(entry["object_key"].split("/")[:2]), {})[file] = entry
    return [AssetMaterialization(asset_key=bronze_key(source), metadata={"files": len(files)},
                                 tags={DATA_VERSION_TAG: files_version(files).value})
            for source, files in sorted(of.items())]


def files_definitions(job_id, lane, platform, job_list):
    """The files asset of lane `job_id` (one dynamic partition per provider file) and the assets of the sources they are of,
    its automation sensor and its job."""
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
                                  automation_condition=LACKING,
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
        wanted = {file: task_lane.release(lane, file) for file in context.partition_keys}
        # Only the endpoints their plan named are listed (W123n), or all when a plan named none.
        listing = task_lane.listing_environment(lane, endpoints_of(context.instance, job_id, wanted))
        launch = pipes_launcher(context, platform, key, COLLECTED, checks=False)

        def land(releases):
            answer = collect_lane.collect(job_id, context.run.run_id, secrets, parameters, vendor, context.log.info,
                                          lambda argv, env: launch(argv, {**env, **listing}), files=releases)
            summary = answer["report"].summary or {}
            return answer["outcome"], summary.get("files", {}), (summary.get("measured") or {}).get("failed", 0)

        missed = {}
        try:
            outcome, reported, unmeasured = land(list(wanted.values()))
            if owed := [release for release, entry in reported.items() if entry.get("status") == "for_the_agent"]:
                # Only the provider's own agent gives these: its task brings them to the work store, and the same command
                # lands them from there. A retry finds what was brought before.
                missed = task_lane.bring(context, lane, platform, owed)
                again, brought, more = land(owed)
                outcome = again if outcome in collect_lane.QUIET else outcome
                reported, unmeasured = {**reported, **brought}, unmeasured + more
        except (collect_lane.NotReady, collect_lane.RunFailed) as error:
            raise collect_lane.step_failure(context, job_id, "files", error, load=False) from None
        landed, failed, gone = {}, {}, []
        for file, release in wanted.items():
            entry = reported.get(release) or {"error": "the command reported nothing of the file"}
            if entry.get("status") == "unlisted":
                gone.append(file)
            elif entry.get("status") == "failed" or not entry.get("checksum_sha256"):
                failed[file] = entry.get("error") or missed.get(release) or "no checksum"
            else:
                landed[file] = entry
        version = files_version(landed)
        for each in bronze_landed(landed):
            context.log_event(each)
        if failed or unmeasured or gone:
            # The files that landed are recorded before the run fails, so only a failed file shows failed (its
            # partition was planned and not materialized) and Dagster's retry runs the range again.
            for file, entry in landed.items():
                context.log_event(AssetMaterialization(asset_key=key, partition=file, metadata=file_metadata(entry),
                                                       tags={DATA_VERSION_TAG: version.value}))
        if failed or unmeasured:
            raise Failure(f"{job_id}: {len(failed)} of {len(wanted)} files failed, {unmeasured} objects unmeasured",
                          metadata={"failed": failed, "unmeasured": unmeasured}, allow_retries=True)
        if gone:
            # What the provider took down before a run came for it is no partition any more, or every plan would ask for
            # it again. Not before the last attempt: a retry finds its partitions by the two ends of their range.
            for file in gone:
                context.instance.delete_dynamic_partition(files_partitions(job_id).name, file)
            context.log.warning(f"{job_id}: dropped, the provider lists them no more: {gone}")
            return
        for file, entry in landed.items():
            context.add_asset_metadata(file_metadata(entry), asset_key=key, partition_key=file)
        # A step that ran a Pipes session yields its output (dagster 1.13.27 requires_typed_event_stream).
        yield MaterializeResult(asset_key=key, data_version=version,
                                metadata={"outcome": outcome, "files": len(landed)})

    tags = collect_lane.files_run_tags(platform, job_id, lane, job_list)
    sensor = AutomationConditionSensorDefinition(
        f"{job_id}_files_automation", target=[key], run_tags=tags, default_status=instigators.lane_status(platform, lane),
        emit_backfills=per_run is not None,
        minimum_interval_seconds=platform["dagster"]["automation"]["minimum_interval_seconds"],
        description=f"Starts the files of {job_id} its plan finds lacking, with its run's tags.")
    job = define_asset_job(f"{job_id}_files_job", selection=[key], partitions_def=files_partitions(job_id),
                           run_tags=tags, description=(
                               f"Materializes a file partition of {job_id} by hand with its run's tags, "
                               "without waiting for the plan that asks for it again."))
    sources = [AssetSpec(bronze_key(source), deps=[key], group_name=collect_lane.kind(job_id, lane, job_list), kinds={"bronze"},
                         description=f"The files of {source} that {job_id} landed.")
               for source in collect_lane.bronze_written(lane)]
    return [files, *sources], sensor, job


def latest_evaluations(instance):
    """contract_judge's `latest`: {(table, check): (passed, {label: value})} of each check's
    newest completed evaluation of a version readers read: one of a candidate that was refused (alerts.REFUSED_CANDIDATE) is
    passed over, so the next load is held to the published version, not to the one that never was."""
    def published(table, check):
        cursor = None
        while True:
            page = instance.event_log_storage.get_asset_check_execution_history(
                AssetCheckKey(table_key(table), check), limit=EVALUATIONS_PAGE, cursor=cursor,
                status=COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES)
            for record in page:
                event = record.event.dagster_event if record.event else None
                evaluation = event.event_specific_data if event is not None else None
                if evaluation is not None and alerts.REFUSED_CANDIDATE not in (evaluation.metadata or {}):
                    return evaluation.passed, {name: value.value for name, value in (evaluation.metadata or {}).items()}
            if len(page) < EVALUATIONS_PAGE:
                return None
            cursor = page[-1].id

    def latest(wanted):
        return {each: found for each in wanted if (found := published(*each)) is not None}
    return latest


# Evaluations of a check read at a time: a run of refusals is short.
EVALUATIONS_PAGE = 5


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


def refuse_unsaid(job_id, result, keys, wrote_before):
    """Fails a load that says it changed its tables and names none it committed: its contract step would judge and
    publish nothing, and the run would end well. One that had nothing to write says so (`unchanged`). After a failed
    attempt (`wrote_before`) the commit may be that one's, which said nothing (candidate_facts gives every table to the
    contract step then). A rule's stop: the same command says the same again."""
    if result["outcome"] == collect_lane.MATERIALIZES and any(each.path[0] == "iceberg" for each in keys) \
            and not wrote_before and not reported_heads(result["report"]):
        raise collect_lane.RunFailed(f"{job_id} says it changed its tables and names none it committed: none would be "
                                     "judged or published", result["report"]._replace(outcome=collect_lane.STOPPED))


def changed_in(event, root):
    """Whether materialization `event` left rows on a candidate of the run group `root` (alerts.CANDIDATE), which the
    contract step judges: of this run, or of the run it is Dagster's retry of."""
    materialization = event.asset_materialization if event else None
    entry = (materialization.metadata or {}).get(alerts.CANDIDATE) if materialization else None
    return entry is not None and entry.value == root


def load_summary(event):
    """The summary the load of materialization `event` reported (foundation_publisher_core::pipes::outcome), or None."""
    entry = (event.asset_materialization.metadata or {}).get("summary") if event.asset_materialization else None
    return entry.value if entry is not None else None


def finished(instance, tables, root):
    """{table: the code version} of each of `tables` whose every row was last judged under one: by its newest load, which
    may stand on a candidate of the run group `root`, or by the newest of each 시도 of one cut into them (alerts.settled
    passes over a load that left its rows unread under its version). None of a table a part of which was not."""
    def version(key, sido):
        ours = [record for record in sido_partitions.materializations(instance, key, sido, 1).records
                if changed_in(record.event_log_entry, root) and alerts.settles(record, sido, candidate=True)]
        record = ours[0] if ours else alerts.settled(instance, key, sido)
        if record is None:
            return None
        under = (record.asset_materialization.metadata or {}).get(EFFECTIVE)
        provenance = extract_data_provenance_from_entry(record.event_log_entry)
        return under.value if under is not None else provenance.code_version if provenance is not None else None

    found = {}
    for table in tables:
        key = table_key(table)
        versions = {version(key, sido) for sido in sorted(instance.get_materialized_partitions(key)) or [None]}
        if len(versions) == 1 and None not in versions:
            found[table] = versions.pop()
    return found


def approved_first_build(events):
    """The first_build_environment the loads of materializations `events` ran under (candidate_facts)."""
    held = [event.asset_materialization.metadata or {} for event in events]
    reason = next((metadata[FIRST_BUILD_ENV].value for metadata in held if FIRST_BUILD_ENV in metadata), "")
    return first_build_environment(reason)


def published_materialization(event, head):
    """What is recorded of a table once readers read the rows of the load of materialization `event`: that load again, now
    at the version they read (its commit's, else `head`, the table's). The code version and the input versions it was built
    from are that load's, so what it settled is what Dagster shows."""
    load, commit = event.asset_materialization, commit_of(event) or str(head)
    metadata = {**{name: value for name, value in load.metadata.items() if name != alerts.CANDIDATE},
                SNAPSHOT_ID: MetadataValue.text(commit)}
    return AssetMaterialization(asset_key=load.asset_key, partition=load.partition, metadata=metadata,
                                tags={**(load.tags or {}), DATA_VERSION_TAG: commit})


def commit_of(event):
    """The commit materialization `event` names as its rows' (SNAPSHOT_ID), None without one."""
    named = event.asset_materialization.metadata.get(SNAPSHOT_ID)
    return None if named is None else str(named.value)


def read_now(instance, table, commits, root):
    """The loads of `table` that Dagster does not show and whose rows its readers read: of the table, or of each 시도 of one
    cut into them, the load of the newest of `commits` (those whose rows readers read, newest first:
    table_release::Settled). It waits to be told (alerts.CANDIDATE), or readers were taken back to it or let go on to it.
    A load whose attempt before the last one committed names no commit: it is told of the run group `root`, whose
    candidates were published."""
    key, places = table_key(table), {str(commit): place for place, commit in enumerate(commits)}
    newest = instance.get_latest_materialization_event(key)
    if newest is None:
        return []

    def place(event):
        commit = commit_of(event)
        return places.get(commit) if commit else 0 if changed_in(event, root) else None

    found = []
    cut = newest.asset_materialization.partition is not None
    for sido in sorted(instance.get_materialized_partitions(key)) if cut else [None]:
        page = sido_partitions.materializations(instance, key, sido, LOADS_READ)
        loads = [record.event_log_entry for record in page.records]
        read = min((event for event in loads if place(event) is not None), key=place, default=None)
        if read is not None and (alerts.CANDIDATE in read.asset_materialization.metadata
                                 or version_of(loads[0]) != commit_of(read)):
            found.append(read)
    return found


# How far back a table's loads are read for the one its readers read: past those that wrote nothing while a set of tables
# waited or readers were held.
LOADS_READ = 50


def tell_readers(context, job_id, records, root=None):
    """Records on the op of `context`, of each set of lane `job_id`'s tables whose mark was settled (`records`,
    collect_lane.settle_candidates), every load readers read now (read_now), at which the lanes that read the table start.
    Nothing of a set that stays `behind`: the run that moves its mark tells it, or the one that finds it moved by a run
    that did not live to."""
    for record in records:
        released = record.get("released", {})
        heads = {table: commits[0] for table, commits in released.get("commits", {}).items() if commits}
        said = {**record, "released": {**released, "commits": heads}} if released else record
        context.log.info(f"{job_id}: {json.dumps(said, ensure_ascii=False)}")
        for table, head in heads.items():
            for load in read_now(context.instance, table, released["commits"][table], root):
                context.log_event(published_materialization(load, head))


def row_accounts(instance, tables, root):
    """{table: what this run's commits of it said became of the rows they read}: the `row_account` the shared commit
    records on the table's materialization (foundation_publisher_core lakehouse_data_commit::row_account), {} for a
    table the run did not commit (none of its rows may have changed)."""
    found = {}
    for table in tables:
        event = instance.get_latest_materialization_event(table_key(table))
        entry = event.asset_materialization.metadata.get(ROW_ACCOUNT) \
            if event is not None and changed_in(event, root) else None
        found[table] = entry.value if entry is not None else {}
    return found


# What tells one evaluation of a check from the next: the rows counted, and the rules they were counted under.
COUNTED = ("snapshot_id", "rules", "current_rule")


def judged(context, job_id, *args, **asked):
    """collect_lane.contract_checks of lane `job_id`, its failures told as its contract step's."""
    try:
        return collect_lane.contract_checks(job_id, *args, **asked)
    except contract_judge.NotCounted as error:
        # The query itself is wrong: asked again it answers the same.
        raise collect_lane.deterministic_failure(context, f"{job_id} contract: {error}") from None
    except collect_lane.RunFailed as error:
        raise collect_lane.step_failure(context, job_id, "contract", error, load=False) from None


def standing_verdicts(context, job_id, tables, parameters):
    """The contract checks of `tables` as readers read them, for a run of lane `job_id` that changed none: rows published
    by a run that never reached this step were judged by no one until the table changed again (2026-12-27). Only a verdict
    of a snapshot or a rule the newest evaluation did not count is given: Dagster records the others as skipped (a check op
    that is no typed event stream may omit a check; 1.13.27 compute.py logs it, AssetCheckExecutionResolvedStatus.SKIPPED),
    so a WARN is always a finding, never "not run", and a standing failure fails one run, not each."""
    latest = latest_evaluations(context.instance)
    try:
        found = judged(context, job_id, tables, parameters, latest, settings={
            **collect_lane.engine_log_environment(), collect_lane.REBUILD_BRANCHES_ENV: collect_lane.NO_TABLES})
    except collect_lane.NotReady as waiting:
        # The load said it already: this lane's catalog client is not there yet.
        context.log.info(f"{job_id}: its tables are not judged: {waiting}")
        return []
    before = latest([(table, check) for table, check, *_ in found])

    def counted(metadata):
        return [metadata.get(label) for label in COUNTED]

    new = [each for each in found if alerts.NOT_JUDGED not in each[-1]
           and counted(each[-1]) != counted(before.get(each[:2], (None, {}))[1])]
    context.log.info(f"{job_id}: no table changed in this run; {len(new)} of its {len(found)} contract checks counted "
                     "what no run had judged")
    if any(not passed and severity == "ERROR" for *_, passed, severity, _ in new):
        # The same rows meet the same rule in a new run.
        collect_lane.no_run_retry(context)
    return [AssetCheckResult(asset_key=table_key(table), check_name=check, passed=passed,
                             severity=AssetCheckSeverity(severity), metadata=metadata)
            for table, check, passed, severity, metadata in new]


def contract_definitions(job_id, lane, platform, declaration):
    """The blocking contract checks of the Lakekeeper tables load lane `job_id` writes, or None for a lane that writes
    none. The region rule is declared only once the 법정동 code tables it reads are on the catalog."""
    if not collect_lane.started_by_inputs(lane):
        return None
    rules = contract_rules.contract_rules(collect_lane.CONTRACTS)
    tables = collect_lane.judged_tables(job_id, lane, declaration)
    region = collect_lane.region_rule_here(declaration)
    pairs = [(table, check) for table in tables for check in rules.get(table, [])
             if region or check != contract_rules.REGION_CODES_PAIRED]
    if not pairs:
        return None
    load_key = lane_keys(job_id, lane, declaration)[0]

    # can_subset: a subset run judges its selected checks. Each one the op gives no verdict of is not judged
    # (in_selection), so a run that changed no table still gives Dagster every check it was asked for.
    # The step's retry is every lane's: the publisher's query fails only when a service it calls did not answer.
    @multi_asset_check(name=f"{job_id}_contract", can_subset=True, retry_policy=step_retry_policy(platform), specs=[
        AssetCheckSpec(check, asset=table_key(table), blocking=True,
                       description=f"{check} of the data contract of {table} (contract_rules.py), in each run of its lane.")
        for table, check in pairs] + findings.load_specs(load_key, lane["command"], collect_lane.cut_into_sido(job_id, lane))
        + findings.value_specs(load_key, lane["command"]) + court_sale_days.specs(tables, table_key))
    def contract(context):
        import boto3

        # What a run wrote stands on a candidate of each table (changed_in), which no reader reads until this step
        # publishes it; one that wrote nothing has what readers read to judge (standing_verdicts). Dagster's retry of a
        # run whose worker died here runs this step alone, on the candidates of the run before: the group's (root).
        root = context.run.root_run_id or context.run.run_id
        # What the load step said of the objects it owed is this step's to judge (findings.load_specs).
        load = context.instance.get_latest_materialization_event(load_key)
        said = findings.load_results(load_key, load_summary(load), data_status.pause(platform)) \
            if load is not None and (load.run_id == context.run.run_id or changed_in(load, root)) else []
        for check in said:
            if not check.passed and check.severity == AssetCheckSeverity.ERROR:
                # The same file is refused again minutes later; the tables that loaded are published below.
                context.log.warning(f"{job_id}: not every object loaded clean ({check.metadata[findings.NAMES].value}): "
                                    f"{findings.KEPT}; this run ends failed and is not retried")
                collect_lane.no_run_retry(context)
        loads = {table: event for table in tables
                 if changed_in(event := context.instance.get_latest_materialization_event(table_key(table)), root)}
        parameters = boto3.client("ssm", region_name=platform["region"])
        candidates = collect_lane.candidate_setting(job_id, root, declaration)
        settings = {**approved_first_build(loads.values()), **collect_lane.engine_log_environment()}

        def settled(passed, refused=False):
            under = {} if refused else finished(context.instance, tables, root)
            try:
                records = collect_lane.settle_candidates(job_id, candidates, passed, parameters, settings, under)
            except collect_lane.RunFailed as error:
                # Asked again it goes on from where it was cut off (retried in the run), unless it refused.
                raise collect_lane.step_failure(context, job_id, "publish", error, load=False) from None
            tell_readers(context.op_execution_context, job_id, records, root if passed else None)

        if not loads:
            # What a run before this one published and did not live to show readers, they are shown first. A lane whose
            # catalog client is not there yet has nothing to show (standing_verdicts says so).
            with contextlib.suppress(collect_lane.NotReady):
                settled(passed=False)
            yield from in_selection([*standing_verdicts(context, job_id, tables, parameters), *said], context)
            return
        accounts = row_accounts(context.instance, tables, root)
        found = {(table, check): rest for table, check, *rest in judged(
            context, job_id, tables, parameters, latest_evaluations(context.instance), accounts=accounts.__getitem__,
            candidates=candidates, accepted=collect_lane.accepted_rows(context.run.tags), settings=settings)}
        verdicts = [(table, check, *found.get((table, check), (
            False, "ERROR", {"reason": "the catalog has no such table, though the load just materialized it"})))
            for table, check in pairs]
        verdicts += [(*key, *rest) for key, rest in found.items() if key[1] == court_sale_days.CHECK]
        if lane["command"] in findings.VALUE_COMMANDS:
            verdicts.append(findings.values_read(tables[0], accounts, latest_evaluations(context.instance)))
        failed = [(table, check, metadata) for table, check, passed, severity, metadata in verdicts
                  if not passed and severity == "ERROR"]
        if failed:
            # A blocking check that refused fails the run; the same tables meet the same rule in a new run.
            collect_lane.no_run_retry(context)
        # A table this run did not write is what readers read already: its standing failure fails the run and holds back
        # none of the tables it did write.
        refusals = [contract_judge.refusal(job_id, *each) for each in failed if each[0] in loads]
        if refusals:
            context.log.error(f"{job_id}: nothing of this run is published, readers read the version before (a declared "
                              f"rebuild stays on its branch): {'; '.join(refusals)}")
        # Every table's rows become what readers read together, or none's do.
        try:
            settled(passed=not refusals, refused=bool(refusals))
        except Failure as error:
            if not refusals:
                raise
            # The refusal is what the run says. The branches it leaves are read by no one, and the table's next load
            # removes them.
            context.log.warning(f"{job_id}: the refused candidates still stand: {error}")
        told = {alerts.REFUSED_CANDIDATE: MetadataValue.json(refusals)} if refusals else {}
        yield from in_selection([*(AssetCheckResult(
            asset_key=table_key(table), check_name=check, passed=passed, severity=AssetCheckSeverity(severity),
            metadata={**metadata, **told}) for table, check, passed, severity, metadata in verdicts), *said], context,
            unjudged="the contract step gave no verdict of it")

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
    assets, sensors, jobs, checks, loads, steps, parted = [], [], [], [], {}, {}, {}
    for job_id, lane in sorted(lanes.items()):
        if job_id in tile_lane.tile_lanes(lanes):
            # A tile lane is its three assets (tile_lane.py), not one lane asset.
            tile_assets, tile_sensor, tile_jobs, inputs_sensor = tile_lane.definitions(
                job_id, lane, platform, job_list, CODE_CHANGED,
                [table_key(table) for table in declaration["lanes"][job_id]["select"]], tile_hold(job_id, lane, platform))
            assets.extend(tile_assets)
            sensors.extend([tile_sensor, inputs_sensor])
            jobs.extend(tile_jobs)
            merge, observe, bake = tile_jobs
            steps[job_id] = (observe, bake, merge)
            parted[job_id] = operator.methodcaller("get_dynamic_partitions", tile_lane.prefixes(job_id).name)
            continue
        if edition_lane.by_edition(lane):
            # A lane by edition exports each edition in a partition of its own; its tables commit them.
            tables = lane_keys(job_id, lane, declaration)
            inputs, _ = lane_inputs(job_id, lane, platform, job_list, declaration)
            edition_assets, edition_sensor, edition_jobs = edition_lane.definitions(
                job_id, lane, platform, job_list, inputs,
                lane_code_version(job_id, lane, declaration),
                edition_rebuild(job_id, lane, platform, tables), once_received(start_condition(lane), inputs),
                lambda context, key: pipes_launcher(context, platform, key, COLLECTED, checks=False),
                step_retry_policy(platform))
            assets.extend(edition_assets)
            sensors.append(edition_sensor)
            jobs.extend(edition_jobs)
        asset, lane_sensor, job = lane_definitions(job_id, lane, platform, job_list, declaration)
        assets.append(asset)
        sensors.extend(filter(None, [lane_sensor]))
        jobs.append(job)
        if edition_lane.by_edition(lane):
            steps[job_id] = (*edition_jobs, job)
            parted[job_id] = functools.partial(edition_lane.unexported, job_id=job_id,
                                               version=lane_code_version(job_id, lane, declaration))
        if collect_lane.started_by_inputs(lane):
            loads[job_id] = job
        if "files" in lane:
            files, files_sensor, files_job = files_definitions(job_id, lane, platform, job_list)
            assets.extend(files)
            sensors.append(files_sensor)
            jobs.append(files_job)
        checks.extend(filter(None, [contract_definitions(job_id, lane, platform, declaration)]))
    if loads:
        assets.append(AssetSpec(RELEASE, group_name="release", code_version=os.environ.get(CURRENT_IMAGE_ENV), description=(
            "The release the code server runs: its code version is the image, which a load stopped on a spent retry "
            "budget waits for (released).")))
        sensors.extend(approved_rebuilds.sensors(loads, assets, platform, job_list, declaration, steps, parted))
    if any(restored_database.spec(lane) for lane in lanes.values()):
        sensors.append(restored_database.sweep_sensor(platform))
    # The console's run-now requests start the lane jobs here (operator_requests.py).
    sensors.extend(operator_requests.sensors(jobs, platform, collect_lane.in_one_run(platform, lanes, job_list)))
    collectors = Definitions(assets=[*assets, *read_assets(set(lanes), job_list)], asset_checks=checks, sensors=sensors,
                             jobs=[*jobs, contract_check.contract_check_job(platform, latest_evaluations), *table_move.jobs(platform),
                                   table_release.release_job(platform, tell_readers),
                                   *rehearsal_lane.jobs(lanes, platform, job_list, pipes_launcher)])
    # Each Lakekeeper table a lane here writes (its write grants: one writer each) is maintained the day
    # it changed, after the asset that materializes it.
    tables = sorted({table for job_id in lanes for table in declaration["lanes"].get(job_id, {}).get("write", [])})
    delivery = source_delivery.definitions([asset_key(job_id) for job_id, lane in sorted(lanes.items())
                                            if not collect_lane.started_by_inputs(lane)], inputs_changed(), platform)
    # The audit chain's import and witness, defined once the contract's audit.enabled is on.
    return Definitions.merge(collectors, alerts.definitions(), maintenance.definitions(tables), delivery,
                             audit.definitions(platform), observed.definitions(observed.observed_by(lanes), platform),
                             matching.definitions(platform), privacy.definitions(platform),
                             member_standing.definitions(platform), event_log_cleanup.definitions(platform),
                             serving_clearing.definitions(platform))
