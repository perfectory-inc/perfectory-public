"""The platform's alarms, to the one SNS topic that AWS Chatbot posts to the team's Slack channel.

One alarm per lane per incident, and one line when it is over (W134, coordinator 2026-12-10: 151 messages in 36 hours,
each "job `__ASSET_JOB`", named nothing). An incident is a lane that nothing will start again by itself, or a lane
that is not fresh:

- a failed run that nothing starts again: no retry of Dagster's follows it (`dagster/will_retry`), and, for a load,
  its condition asks for none of its tables again (definitions.failed_again: a table the run planned, did not
  materialize and no rule stopped, `not_stopped`; a failure past the lanes' one retry budget with its code and inputs
  unchanged stops as a rule's, definitions.FAILED_RUNS). A collector waits for its beat and a run of no lane for a
  person, so their failure is one. A load whose runs keep failing though asked again is one once its streak has used
  that budget (contract `collect.step_retry` `max_retries` runs after the first), which also covers a failure the step
  did not judge (its NOT_STOPPED unreported). A run of the approved plan is asked for once (approved_rebuilds.py), so
  its failure is one as soon as Dagster will not retry it;
- an asset whose freshness state turned FAIL (every collector's `FreshnessPolicy`, by its source contract's days or its
  beat, lanes.freshness_policy, and what keeps the platform itself, by its beat, instigators.each_beat;
  `get_freshness_state_records`), unless the pause is why, as the console says
  (data_status.of_the_pause); what is late still when the pause ends is one then. A lane the contract stops by its own
  `paused`, which says why, has no open incident: whoever wrote it knows (let_go);
- a load behind its inputs for a day (Dagster's stale status, the UI's "Unsynced": an input's data version moved past
  the one its last materialization read, and no materialization of it followed for BEHIND_FOR; read every BEHIND_EVERY).
  A load runs when its inputs change, so its age says nothing; that it has not caught up does (coordinator 2026-12-10:
  a lane that stops running alerts within a day). A load never made though an input was is behind since then
  (never_made, coordinator 2026-12-16);
- a sensor or schedule of this location whose stored state differs from its code's: stopped by hand while its code runs
  it, or the other way round. The contract's `paused` is the only stop switch (a paused lane has no sensor here), so a
  hand-stop is drift (coordinator 2026-12-10: it shows up within a day instead of six). It ends when the two agree
  again, not when a run succeeds. The incident sensor cannot report itself; its stored state is in Dagster's UI;
- a lane's shared findings check that failed (findings.py: a skip that holds, a rising share of rejected rows, a
  quarantine or a refusal); it ends when the same check passes again, not when a run succeeds (the run that failed it
  succeeded too);
- this sensor's own judgement for the console (tell_data_status) not written for UNWRITTEN_FOR: it failed every minute
  and only the log said so (2026-12-25). A tick that fails whole is CloudWatch's (contract alarms sensor_ticks_failing).

The incident is named by its lane (the run's `perfectory-platform/lane`; for an asset, the lane of the run that last
materialized it), else the run's assets, else its job. An open incident keeps quiet what follows from it and nothing
else: a lane that is late, behind or already failing still says a failure of another cause (`cause`), a findings check
that newly fails, and every failure of a run a person launched, whom nothing else tells (2026-12-26: a hand-started run
failed under an incident already open and was found 50 minutes later). A person's success is not sent: some twenty a day
would bury the alarms. A run of the lane that succeeds (or the stale asset fresh again) sends one "recovered" line. A run
of no lane is named by its assets, and the next one of them may hold others: its incident ends once each of its assets
was made since or is no longer defined (judge_made). The
open incidents, the causes told, the last run status change, the freshness states and the findings checks' evaluations
already looked at are the sensor's cursor (Dagster's own state; no ledger of ours); a tick that sends nothing names the
open ones in its skip line.

Beside it, the check alarm: an asset check that failed and that no run failure reports, its asset and check (the one
shared route of every lane's checks, coordinator 2026-12-09, W135). A blocking check's failure fails its run, which the
incident sensor judges; the run-state checks (`RUN_STATE_CHECKS`) say the run waited or failed, the same; an
evaluation that says it judged nothing (`NOT_JUDGED` in its metadata) is no finding. A check that keeps failing is one
incident too, unless it names (`NAMES`) something it had not: sent when it turns failed, quiet while it stays so, one "passed again" line when it passes (2026-12-20: a
check failing on every run was sent on every run, and the budget's notices drowned in the channel). The cursor holds,
per check, the storage id of the last evaluation already looked at, and the checks that are failing with what they named.

The topic's rule (coordinator 2026-11-26, infra/aws-base/chatbot.tf): Chatbot may store and process a
notification in a Region outside ap-northeast-2, so a message carries names and ids only, never an error
text, a log line or a row; a load its contract refused says which rule of which table and the counts (`refused`),
which are our own words. A run's failure message can quote the source's answer or a run's last log lines
(dagster-aws quotes them), so it is not sent: the run id leads to it in Dagster.
The message is Chatbot's custom notification (docs: "Custom notifications", schema version 1.0).
"""

import datetime
import hashlib
import json
import os
import re

from dagster import (AssetCheckKey, AssetKey, DagsterEventType, DagsterRunStatus, DefaultSensorStatus, Definitions,
                     DynamicPartitionsDefinition, RunsFilter, RunStatusChangeRecordsFilter, SensorEvaluationContext, SkipReason,
                     StaticPartitionsDefinition, sensor)

from foundation_dagster import by_pnu_rollback
from foundation_dagster import code_change
from foundation_dagster import collect_lane
from foundation_dagster import data_status
from foundation_dagster import findings
from foundation_dagster import instigators
from foundation_dagster import operator_requests
from foundation_dagster import source_delivery
from foundation_dagster import sido_partitions
from foundation_dagster.dagster_internals import (
    COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES, AssetKeyPartitionKey, CachingStaleStatusResolver, InstigatorStatus,
    LoadingContext, StaleCauseCategory, StaleStatus, extract_data_provenance_from_entry, get_current_timestamp)

