"""The platform's alarms, to the one SNS topic that AWS Chatbot posts to the team's Slack channel (root ADR-0616 §6).

One alarm per lane per incident, and one line when it is over (W134, coordinator 2026-12-10: 151 messages in 36 hours,
each "job `__ASSET_JOB`", named nothing). An incident is a lane that nothing will start again by itself, or a lane
that is not fresh:

- a failed run that nothing starts again: no retry of Dagster's follows it (`dagster/will_retry`), and, for a load,
  its condition asks for none of its tables again (definitions.failed_again: a table the run planned, did not
  materialize and no rule stopped, `not_stopped`; a failure past the lanes' one retry budget with its code and inputs
  unchanged stops as a rule's, definitions.FAILED_RUNS). A collector waits for its beat and a run of no lane for a
  person, so their failure is one. A load whose runs keep failing though asked again is one once its streak has used
  that budget (contract `collect.step_retry` `max_retries` runs after the first), which also covers a failure the step
  did not judge (its NOT_STOPPED unreported);
- an asset whose freshness state turned FAIL (every collector's `FreshnessPolicy`, by its source contract's days or its
  beat, definitions.freshness_policy; `get_freshness_state_records`);
- an asset behind its inputs past its window (Dagster's stale status, the UI's "Unsynced": an input's data version
  moved past the one its last materialization read, and no materialization of it followed for BEHIND_FOR, after the
  next tick of the cron its condition waits for if it waits for one: lakehouse maintenance runs at its beat once its
  table changed). An asset that follows its inputs has no clock of its own, so its age says nothing; that it has not
  caught up does (coordinator 2026-12-10: a lane that stops running alerts within a day). Every asset is held either
  so or by its FreshnessPolicy, never both and never neither (coordinator 2026-12-16, W147;
  test_dagster_aws_freshness); a partitioned one has no stale status without its partition (dagster 1.13
  data_version.py), so its runs' failures are what is sent and the assets that read it are held. An asset of any lane
  that Dagster holds MISSING (never materialized) while no input of it is, is behind as long, whatever its freshness
  policy says (it stays UNKNOWN; W136 2026-12-16);
- a sensor or schedule of this location whose stored state differs from its code's: stopped by hand while its code runs
  it, or the other way round. The contract's `paused` is the only stop switch (a paused lane has no sensor here), so a
  hand-stop is drift (coordinator 2026-12-10: it shows up within a day instead of six). It ends when the two agree
  again, not when a run succeeds. The incident sensor cannot report itself; its stored state is in Dagster's UI;
- a lane's shared findings check that failed (findings.py: a skip that holds, a rising share of rejected rows, a
  quarantine or a refusal); it ends when the same check passes again, not when a run succeeds (the run that failed it
  succeeded too).

The incident is named by its lane (the run's `perfectory-platform/lane`; for an asset, the lane of the run that last
materialized it), else the run's assets, else its job. An open incident sends nothing more until it is over, which sends
one "recovered" line. Each judge is a sensor of its own, and its state is Dagster's (no ledger of ours):

- a run's end: Dagster's run status sensors (`run_failure_sensor`, `run_status_sensor` on SUCCESS), which keep their
  own place in the event log and hand each run's end over once. Whether its lane's incident is open is read off the
  lane's run before it that ended (a cancel neither ends nor counts): open when that one failed and was an incident.
  So a lane's failing streak sends one message and its first success one line;
- freshness, findings checks and drift: the incident sensor, whose cursor holds the freshness states and the
  evaluations already looked at and the incidents they opened;
- behind: the behind sensor, which reads the assets in order from where its cursor left off, for TICK_BUDGET a tick,
  and holds when it first read each one behind (W147, 2026-12-16: read all at once at each hour's start, the tick ran
  past the daemon's 60 s from 08Z).

Beside them, the check alarm: an asset check that failed and that no run failure reports, its asset and check (the one
shared route of every lane's checks, coordinator 2026-12-09, W135). A blocking check's failure fails its run, which the
failure sensor judges; the run-state checks (`RUN_STATE_CHECKS`) say the run waited or failed, the same; an
evaluation that says it judged nothing (`NOT_JUDGED` in its metadata) is no finding. The cursor holds, per check, the
storage id of the last evaluation already looked at, so a failure is sent once.

The topic's rule (coordinator 2026-11-26, infra/aws/chatbot.tf): Chatbot may store and process a
notification in a Region outside ap-northeast-2, so a message carries names and ids only, never an error
text, a log line or a row. A run's failure message can quote the source's answer or a run's last log lines
(dagster-aws quotes them), so it is not sent: the run id leads to it in Dagster.
The message is Chatbot's custom notification (docs: "Custom notifications", schema version 1.0).
"""