TOPIC_ENVIRONMENT = "DAGSTER_ALARM_TOPIC_ARN"
LOCATION = "foundation-aws"
# Dagster's run retries (dagster.yaml run_retries) tag a failed run "true" when a retry of it will start, "false" when
# none will (dagster 1.13.27 _core/instance/methods/event_methods.py, as it stores the run's failure).
WILL_RETRY_TAG = "dagster/will_retry"
# The checks every collect lane's step reports about the run itself (definitions.READY, COLLECTED, LOADED,
# NOT_STOPPED): a failure is a wait or a failed run, which the incident sensor judges.
RUN_STATE_CHECKS = ("ready", "collected", "loaded", "not_stopped", "within_retry_budget")
# A load's table whose run a rule ended (definitions.NOT_STOPPED failed): its condition does not ask for it again.
NOT_STOPPED = "not_stopped"
# The metadata key of an evaluation that judged nothing (a run that did not get to the check).
NOT_JUDGED = "not run"
# The metadata key of what a check of many things found bad, by name (", " between them): one that joins while the
# check already fails is sent too.
NAMES = findings.NAMES
# The metadata key of a load's materialization whose rows stand on a candidate branch, with the run group that wrote it
# (lanes.candidate_facts): no reader reads them, so it settles nothing. Its contract step records the load again without
# it once they are published.
CANDIDATE = "perfectory-platform/candidate"
# The metadata key of every evaluation of a run whose contract step refused its candidates: the rows it judged never were a
# table's. Its value is why, a line a rule (contract_judge.refusal: names and counts, no row).
REFUSED_CANDIDATE = "perfectory-platform/refused-candidate"
REFUSALS_TOLD = 5
# How many run status changes a tick reads at most, of each kind.
CHANGES_PER_TICK = 500
# How long a tick of the incident sensor spends judging before it saves where it got to. The daemon gives a sensor's tick
# 60 s (dagster _grpc/utils.py default_sensor_grpc_timeout, DAGSTER_SENSOR_GRPC_TIMEOUT_SECONDS unset) and past them
# fails the tick while the code server runs the body on, so what that body published goes out again from the unsaved
# cursor at the next tick (2026-12-11 07:49Z, W136: the dead window's backlog sent while every tick still failed). The
# status changes past the budget, and the findings, behind and drift judges, wait for the next tick.
TICK_BUDGET = datetime.timedelta(seconds=30)
# An open incident a lane's shared findings check opened (findings.py): its own pass ends it, not a run's success, which
# the run that failed it is too.
CHECK_INCIDENT = "check:"
# An open incident of a load behind its inputs, and of a sensor or schedule whose stored state is not its code's.
BEHIND_INCIDENT = "behind:"
ROLLBACK_HOLDS = "a rollback holds it until its release (its last run says why)"
DRIFT_INCIDENT = "drift:"
# How long the console's data status may go unwritten before it is an incident, and what the incident is called.
UNWRITTEN_FOR = datetime.timedelta(minutes=15)
DATA_STATUS = "data_status"
# How long a load may stay behind its inputs with no materialization of it (coordinator 2026-12-10: within a day).
BEHIND_FOR = datetime.timedelta(days=1)
# How often the loads' stale status is read: each read asks the event log of every load and its inputs.
BEHIND_EVERY = datetime.timedelta(hours=1)
# The first minutes of each BEHIND_EVERY in which a tick judges the loads behind (judge_behind), read off the clock as
# well as the cursor: a tick that fails saves no cursor, so by the cursor alone every next minute judged again (from
# 2026-12-10 19:50Z the incident sensor's tick ran past its 60 s every minute for 11 hours, W136). Some ticks of the
# minute-apart sensor fall in it; if all of them fail, the hour's judgement is lost, not repeated.
BEHIND_WINDOW = datetime.timedelta(minutes=3)
# What a stored state says a hand set (dagster 1.13 instigation.py: DECLARED_IN_CODE, or no row, is the code's own).
HAND_SET = (InstigatorStatus.RUNNING, InstigatorStatus.STOPPED)
# The incidents a run's success does not end: each ends by its own state turning good again.
OWN_END = (CHECK_INCIDENT, BEHIND_INCIDENT, DRIFT_INCIDENT)


def notification(title, description, keywords):
    """Chatbot's custom notification: version 1.0, source custom, markdown title and description."""
    return {"version": "1.0", "source": "custom",
            "content": {"textType": "client-markdown", "title": title, "description": description, "keywords": keywords}}


def sns():
    """The SNS client of the task's own role (the code server's, which may publish to the topic only)."""
    import boto3

    return boto3.client("sns")


def publish(message):
    """One notification to the alarm topic. No topic configured (a location run outside AWS): nothing is sent."""
    topic = os.environ.get(TOPIC_ENVIRONMENT)
    if not topic:
        return False
    sns().publish(TopicArn=topic, Message=json.dumps(message, ensure_ascii=False))
    return True


def says(state, name):
    """A title in the words of the console's data status (data_status.py): the state and what the lane is of."""
    return f"{data_status.WORDS[state]}: {data_status.title(name)}"


def lane_failed(name, run_id, why, blocked=False):
    title = f"막힘: {data_status.title(name)}" if blocked else says(data_status.FAILED, name)
    return notification(f":rotating_light: {title}",
                        f"lane `{name}` · {why} · run `{run_id}` · location `{LOCATION}`",
                        ["dagster", "lane-failure", name])


def lane_stale(name, asset):
    return notification(f":hourglass: {says(data_status.LATE, name)}",
                        f"lane `{name}` · asset `{asset}` is FAIL · location `{LOCATION}`",
                        ["dagster", "freshness", name])


def lane_behind(name, asset, why=""):
    return notification(f":hourglass: {says(data_status.LATE, name)}",
                        f"lane `{name}` · asset `{asset}` has not caught up for a day{why and ' · ' + why} · location `{LOCATION}`",
                        ["dagster", "behind", name])


def instigator_drift(name, stored, declared):
    return notification(":no_entry: Sensor state drifted",
                        f"`{name}` is {stored} in storage and {declared} in its code; the contract's `paused` is the "
                        f"only stop switch · location `{LOCATION}`",
                        ["dagster", "drift", name])


def lane_recovered(name, by):
    return notification(f":white_check_mark: {says(data_status.OK, name)}",
                        f"lane `{name}` · {by} · location `{LOCATION}`",
                        ["dagster", "recovered", name])


def data_status_unwritten(why):
    return notification(f":rotating_light: {data_status.WORDS[data_status.FAILED]}: {data_status.OWN_NAME}",
                        f"`{DATA_STATUS}` · {why} · location `{LOCATION}`",
                        ["dagster", "data-status", DATA_STATUS])


def data_status_written():
    return notification(f":white_check_mark: {data_status.WORDS[data_status.OK]}: {data_status.OWN_NAME}",
                        f"`{DATA_STATUS}` · written again · location `{LOCATION}`",
                        ["dagster", "recovered", DATA_STATUS])


def named(names):
    """The part of a message that names what a check found bad (NAMES)."""
    return f" · {', '.join(f'`{name}`' for name in names)}" if names else ""


def new_names(metadata, told):
    """What an evaluation names (NAMES), and of it what `told` does not hold."""
    names = metadata[NAMES].value.split(", ") if NAMES in metadata else []
    return names, [each for each in names if each not in told]


def lane_check_failed(name, check, run_id, names=()):
    return notification(f":warning: {says(data_status.FAILED, name)}",
                        f"lane `{name}` · check `{check}`{named(names)} · run `{run_id}` · location `{LOCATION}`",
                        ["dagster", "lane-check", name])


def check_failed(check_key, names=()):
    asset = "/".join(check_key.asset_key.path)
    return notification(":warning: Asset check failed",
                        f"asset `{asset}` · check `{check_key.name}`{named(names)} · location `{LOCATION}`",
                        ["dagster", "asset-check", check_key.name])


def check_passed(check_key):
    asset = "/".join(check_key.asset_key.path)
    return notification(":white_check_mark: Asset check passed again",
                        f"asset `{asset}` · check `{check_key.name}` · location `{LOCATION}`",
                        ["dagster", "recovered", check_key.name])


def planned(instance, run):
    """The assets `run` planned to materialize (its selection, or what it said it planned)."""
    return set(run.asset_selection or []) | {
        record.dagster_event.event_specific_data.asset_key
        for record in instance.all_logs(run.run_id, of_type=DagsterEventType.ASSET_MATERIALIZATION_PLANNED)}


def run_name(instance, run):
    """What an incident of `run` is called: its lane, else its assets, else its job (never `__ASSET_JOB` alone)."""
    lane = run.tags.get(collect_lane.LANE_TAG)
    if lane:
        return lane
    keys = sorted(key.to_user_string() for key in planned(instance, run))
    if keys:
        return keys[0] if len(keys) == 1 else f"{keys[0]} +{len(keys) - 1}"
    return run.job_name


def lane_of(name):
    """The contract's lane of that name, or None (a run of no lane)."""
    return collect_lane.contract()["collect"]["lanes"].get(name)


def retry_budget():
    """The lanes' one retry budget (contract collect.step_retry max_retries): the runs after the first that a failing
    load's streak may use before it is an incident."""
    return collect_lane.contract()["collect"]["step_retry"]["max_retries"]


def asked_again(instance, run):
    """Whether the failed load's condition asks for one of its tables again (definitions.failed_again): one the run
    planned, did not materialize and no rule (nor a spent retry budget, definitions.FAILED_RUNS) stopped."""
    done = set()
    for record in instance.all_logs(run.run_id, of_type={DagsterEventType.ASSET_MATERIALIZATION,
                                                         DagsterEventType.ASSET_CHECK_EVALUATION}):
        event = record.dagster_event
        if event.event_type == DagsterEventType.ASSET_MATERIALIZATION:
            done.add(event.asset_key)
        elif event.event_specific_data.check_name == NOT_STOPPED and not event.event_specific_data.passed:
            done.add(event.event_specific_data.asset_key)
    return bool(planned(instance, run) - done)


def refused(instance, run):
    """Which rules refused what the failed `run` loaded, for its alarm: the first REFUSALS_TOLD of its contract step's
    lines (REFUSED_CANDIDATE), "" of a run that failed otherwise."""
    for record in instance.all_logs(run.run_id, of_type=DagsterEventType.ASSET_CHECK_EVALUATION):
        entry = (record.dagster_event.event_specific_data.metadata or {}).get(REFUSED_CANDIDATE)
        if entry is not None:
            more = len(entry.value) - REFUSALS_TOLD
            return " · not published: " + "; ".join(entry.value[:REFUSALS_TOLD]) + (f"; +{more} more" if more > 0 else "")
    return ""


def failed_streak(instance, run):
    """How many runs of the lane failed in a row up to `run`, newest first (a success ends the streak; a cancel
    neither ends nor counts)."""
    lane = run.tags.get(collect_lane.LANE_TAG)
    count = 1
    for earlier in instance.get_run_records(
            filters=RunsFilter(tags={collect_lane.LANE_TAG: lane},
                               statuses=[DagsterRunStatus.SUCCESS, DagsterRunStatus.FAILURE]),
            limit=retry_budget() + 1, cursor=run.run_id):
        if earlier.dagster_run.status != DagsterRunStatus.FAILURE:
            break
        count += 1
    return count


def by_hand(run):
    """Whether a person launched `run`."""
    return run.tags.get(collect_lane.LAUNCHED_BY["key"]) == collect_lane.LAUNCHED_BY["value"]


def cause(instance, run):
    """What tells one failure of a lane from another: a digest of the steps that failed and what each said, without the
    words that hold a digit (ids, times, counts, which differ from run to run); of a run that ended in no step, Dagster's
    reason. A digest, for the cursor carries no error text either."""
    said = []
    for record in instance.all_logs(run.run_id, of_type=DagsterEventType.STEP_FAILURE):
        error = record.dagster_event.event_specific_data.error
        while error is not None and error.cause is not None:
            error = error.cause
        said.append(f"{record.dagster_event.step_key} {re.sub(r'[^ ]*[0-9][^ ]*', '', error.message if error else '')}")
    return hashlib.sha256("\n".join(sorted(said) or [run.tags.get("dagster/failure_reason", "")]).encode()).hexdigest()[:12]


def incident(instance, run):
    """Why the failed `run` is an incident, or None when something starts it again by itself."""
    if run.tags.get(WILL_RETRY_TAG) == "true":
        return None
    if by_hand(run):
        return "started by hand, failed"
    lane = lane_of(run.tags.get(collect_lane.LANE_TAG, ""))
    if lane is None or not collect_lane.started_by_inputs(lane):
        return "failed"
    if collect_lane.PLAN_TAG in run.tags or not asked_again(instance, run):
        return "not asked again"
    if failed_streak(instance, run) > retry_budget():
        return "still failing when asked again"
    return None