import bisect
import datetime
import json
import os

from dagster import (AssetKey, DagsterEventType, DagsterRunStatus, DefaultSensorStatus, Definitions,
                     RunFailureSensorContext, RunsFilter, RunStatusSensorContext, SensorEvaluationContext, SkipReason,
                     run_failure_sensor, run_status_sensor, sensor)
from dagster._core.definitions.data_version import CachingStaleStatusResolver, StaleCauseCategory, StaleStatus
from dagster._core.definitions.declarative_automation.operands.operands import CronTickPassedCondition
from dagster._core.loader import LoadingContext
from dagster._core.scheduler.instigation import InstigatorStatus
from dagster._core.storage.asset_check_execution_record import COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES
# Dagster's own clock: what it stamps events with, and what its tests freeze (dagster._core.test_utils.freeze_time).
from dagster._time import get_current_timestamp
from dagster._utils.schedules import get_smallest_cron_interval

import collect_lane
import findings

TOPIC_ENVIRONMENT = "DAGSTER_ALARM_TOPIC_ARN"
LOCATION = "foundation-aws"
# Dagster's run retries (dagster.yaml run_retries) tag a failed run "true" when a retry of it will start, "false" when
# none will (dagster 1.13.27 _core/instance/methods/event_methods.py, as it stores the run's failure).
WILL_RETRY_TAG = "dagster/will_retry"
# The checks every collect lane's step reports about the run itself (definitions.READY, COLLECTED, LOADED,
# NOT_STOPPED): a failure is a wait or a failed run, which the incident sensor judges.
RUN_STATE_CHECKS = ("ready", "collected", "loaded", "not_stopped")
# A load's table whose run a rule ended (definitions.NOT_STOPPED failed): its condition does not ask for it again.
NOT_STOPPED = "not_stopped"
# The metadata key of an evaluation that judged nothing (a run that did not get to the check).
NOT_JUDGED = "not run"
# How long a tick of the behind sensor reads before it saves where it got to. The daemon gives a sensor's tick 60 s
# (dagster _grpc/utils.py default_sensor_grpc_timeout, DAGSTER_SENSOR_GRPC_TIMEOUT_SECONDS unset) and past them fails
# the tick while the code server runs the body on, so what that body published goes out again from the unsaved cursor
# at the next tick (2026-12-11 07:49Z, W136). Half of it leaves the other half to the slowest asset of a tick.
TICK_BUDGET = datetime.timedelta(seconds=30)
# How often the behind sensor reads: each asset's stale status asks the event log of it and its inputs, on the code
# server's 0.25 vCPU that also serves the automation sensors; against a window of a day a read every few minutes finds
# a lane behind within minutes of its window.
BEHIND_INTERVAL = datetime.timedelta(minutes=10)
# An open incident a lane's shared findings check opened (findings.py): its own pass ends it, not a run's success, which
# the run that failed it is too.
CHECK_INCIDENT = "check:"
# An open incident of an asset behind its inputs, of an asset whose freshness failed and of a sensor or schedule whose
# stored state is not its code's.
BEHIND_INCIDENT = "behind:"
FRESH_INCIDENT = "fresh:"
DRIFT_INCIDENT = "drift:"
# The incidents the incident sensor opens and ends (a cursor of before W147 also held the run failures' and the behind
# judge's, now their own sensors').
OWN_INCIDENTS = (FRESH_INCIDENT, CHECK_INCIDENT, DRIFT_INCIDENT)
# How long an asset may stay behind its inputs with no materialization of it (coordinator 2026-12-10: within a day).
BEHIND_FOR = datetime.timedelta(days=1)
# What a stored state says a hand set (dagster 1.13 instigation.py: DECLARED_IN_CODE, or no row, is the code's own).
HAND_SET = (InstigatorStatus.RUNNING, InstigatorStatus.STOPPED)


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