def status_changes(instance, after):
    """The runs' failures and successes after storage id `after`, oldest first, and the storage id read up to."""
    found, until = [], None
    for kind in (DagsterEventType.RUN_FAILURE, DagsterEventType.RUN_SUCCESS):
        records = instance.fetch_run_status_changes(
            RunStatusChangeRecordsFilter(event_type=kind, after_storage_id=after), limit=CHANGES_PER_TICK,
            ascending=True).records
        found += [(record.storage_id, kind, record.event_log_entry.run_id) for record in records]
        if len(records) == CHANGES_PER_TICK:
            until = records[-1].storage_id if until is None else min(until, records[-1].storage_id)
    found = sorted(change for change in found if until is None or change[0] <= until)
    return found, (found[-1][0] if found else after)


def newest_status_change(instance):
    newest = [instance.fetch_run_status_changes(kind, limit=1).records
              for kind in (DagsterEventType.RUN_FAILURE, DagsterEventType.RUN_SUCCESS)]
    return max((records[0].storage_id for records in newest if records), default=0)


def asset_lane(instance, key):
    """The lane of the run that last materialized `key`, else the asset's name."""
    event = instance.get_latest_materialization_event(key)
    run = instance.get_run_by_id(event.run_id) if event is not None else None
    return (run.tags.get(collect_lane.LANE_TAG) if run is not None else None) or key.to_user_string()


def settled(instance, key, partition=None):
    """The newest materialization record of `key` whose run did not wait (outcome collect_lane.WAITING, or HELD for a
    current table not built yet), did not leave its new code version unread (code_change.NOT_REBUILT) and covered the
    whole table (not one 시도: sido_partitions.ONE_SIDO) and whose rows readers read (not CANDIDATE), None without one: what the asset last settled. A run that waits for an input materializes the asset at its unchanged data version
    (definitions.collector; Dagster Pipes wants every selected asset of a step that opened a session), and Dagster then
    takes it as the asset's latest, with the code version and input versions of a run that read nothing (coordinator
    2026-12-10, W129). Whatever asks what a lane last did, not when it last ran, reads this one: the re-derive
    comparison (definitions.collector) and the freshness and behind judges. Of a partitioned table, what partition
    `partition` last settled, else what the whole table settled before it was partitioned (sido_partitions)."""
    record = settled_in(instance, key, partition)
    return record if record is not None or partition is None else settled_in(instance, key, None)


def settles(record, partition):
    """Whether materialization `record` settled partition `partition` (None: the whole table)."""
    metadata = record.asset_materialization.metadata or {}
    outcome = metadata.get("outcome")
    return ((outcome is None or outcome.value not in code_change.BUILT_NOTHING)
            and sido_partitions.ONE_SIDO not in metadata and CANDIDATE not in metadata
            and record.partition_key == partition)


def settled_in(instance, key, partition):
    """settled of the materializations of partition `partition` alone (None: of the whole table)."""
    cursor = None
    while True:
        page = sido_partitions.materializations(instance, key, partition, SETTLED_PAGE, cursor)
        for record in page.records:
            if settles(record, partition):
                return record
        if not page.has_more:
            return None
        cursor = page.cursor


# The materializations read at a time while looking past a lane's waiting ones (a page, not a bound).
SETTLED_PAGE = 10


@sensor(name="alarm_on_lane_incidents", default_status=DefaultSensorStatus.RUNNING, minimum_interval_seconds=60)
def alarm_on_lane_incidents(context: SensorEvaluationContext):
    instance = context.instance
    keys = list(context.repository_def.asset_graph.get_all_asset_keys())
    freshness = instance.get_freshness_state_records(keys) if keys else {}
    if not context.cursor:
        # The first tick starts at the newest status change and the states as they are: an incident before the
        # sensor's start was its predecessors' to send.
        state = {"after": newest_status_change(instance), "open": {}, "seen": {
            key.to_user_string(): record.updated_at.timestamp() for key, record in freshness.items()},
            "began": get_current_timestamp()}
        judge_findings(instance, context.repository_def.asset_graph, state)
        context.update_cursor(json.dumps(state, sort_keys=True))
        return SkipReason("started at the newest run status change; nothing sent")
    state = json.loads(context.cursor)
    opened, sent = state["open"], 0
    # {lane: the run last told and the causes told} of the lanes whose failure was told and no run succeeded since.
    failures = state.setdefault("failures", {})
    started = get_current_timestamp()
    if "failed" not in state:
        # A sensor starting over (or from before it kept them) sent nothing of what had failed: it still failed.
        state["failed"] = failed_lanes(instance)

    def spent():
        return get_current_timestamp() - started >= TICK_BUDGET.total_seconds()

    changes, _ = status_changes(instance, state["after"])
    for storage_id, kind, run_id in changes:
        if spent():
            break
        state["after"] = storage_id
        run = instance.get_run_by_id(run_id)
        if run is None:
            continue
        name = run_name(instance, run)
        if kind == DagsterEventType.RUN_SUCCESS:
            state["failed"].pop(name, None)
            told = failures.pop(name, None) is not None
            if name in opened and not str(opened[name]).startswith(OWN_END):
                del opened[name]
                told = True
            if told:
                sent += publish(lane_recovered(name, f"run `{run_id}` succeeded"))
            continue
        why, blocked = incident(instance, run), collect_lane.BLOCKED_TAG in run.tags
        if why is None:
            continue
        state["failed"][name] = run_id
        of = cause(instance, run)
        told = failures.setdefault(name, {"run": run_id, "causes": []})
        if of not in told["causes"] or by_hand(run):
            told["run"], told["causes"] = run_id, sorted({*told["causes"], of})
            opened.setdefault(name, run_id)
            why = "the source refused the collector, which asked it nothing more" if blocked else why
            sent += publish(lane_failed(name, run_id, why + refused(instance, run), blocked))
    platform = collect_lane.contract()
    lanes, paused = platform["collect"]["lanes"], data_status.pause(platform)
    let_go(lanes, state)
    if any(kind == DagsterEventType.RUN_SUCCESS for _, kind, _ in changes):
        sent += judge_made(instance, context.repository_def, state)
    sent += judge_gone(context.repository_def.asset_graph, state)
    for key, record in sorted(freshness.items(), key=lambda item: item[0].to_user_string()):
        asset, at = key.to_user_string(), record.updated_at.timestamp()
        if at <= state["seen"].get(asset, float("-inf")):
            continue
        name = asset_lane(instance, AssetKey(key.path))
        if record.freshness_state.value == "FAIL" and name in lanes and data_status.of_the_pause(lanes[name], at, paused):
            continue  # not seen: it is judged again when the pause ends
        state["seen"][asset] = at
        if record.freshness_state.value == "FAIL" and name not in opened:
            opened[name] = asset
            sent += publish(lane_stale(name, asset))
        elif record.freshness_state.value == "PASS":
            # By the asset: the lane that made it since may be another than the one it was late under.
            for name in [name for name, why in opened.items() if why == asset]:
                del opened[name]
                sent += publish(lane_recovered(name, f"asset `{asset}` is fresh"))
    for judge in (lambda: judge_findings(instance, context.repository_def.asset_graph, state),
                  lambda: judge_behind(instance, context.repository_def.asset_graph, state, get_current_timestamp()),
                  lambda: judge_drift(instance, context.repository_def, state)):
        if spent():
            break
        sent += judge()
    else:
        if state["after"] == (changes[-1][0] if changes else state["after"]):
            state["unwritten"] = tell_data_status(context, freshness, state)
            if state["unwritten"] is None:
                state["written_at"] = started
    sent += judge_unwritten(state, started)
    context.update_cursor(json.dumps(state, sort_keys=True))
    if not sent:
        return SkipReason(f"{len(changes)} run status change(s), {len(opened)} open incident(s), nothing new: "
                          + ", ".join(f"{name} ({'failed' if name in failures else kind_of(why)})"
                                      for name, why in sorted(opened.items())))
    return None


def let_go(lanes, state):
    """Forgets the open incidents of the lanes the contract stops by their own `paused`, and says nothing: nothing runs to
    end them, and the contract says why. A lane late still when it starts again is judged then, as new."""
    opened = state["open"]
    for name in [name for name in opened if lanes.get(name, {}).get("paused")]:
        why = opened.pop(name)
        state["failures"].pop(name, None)
        state["seen"].pop(why, None)


def judge_gone(asset_graph, state):
    """Ends the incidents of what the code no longer defines, which nothing judges again: a late asset, a findings check.
    Answers how many it sent."""
    opened, sent = state["open"], 0
    checks = {key.to_user_string() for key in asset_graph.asset_check_keys}
    for kept in (state.get("check_failed", {}), state.get("named_by", {}), state.get("named", {})):
        for check in set(kept) - checks:
            del kept[check]
    for name, why in sorted(opened.items()):
        if (why in state["seen"] and not asset_graph.has(AssetKey.from_user_string(why))
                or why.startswith(CHECK_INCIDENT) and why.removeprefix(CHECK_INCIDENT) not in checks):
            del opened[name]
            sent += publish(lane_recovered(name, "what it was of is no longer defined"))
    return sent


def judge_made(instance, repository_def, state):
    """The incidents of failed runs of no lane, after a tick that saw a run succeed: one ends once every asset its run planned
    was materialized since it ended, by whatever run, or is no longer defined, as is the job of a run that planned none.
    Answers how many it sent."""
    opened, sent, asset_graph = state["open"], 0, repository_def.asset_graph
    lanes = collect_lane.contract()["collect"]["lanes"]
    for name, run_id in sorted(opened.items()):
        run = instance.get_run_record_by_id(run_id) if name not in lanes and kind_of(run_id) == "run" else None
        if run is None:
            continue
        keys = planned(instance, run.dagster_run)
        if not keys and repository_def.has_job(run.dagster_run.job_name):
            continue
        made = {record.asset_entry.asset_key: record.asset_entry.last_materialization
                for record in instance.get_asset_records([key for key in keys if asset_graph.has(key)])}
        if all(not asset_graph.has(key) or (made.get(key) is not None and made[key].timestamp > run.end_time
                                            and not waited(made[key])) for key in keys):
            del opened[name]
            state["failures"].pop(name, None)
            state["failed"].pop(name, None)
            sent += publish(lane_recovered(name, "each of its assets was made since, or is no longer defined"))
    return sent


def kind_of(why):
    """What opened an incident, by its value in the cursor: a check, behind, drift, a stale asset (its key), else a run (its
    id)."""
    prefix = next((each for each in OWN_END if str(why).startswith(each)), None)
    return prefix.rstrip(":") if prefix else "stale" if "/" in str(why) else "run"


def failed_lanes(instance):
    """{lane: run id} of each lane whose newest finished run is a failure nothing starts again."""
    found = {}
    for lane in collect_lane.contract()["collect"]["lanes"]:
        for record in instance.get_run_records(limit=1, filters=RunsFilter(
                tags={collect_lane.LANE_TAG: lane}, statuses=[DagsterRunStatus.SUCCESS, DagsterRunStatus.FAILURE])):
            run = record.dagster_run
            if run.status == DagsterRunStatus.FAILURE and incident(instance, run) is not None:
                found[lane] = run.run_id
    return found