def lane_failed(name, run_id, why):
    return notification(":rotating_light: Lane failed",
                        f"lane `{name}` · {why} · run `{run_id}` · location `{LOCATION}`",
                        ["dagster", "lane-failure", name])


def lane_stale(name, asset):
    return notification(":hourglass: Lane is not fresh",
                        f"lane `{name}` · asset `{asset}` is FAIL · location `{LOCATION}`",
                        ["dagster", "freshness", name])


def lane_behind(name, asset):
    return notification(":hourglass: Lane is behind its inputs",
                        f"lane `{name}` · asset `{asset}` has not caught up with its inputs in its window · location `{LOCATION}`",
                        ["dagster", "behind", name])


def instigator_drift(name, stored, declared):
    return notification(":no_entry: Sensor state drifted",
                        f"`{name}` is {stored} in storage and {declared} in its code; the contract's `paused` is the "
                        f"only stop switch · location `{LOCATION}`",
                        ["dagster", "drift", name])


def lane_recovered(name, by):
    return notification(":white_check_mark: Lane recovered",
                        f"lane `{name}` · {by} · location `{LOCATION}`",
                        ["dagster", "recovered", name])


def lane_check_failed(name, check, run_id):
    return notification(":warning: Lane check failed",
                        f"lane `{name}` · check `{check}` · run `{run_id}` · location `{LOCATION}`",
                        ["dagster", "lane-check", name])


def check_failed(check_key):
    asset = "/".join(check_key.asset_key.path)
    return notification(":warning: Asset check failed",
                        f"asset `{asset}` · check `{check_key.name}` · location `{LOCATION}`",
                        ["dagster", "asset-check", check_key.name])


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


def incident(instance, run):
    """Why the failed `run` is an incident, or None when something starts it again by itself."""
    if run.tags.get(WILL_RETRY_TAG) == "true":
        return None
    lane = lane_of(run.tags.get(collect_lane.LANE_TAG, ""))
    if lane is None or not collect_lane.started_by_inputs(lane):
        return "failed"
    if not asked_again(instance, run):
        return "not asked again"
    if failed_streak(instance, run) > retry_budget():
        return "still failing when asked again"
    return None


def previous_end(instance, run, name):
    """The newest run before `run` of incident `name` that succeeded or failed (a cancel neither ends nor counts), or
    None: of its lane, else of its job and named the same (run_name)."""
    lane = run.tags.get(collect_lane.LANE_TAG)
    statuses = [DagsterRunStatus.SUCCESS, DagsterRunStatus.FAILURE]
    filters = (RunsFilter(tags={collect_lane.LANE_TAG: lane}, statuses=statuses) if lane
               else RunsFilter(job_name=run.job_name, statuses=statuses))
    cursor = run.run_id
    while True:
        records = instance.get_run_records(filters=filters, limit=SETTLED_PAGE, cursor=cursor)
        for record in records:
            if lane or run_name(instance, record.dagster_run) == name:
                return record.dagster_run
        if len(records) < SETTLED_PAGE:
            return None
        cursor = records[-1].dagster_run.run_id


def incident_open(instance, run, name):
    """Whether incident `name` is open as `run` ends: the run of it that ended before failed, and was an incident."""
    earlier = previous_end(instance, run, name)
    return (earlier is not None and earlier.status == DagsterRunStatus.FAILURE
            and incident(instance, earlier) is not None)


@run_failure_sensor(name="alarm_on_lane_failure", default_status=DefaultSensorStatus.RUNNING,
                    minimum_interval_seconds=60)
def alarm_on_lane_failure(context: RunFailureSensorContext):
    instance, run = context.instance, context.dagster_run
    why = incident(instance, run)
    if why is None:
        return SkipReason(f"run {run.run_id} is started again by itself")
    name = run_name(instance, run)
    if incident_open(instance, run, name):
        return SkipReason(f"{name}'s incident is open")
    publish(lane_failed(name, run.run_id, why))
    return None


@run_status_sensor(name="alarm_on_lane_recovery", run_status=DagsterRunStatus.SUCCESS,
                   default_status=DefaultSensorStatus.RUNNING, minimum_interval_seconds=60)