def data_facts(instance, asset_graph, freshness, state, now):
    """What data_status.judge reads, from this tick's judges, by lane: the one judge_behind read (a tile bake's assets
    are not named by theirs), else the asset's op, which a lane names, or of an asset nothing runs (`source_read/<job>`)
    its key's last part. An asset held to a rule that no lane of the contract and no op of ours (the audit, the
    erasure, whose alarm names the asset) makes is in `unowned`."""
    lanes = collect_lane.contract()["collect"]["lanes"]

    def op(asset):
        key = AssetKey.from_user_string(asset.split("[")[0])
        definition = asset_graph.get(key).assets_def if asset_graph.has(key) else None
        return definition.node_def.name if definition is not None and definition.is_executable else None

    def lane(asset):
        return state.get("behind_lanes", {}).get(asset) or op(asset) or AssetKey.from_user_string(
            asset.split("[")[0]).path[-1]

    behind, unread = {}, set()
    for asset, since in state.get("behind", {}).items():
        if now - since >= BEHIND_FOR.total_seconds():
            behind[lane(asset)] = min(since, behind.get(lane(asset), since))
        elif since - state.get("began", float("-inf")) < 2 * BEHIND_EVERY.total_seconds():
            unread.add(lane(asset))  # behind since before the sensor started over, for how long it cannot say
    if "behind_read" not in state:
        unread = {name for name, each in collect_lane.contract()["collect"]["lanes"].items()
                  if collect_lane.started_by_inputs(each)}
    check = AssetCheckKey(AssetKey(source_delivery.ASSET), source_delivery.CHECK)
    newest = newest_evaluations(instance, [key for key in [check] if key in asset_graph.asset_check_keys]).get(check)
    bakes = {AssetKey(["collect", name]): name for name, each in collect_lane.contract()["collect"]["lanes"].items()
             if each["command"] == collect_lane.BAKE_COMMAND}
    held, delivered, delivery = {}, {}, AssetKey(source_delivery.ASSET)
    for record in instance.get_asset_records([key for key in [*bakes, delivery] if asset_graph.has(key)]):
        latest = record.asset_entry.last_materialization
        metadata = (latest.asset_materialization.metadata or {}) if latest is not None else {}
        if record.asset_entry.asset_key == delivery:
            delivered = (source_delivery.reported_summary(metadata) or {}).get("newest", {})
        elif by_pnu_rollback.ROLLED_BACK in metadata:
            held[bakes[record.asset_entry.asset_key]] = str(metadata[by_pnu_rollback.ROLLED_BACK].value)
    return {"failed": state["failed"], "held": held, "delivered": delivered, "check_failed": state["check_failed"], "named": state["named_by"],
            "unowned": {asset for asset in {*state.get("behind", {}), *(key.to_user_string() for key in freshness)}
                        if lane(asset) not in lanes and op(asset) is None},
            "stale": {lane(key.to_user_string()): record.updated_at.timestamp() for key, record in freshness.items()
                      if record.freshness_state.value == "FAIL"},
            "behind": behind, "unread": unread,
            "silent": set(new_names(newest[2], [])[0]) if newest is not None and not newest[1] else set()}


def tell_data_status(context, freshness, state):
    """The tick's judgement for the console (data_status.py). A database that does not answer fails no alarm. Answers what
    kept it from being written, None when it was."""
    try:
        facts = data_facts(context.instance, context.repository_def.asset_graph, freshness, state, get_current_timestamp())
        data_status.write(data_status.judge(facts, collect_lane.contract()), state, operator_requests.connect)
    except Exception as error:  # noqa: BLE001 - whatever it is, the alarms go on
        context.log.warning(f"the data status was not written: {type(error).__name__}")
        return type(error).__name__
    return None


def judge_unwritten(state, now):
    """The console's data status not written for UNWRITTEN_FOR opens its incident unless it is open; written again, by the
    tick that began `now`, ends it. Answers how many it sent."""
    opened = state["open"]
    if state.setdefault("written_at", now) == now:
        return publish(data_status_written()) if opened.pop(DATA_STATUS, None) else 0
    if now - state["written_at"] < UNWRITTEN_FOR.total_seconds() or DATA_STATUS in opened:
        return 0
    opened[DATA_STATUS] = state.get("unwritten") or "not reached"
    return publish(data_status_unwritten(opened[DATA_STATUS]))


def finding_checks(asset_graph):
    """Every lane's shared findings checks (findings.CHECKS)."""
    return sorted((key for key in asset_graph.asset_check_keys if key.name in findings.CHECKS),
                  key=lambda key: key.to_user_string())


def judge_findings(instance, asset_graph, state):
    """The lanes' findings checks newly evaluated since the cursor (`state["checks"]`, a storage id per check): a failure
    opens the lane's incident unless one is open, the same check passing again ends it. An open incident keeps quiet only
    a check that already failed or that failed the run just told; one that names (NAMES) something it had not is sent
    whatever is open. A cursor without them (the
    sensor's first tick, or one from before them) starts at their newest evaluations and sends nothing. Answers how
    many it sent."""
    keys = finding_checks(asset_graph)
    newest_of = newest_evaluations(instance, keys)
    if "check_failed" not in state:
        state["check_failed"] = {key.to_user_string(): asset_lane(instance, key.asset_key)
                                 for key, (_, passed, metadata, _) in newest_of.items()
                                 if not passed and NOT_JUDGED not in metadata}
        state["named_by"] = {key.to_user_string(): [run_id, new_names(metadata, [])[0]]
                             for key, (_, passed, metadata, run_id) in newest_of.items()
                             if not passed and NAMES in metadata}
    if state.get("checks") is None:
        state["checks"] = {key.to_user_string(): newest[0] for key, newest in newest_of.items()}
        return 0
    opened, told, sent = state["open"], state.setdefault("named", {}), 0
    for key in keys:
        newest = newest_of.get(key)
        check = key.to_user_string()
        if newest is None or newest[0] <= state["checks"].get(check, -1):
            continue
        record_id, passed, metadata, run_id = newest
        state["checks"][check] = record_id
        if NOT_JUDGED in metadata:
            continue
        name = asset_lane(instance, key.asset_key)
        names, new = new_names(metadata, told.pop(check, []))
        newly = state["check_failed"].pop(check, None) is None
        state["named_by"].pop(check, None)
        if not passed:
            state["check_failed"][check] = name
        if not passed and names:
            told[check], state["named_by"][check] = names, [run_id, names]
        run_told = run_id in (opened.get(name), state.get("failures", {}).get(name, {}).get("run"))
        if not passed and (name not in opened or new or (newly and not run_told)):
            opened.setdefault(name, CHECK_INCIDENT + check)
            sent += publish(lane_check_failed(name, key.name, run_id, new))
        elif passed and opened.get(name) == CHECK_INCIDENT + check:
            del opened[name]
            sent += publish(lane_recovered(name, f"check `{key.name}` passed"))
    return sent


class TickReads(LoadingContext):
    """One tick's batched and cached reads of the instance: a LoadingContext, as Dagster's request contexts are."""

    def __init__(self, instance):
        self._instance, self._loaders = instance, {}

    @property
    def instance(self):
        return self._instance

    @property
    def loaders(self):
        return self._loaders


def behind_loads(instance, asset_graph):
    """{asset: (lane, when it last settled, why where it is known: a rollback holds it, or what it left out)} of each load's table behind
    now: Dagster's stale status (the UI's "Unsynced") by a cause of its own, an input's data version or its own code version past what its latest
    materialization read; both start a load (definitions.start_condition). A table stale only because an input is
    behind itself (DEPENDENCIES) is that input's lane's. A load whose latest materialization is of a run that waited
    or was held (waited) is behind too: that materialization records the inputs' current versions, so the resolver
    reads it fresh (W129). The lane and the time are of what it last settled (settled), so a run that waits does not
    restart the day; one that never settled has no time (-inf). Nor has one whose latest run left out what Bronze holds
    newer (left_out): it is behind until a run loads that, however often it runs. A partitioned asset has no stale status without its
    partition (dagster 1.13 data_version.py): a table cut into 시도 (sido_partitions) is judged a partition at a time,
    `<table>[<시도>]`; a files or editions partition is no load's table. An input of files is asked for itself (new_files):
    the stale status leaves one of 100 partitions or more out.

    Its reads are batched, and an asset's newest record is read once, by the resolver's own cached reader: read one by
    one they took over a tick's 60 s, so no hour's judgement was ever saved (66 failed ticks a day, 2026-12-23)."""
    platform = collect_lane.contract()
    declared = platform["collect"]["lanes"]
    lanes = {name for name, lane in declared.items() if judged(platform, lane)}
    resolver = CachingStaleStatusResolver(instance, asset_graph, TickReads(instance))
    ops = {key: asset_graph.get(key).assets_def.node_def.name for key in asset_graph.materializable_asset_keys}
    pairs = [(key, partition) for key in sorted(ops, key=lambda key: key.to_user_string())
             if ops[key] in lanes or ops[key] not in declared for partition in partitions_judged(asset_graph.get(key))]
    reads = resolver.instance_queryer
    reads.prefetch_asset_records(asset_graph.get_all_asset_keys())
    found, behind = {}, {}
    for key, partition in pairs:
        latest = reads.get_latest_materialization_or_observation_record(AssetKeyPartitionKey(key, partition))
        shown = key.to_user_string() + (f"[{partition}]" if partition is not None else "")
        if latest is None:
            if ops[key] in lanes and never_made(reads, asset_graph, key):
                found[shown] = (ops[key], float("-inf"), "")
            continue
        lacks = left_out(latest.event_log_entry)
        if not (lacks or waited(latest.event_log_entry) or new_files(reads, asset_graph, key, latest.event_log_entry)) and (
                resolver.get_status(key, partition) != StaleStatus.STALE or all(
                cause.category == StaleCauseCategory.DEPENDENCIES
                for cause in resolver.get_stale_causes(key, partition))):
            continue
        record = None if lacks else latest if settles(latest, partition) else settled(instance, key, partition)
        held = by_pnu_rollback.ROLLED_BACK in (latest.event_log_entry.asset_materialization.metadata or {})
        behind[shown] = ((record or latest).run_id, record, ROLLBACK_HOLDS if held else lacks)
    runs = {run.run_id: run for run in instance.get_runs(RunsFilter(run_ids=sorted({run_id for run_id, _, _ in behind.values()})))
            } if behind else {}
    for shown, (run_id, record, why) in behind.items():
        name = runs[run_id].tags.get(collect_lane.LANE_TAG) if run_id in runs else None
        if name in lanes:
            found[shown] = (name, record.timestamp if record is not None else float("-inf"), why)
    return found


def partitions_judged(node):
    """The partitions of asset graph node `node` behind_loads judges: [None] of an unpartitioned asset, each 시도 of a
    table cut into 시도 (a static partitioning, sido_partitions), none of a files or editions partition (dynamic)."""
    if not node.is_partitioned:
        return [None]
    return node.partitions_def.get_partition_keys() if isinstance(node.partitions_def, StaticPartitionsDefinition) else []


def judged(platform, lane):
    """Whether contract lane `lane` is a load whose falling behind is news: one stopped on purpose, by its own `paused` or
    with every data lane (instigators.lane_status), falls behind because it was stopped."""
    return (collect_lane.started_by_inputs(lane) and lane.get("paused") is not True
            and instigators.lane_status(platform, lane) == DefaultSensorStatus.RUNNING)


def never_made(reads, asset_graph, key):
    """Whether one of the inputs of load table `key`, that no run ever materialized, was made: it is behind since. A lane
    whose first run never comes (its automation never asks, or every run fails before it reports) was skipped here, so a
    served output with no running producer alerted nothing (coordinator 2026-12-16, W136). Its lane is the asset's op (a
    lane's multi_asset is named by its job id)."""
    parents = [reads.get_asset_record(parent) for parent in asset_graph.get(key).parent_keys]
    return any(parent and parent.asset_entry.last_materialization for parent in parents)


def new_files(reads, asset_graph, key, entry):
    """Whether an input of load table `key` cut into files or editions (dynamic partitions) has one whose data version
    moved past the event materialization `entry` read of it: Dagster's own query, which starts the load too
    (data_version_changed). Its stale status skips such an input from 100 partitions on (dagster 1.13.27 data_version.py
    SKIP_PARTITION_DATA_VERSION_DEPENDENCY_THRESHOLD, a constant), so the load read fresh whatever landed. An input
    whose newest event is the one read is not queried."""
    read = extract_data_provenance_from_entry(entry)
    instance = reads.instance
    for parent in asset_graph.get(key).parent_keys:
        parts = asset_graph.get(parent).partitions_def
        record = reads.get_asset_record(parent) if isinstance(parts, DynamicPartitionsDefinition) else None
        since = (read.input_storage_ids.get(parent) if read else None) or 0
        if record and (record.asset_entry.last_materialization_storage_id or 0) > since \
                and instance.event_log_storage.get_updated_data_version_partitions(
                    parent, parts.get_partition_keys(dynamic_partitions_store=instance), since):
            return True
    return False


def waited(entry):
    """Whether the materialization `entry` is of a run that read nothing: it waited for an input (collect_lane.WAITING)
    or was held (HELD), for a current table not built yet (the search names' runs were, five days unseen, 2026-12-23)
    or for the release of a rollback (by_pnu_rollback.ROLLED_BACK)."""
    outcome = (entry.asset_materialization.metadata or {}).get("outcome")
    return outcome is not None and outcome.value in (collect_lane.WAITING, collect_lane.HELD)


def left_out(entry):
    """What Bronze holds newer than the rows of materialization `entry` and its run could not load, in words; "" when it
    loaded all."""
    said = (entry.asset_materialization.metadata or {}).get(collect_lane.LEFT_OUT)
    return f"left out: {said.value}" if said is not None else ""