def alarm_on_lane_recovery(context: RunStatusSensorContext):
    instance, run = context.instance, context.dagster_run
    name = run_name(instance, run)
    if not incident_open(instance, run, name):
        return SkipReason(f"{name} had no open incident")
    publish(lane_recovered(name, f"run `{run.run_id}` succeeded"))
    return None


def asset_lane(instance, key):
    """The lane of the run that last materialized `key`, else the asset's name."""
    event = instance.get_latest_materialization_event(key)
    run = instance.get_run_by_id(event.run_id) if event is not None else None
    return (run.tags.get(collect_lane.LANE_TAG) if run is not None else None) or key.to_user_string()


def settled(instance, key):
    """The newest materialization record of `key` whose run did not wait (outcome collect_lane.WAITING), None without
    one: what the asset last settled. A run that waits for an input materializes the asset at its unchanged data version
    (definitions.collector; Dagster Pipes wants every selected asset of a step that opened a session), and Dagster then
    takes it as the asset's latest, with the code version and input versions of a run that read nothing (coordinator
    2026-12-10, W129). Whatever asks what a lane last did, not when it last ran, reads this one: the re-derive
    comparison (definitions.collector) and the freshness and behind judges."""
    cursor = None
    while True:
        page = instance.fetch_materializations(key, limit=SETTLED_PAGE, cursor=cursor)
        for record in page.records:
            outcome = (record.asset_materialization.metadata or {}).get("outcome")
            if outcome is None or outcome.value != collect_lane.WAITING:
                return record
        if not page.has_more:
            return None
        cursor = page.cursor


# The materializations read at a time while looking past a lane's waiting ones (a page, not a bound).
SETTLED_PAGE = 50


@sensor(name="alarm_on_lane_incidents", default_status=DefaultSensorStatus.RUNNING, minimum_interval_seconds=60)
def alarm_on_lane_incidents(context: SensorEvaluationContext):
    instance = context.instance
    keys = list(context.repository_def.asset_graph.get_all_asset_keys())
    freshness = instance.get_freshness_state_records(keys) if keys else {}
    if not context.cursor:
        # The first tick starts at the states as they are: an incident before the sensor's start was its
        # predecessors' to send.
        state = {"open": {}, "seen": {
            key.to_user_string(): record.updated_at.timestamp() for key, record in freshness.items()}}
        judge_findings(instance, context.repository_def.asset_graph, state)
        context.update_cursor(json.dumps(state, sort_keys=True))
        return SkipReason("started at the freshness states and checks as they are; nothing sent")
    saved = json.loads(context.cursor)
    state = {"open": {name: why for name, why in saved["open"].items() if str(why).startswith(OWN_INCIDENTS)},
             "seen": saved["seen"], "checks": saved.get("checks")}
    opened, sent = state["open"], 0
    for key, record in sorted(freshness.items(), key=lambda item: item[0].to_user_string()):
        asset, at = key.to_user_string(), record.updated_at.timestamp()
        if at <= state["seen"].get(asset, float("-inf")):
            continue
        state["seen"][asset] = at
        name = asset_lane(instance, AssetKey(key.path))
        if record.freshness_state.value == "FAIL" and name not in opened:
            opened[name] = FRESH_INCIDENT + asset
            sent += publish(lane_stale(name, asset))
        elif record.freshness_state.value == "PASS" and opened.get(name) == FRESH_INCIDENT + asset:
            del opened[name]
            sent += publish(lane_recovered(name, f"asset `{asset}` is fresh"))
    sent += judge_findings(instance, context.repository_def.asset_graph, state)
    sent += judge_drift(instance, context.repository_def, state)
    context.update_cursor(json.dumps(state, sort_keys=True))
    if not sent:
        return SkipReason(f"{len(opened)} open incident(s), nothing new")
    return None


def finding_checks(asset_graph):
    """Every lane's shared findings checks (findings.CHECKS)."""
    return sorted((key for key in asset_graph.asset_check_keys if key.name in findings.CHECKS),
                  key=lambda key: key.to_user_string())