def judge_behind(instance, asset_graph, state, now):
    """Once a BEHIND_EVERY, in its first BEHIND_WINDOW, the loads' tables behind their inputs (behind_loads): one behind at every read since a day and
    not settled for a day opens its lane's incident unless one is open; it caught up (no longer behind) ends it.
    `state["behind"]` holds when each was first read behind; a read that finds it caught up forgets it. A settled
    materialization that leaves it behind (its inputs moved again during the run) restarts the day: the lane runs; one of
    a run that waited does not. Answers how many it sent."""
    hour = now - now % BEHIND_EVERY.total_seconds()
    if state.get("behind_read", float("-inf")) >= hour or now - hour >= BEHIND_WINDOW.total_seconds():
        return 0
    state["behind_read"] = now
    behind, since = behind_loads(instance, asset_graph), state.setdefault("behind", {})
    state["behind_lanes"] = {asset: name for asset, (name, *_) in behind.items()}
    for asset in set(since) - set(behind):
        del since[asset]
    opened, sent = state["open"], 0
    for name, why in sorted(opened.items()):
        asset = str(why).removeprefix(BEHIND_INCIDENT)
        if str(why).startswith(BEHIND_INCIDENT) and asset not in behind:
            del opened[name]
            sent += publish(lane_recovered(name, f"asset `{asset}` caught up with its inputs"))
    for asset, (name, materialized, why) in sorted(behind.items()):
        start = max(since.setdefault(asset, now), materialized)
        if now - start >= BEHIND_FOR.total_seconds() and name not in opened:
            opened[name] = BEHIND_INCIDENT + asset
            sent += publish(lane_behind(name, asset, why))
    return sent


def drifted(instance, repository_def):
    """{name: (stored, declared)} of each sensor and schedule of this location whose stored state a hand set differs
    from its code's `default_status`. DECLARED_IN_CODE, or no stored state, is the code's own."""
    if instance.schedule_storage is None:
        return {}  # an instance with no schedule storage (an ephemeral one, in a test) stores no state to differ
    declared = {each.name: each.default_status.value
                for each in (*repository_def.sensor_defs, *repository_def.schedule_defs)}
    return {state.instigator_name: (state.status.value, declared[state.instigator_name])
            for state in instance.all_instigator_state()
            if state.repository_selector.location_name == LOCATION and state.instigator_name in declared
            and state.status in HAND_SET and state.status.value != declared[state.instigator_name]}


def judge_drift(instance, repository_def, state):
    """A sensor or schedule whose stored state is not its code's (drifted) opens its own incident, named by it, unless
    one is open; the two agreeing again ends it (the UI's start, or reset to the code's). Alerted, not set back: a
    hand-stop may be a stop someone meant, and the contract's `paused` is where that goes. Answers how many it sent."""
    found, opened, sent = drifted(instance, repository_def), state["open"], 0
    for name, why in sorted(opened.items()):
        if str(why).startswith(DRIFT_INCIDENT) and name not in found:
            del opened[name]
            sent += publish(lane_recovered(name, "its stored state agrees with its code again"))
    for name, (stored, declared) in sorted(found.items()):
        if name not in opened:
            opened[name] = DRIFT_INCIDENT + stored
            sent += publish(instigator_drift(name, stored, declared))
    return sent


def alarmed_checks(asset_graph):
    """The checks whose failure only this route reports: not blocking, not about the run itself, not a lane's findings
    (the incident sensor's, judge_findings)."""
    return sorted((key for key in asset_graph.asset_check_keys
                   if key.name not in RUN_STATE_CHECKS and key.name not in findings.CHECKS
                   and not asset_graph.get_check_spec(key).blocking),
                  key=lambda key: key.to_user_string())


def evaluation_of(record):
    """(storage id, passed, metadata, run id) of a check execution record's evaluation, or None without one."""
    event = record.event.dagster_event if record.event else None
    evaluation = event.event_specific_data if event is not None else None
    if evaluation is None:
        return None
    return record.id, evaluation.passed, dict(evaluation.metadata or {}), record.run_id


def newest_evaluation(instance, check_key):
    """(storage id, passed, metadata, run id) of the check's newest completed evaluation, or None."""
    for record in instance.event_log_storage.get_asset_check_execution_history(
            check_key, limit=1, status=COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES):
        return evaluation_of(record)
    return None


def newest_evaluations(instance, check_keys):
    """{check key: its newest_evaluation} of `check_keys` that have one: their latest executions in one read
    (get_latest_asset_check_execution_by_key), and only a check whose latest is not complete (one running) read alone.
    One read a tick, not one a check: read one by one, the 160 checks of each of the two sensors held the code server's
    0.25 vCPU at its limit, and from 2026-12-10 19:50Z the incident sensor's tick ran past its 60 s every minute, so no
    lane incident was sent and the server, too busy for its health check, was replaced every few minutes (W136)."""
    latest = instance.event_log_storage.get_latest_asset_check_execution_by_key(list(check_keys))
    found = {}
    for key in check_keys:
        record = latest.get(key)
        if record is None:
            continue
        newest = (evaluation_of(record) if record.status in COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES
                  else newest_evaluation(instance, key))
        if newest is not None:
            found[key] = newest
    return found


@sensor(name="alarm_on_check_failure", default_status=DefaultSensorStatus.RUNNING, minimum_interval_seconds=60)
def alarm_on_check_failure(context: SensorEvaluationContext):
    state = json.loads(context.cursor) if context.cursor else {}
    seen, failing, told = state.get("seen", {}), set(state.get("failing", [])), state.get("named", {})
    checks = alarmed_checks(context.repository_def.asset_graph)
    newest_of = newest_evaluations(context.instance, checks)
    sent = 0
    for key in checks:
        newest = newest_of.get(key)
        if newest is None:
            continue
        record_id, passed, metadata, _ = newest
        name = key.to_user_string()
        if record_id <= seen.get(name, -1):
            continue
        seen[name] = record_id
        if NOT_JUDGED in metadata:
            continue
        names, new = new_names(metadata, told.get(name, []))
        if not passed:
            if name not in failing or new:
                sent += publish(check_failed(key, new))
            failing.add(name)
            told[name] = names
        elif name in failing:
            failing.discard(name)
            told.pop(name, None)
            sent += publish(check_passed(key))
    context.update_cursor(json.dumps({"seen": seen, "failing": sorted(failing), "named": told}, sort_keys=True))
    if not sent:
        return SkipReason(f"{len(checks)} check(s), {len(failing)} failing, none newly failed or passed")
    return None


def definitions():
    return Definitions(sensors=[alarm_on_lane_incidents, alarm_on_check_failure])