def judge_findings(instance, asset_graph, state):
    """The lanes' findings checks newly evaluated since the cursor (`state["checks"]`, a storage id per check): a failure
    opens the lane's incident unless one is open, the same check passing again ends it. A cursor without them (the
    sensor's first tick, or one from before them) starts at their newest evaluations and sends nothing. Answers how
    many it sent."""
    keys = finding_checks(asset_graph)
    newest_of = newest_evaluations(instance, keys)
    if state.get("checks") is None:
        state["checks"] = {key.to_user_string(): newest[0] for key, newest in newest_of.items()}
        return 0
    opened, sent = state["open"], 0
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
        if not passed and name not in opened:
            opened[name] = CHECK_INCIDENT + check
            sent += publish(lane_check_failed(name, key.name, run_id))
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


def behind_keys(asset_graph):
    """The assets the behind sensor reads, in its order: every materializable one that is not partitioned (a partitioned
    asset has no stale status without its partition, dagster 1.13 data_version.py)."""
    return sorted((key for key in asset_graph.materializable_asset_keys if not asset_graph.get(key).is_partitioned),
                  key=lambda key: key.to_user_string())


def held_by_inputs(asset_graph, key):
    """Whether the behind sensor holds `key` to its inputs: it has inputs to follow, and no FreshnessPolicy holds it to a
    clock instead (definitions.freshness_policy: a collector's beat or days, a load's stated window). An asset is held
    one way, never both (coordinator 2026-12-16, W147)."""
    node = asset_graph.get(key)
    return node.freshness_policy is None and bool(node.parent_keys)


def cron_of(condition):
    """The cron `condition` waits for (its CronTickPassedCondition, as AutomationCondition.on_cron's), else None."""
    if condition is None:
        return None
    if isinstance(condition, CronTickPassedCondition):
        return condition.cron_schedule
    return next((cron for cron in map(cron_of, condition.children) if cron), None)


def behind_window(asset_graph, key):
    """How long `key` may stay behind its inputs: BEHIND_FOR, after the next tick of the cron its condition waits for if
    it waits for one (lakehouse maintenance runs at its beat once its table changed, so it is due a beat after)."""
    cron = cron_of(asset_graph.get(key).automation_condition)
    return BEHIND_FOR + (get_smallest_cron_interval(cron) if cron else datetime.timedelta(0))


def behind_now(instance, asset_graph, resolver, lanes, key, latest):
    """(lane, when it last settled) if `key` is behind now, else None. Behind is Dagster's stale status (the UI's
    "Unsynced") by a cause of its own, an input's data version or its own code version past what its latest
    materialization (`latest`) read; a table stale only because an input is behind itself (DEPENDENCIES) is that input's
    lane's. One whose latest materialization is of a run that waited (collect_lane.WAITING) is behind too: that
    materialization records the inputs' current versions, so the resolver reads it fresh (W129). The lane and the time
    are of what it last settled (settled), so a run that waits does not restart the day; one that never settled has no
    time (-inf), as has any lane's asset never made by its own lane (missing_by_its_own_lane). The lane is the run's,
    else the asset's name; a paused lane is stopped on purpose."""
    node = asset_graph.get(key)
    if latest is None:
        name = node.assets_def.node_def.name
        return (name, float("-inf")) if missing_by_its_own_lane(resolver, asset_graph, key, lanes.get(name)) else None
    if not held_by_inputs(asset_graph, key):
        return None
    if not waited(latest) and (resolver.get_status(key) != StaleStatus.STALE or all(
            cause.category == StaleCauseCategory.DEPENDENCIES for cause in resolver.get_stale_causes(key))):
        return None
    record = settled(instance, key)
    run = instance.get_run_by_id((record.event_log_entry if record is not None else latest).run_id)
    name = (run.tags.get(collect_lane.LANE_TAG) if run is not None else None) or key.to_user_string()
    if (lanes.get(name) or {}).get("paused") is True:
        return None
    return name, (record.timestamp if record is not None else float("-inf"))


def missing_by_its_own_lane(resolver, asset_graph, key, lane):
    """Whether `key`, an asset of `lane` (its op, a lane's multi_asset being named by its job id), is Dagster's MISSING
    (never materialized) and no input of it is: the lane's own silence, not an input's. A lane whose first run never
    comes (its automation never asks, or every run fails before it reports) has no freshness to fail, since Dagster's
    freshness leaves a never-materialized asset UNKNOWN (dagster 1.13 freshness.py), so a served output with no running
    producer alerted nothing (coordinator 2026-12-16, W136). A paused lane is stopped on purpose (contract `paused`, the
    only stop switch) and is not judged."""
    if lane is None or lane.get("paused") is True or resolver.get_status(key) != StaleStatus.MISSING:
        return False
    return all(resolver.get_status(parent) != StaleStatus.MISSING for parent in asset_graph.get(key).parent_keys)


def waited(entry):
    """Whether the materialization `entry` is of a run that waited for an input (collect_lane.WAITING)."""
    outcome = (entry.asset_materialization.metadata or {}).get("outcome")
    return outcome is not None and outcome.value == collect_lane.WAITING


@sensor(name="alarm_on_behind_assets", default_status=DefaultSensorStatus.RUNNING,
        minimum_interval_seconds=int(BEHIND_INTERVAL.total_seconds()))
def alarm_on_behind_assets(context: SensorEvaluationContext):
    """The assets behind their inputs (behind_now), read in order from the cursor's `next` for TICK_BUDGET: one behind
    at every read since its window (behind_window) and not settled within it opens its lane's incident unless one is
    open; it caught up ends it. `behind` holds when each was first read behind; a read that finds it caught up forgets
    it. A settled materialization that leaves it behind (its inputs moved again during the run) restarts the window: the
    lane runs; one of a run that waited does not."""
    instance, asset_graph = context.instance, context.repository_def.asset_graph
    state = json.loads(context.cursor) if context.cursor else {}
    opened, since = state.setdefault("open", {}), state.setdefault("behind", {})
    keys = behind_keys(asset_graph)
    names = [key.to_user_string() for key in keys]
    for asset in set(since) - set(names):
        del since[asset]
    for name, why in sorted(opened.items()):
        if why.removeprefix(BEHIND_INCIDENT) not in names:
            del opened[name]
    first = bisect.bisect_left(names, state.get("next", ""))
    order = keys[first:] + keys[:first]
    lanes = collect_lane.contract()["collect"]["lanes"]
    resolver = CachingStaleStatusResolver(instance, asset_graph, TickReads(instance))
    # Every asset's latest materialization in one read, not one an asset (newest_evaluations).
    latest_of = {record.asset_entry.asset_key: record.asset_entry.last_materialization
                 for record in instance.get_asset_records(keys)} if keys else {}
    now, read, sent = get_current_timestamp(), 0, 0
    for key in order:
        if read and get_current_timestamp() - now >= TICK_BUDGET.total_seconds():
            break
        read += 1
        asset = key.to_user_string()
        found = behind_now(instance, asset_graph, resolver, lanes, key, latest_of.get(key))
        if found is None:
            since.pop(asset, None)
            for name, why in sorted(opened.items()):
                if why == BEHIND_INCIDENT + asset:
                    del opened[name]
                    sent += publish(lane_recovered(name, f"asset `{asset}` caught up with its inputs"))
            continue
        name, materialized = found
        start = max(since.setdefault(asset, now), materialized)
        if now - start >= behind_window(asset_graph, key).total_seconds() and name not in opened:
            opened[name] = BEHIND_INCIDENT + asset
            sent += publish(lane_behind(name, asset))
    state["next"] = order[read % len(order)].to_user_string() if order else ""
    context.update_cursor(json.dumps(state, sort_keys=True))
    if not sent:
        return SkipReason(f"{read} of {len(keys)} asset(s) read, {len(opened)} behind, nothing new")
    return None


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
    """(storage id, passed, metadata keys, run id) of a check execution record's evaluation, or None without one."""
    event = record.event.dagster_event if record.event else None
    evaluation = event.event_specific_data if event is not None else None
    if evaluation is None:
        return None
    return record.id, evaluation.passed, set((evaluation.metadata or {}).keys()), record.run_id


def newest_evaluation(instance, check_key):
    """(storage id, passed, metadata keys, run id) of the check's newest completed evaluation, or None."""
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
    seen = json.loads(context.cursor) if context.cursor else {}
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
        if not passed and NOT_JUDGED not in metadata:
            sent += publish(check_failed(key))
    context.update_cursor(json.dumps(seen, sort_keys=True))
    if not sent:
        return SkipReason(f"{len(checks)} check(s), none newly failed")
    return None


def definitions():
    return Definitions(sensors=[alarm_on_lane_failure, alarm_on_lane_recovery, alarm_on_lane_incidents,
                                alarm_on_behind_assets, alarm_on_check_failure])
