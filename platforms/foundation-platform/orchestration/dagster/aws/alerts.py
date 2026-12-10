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
- an asset whose freshness state turned FAIL (a collector's `FreshnessPolicy`, `get_freshness_state_records`).

The incident is named by its lane (the run's `perfectory-platform/lane`; for an asset, the lane of the run that last
materialized it), else the run's assets, else its job. A lane with an open incident sends nothing more until a run of it
succeeds (or the stale asset is fresh again), which sends one "recovered" line. The open incidents, the last run status
change and the freshness states already looked at are the sensor's cursor (Dagster's own state; no ledger of ours).

Beside it, the check alarm: an asset check that failed and that no run failure reports, its asset and check (the one
shared route of every lane's checks, coordinator 2026-12-09, W135). A blocking check's failure fails its run, which the
incident sensor judges; the run-state checks (`RUN_STATE_CHECKS`) say the run waited or failed, the same; an
evaluation that says it judged nothing (`NOT_JUDGED` in its metadata) is no finding. The cursor holds, per check, the
storage id of the last evaluation already looked at, so a failure is sent once.

The topic's rule (coordinator 2026-11-26, infra/aws/chatbot.tf): Chatbot may store and process a
notification in a Region outside ap-northeast-2, so a message carries names and ids only, never an error
text, a log line or a row. A run's failure message can quote the source's answer or a run's last log lines
(dagster-aws quotes them), so it is not sent: the run id leads to it in Dagster.
The message is Chatbot's custom notification (docs: "Custom notifications", schema version 1.0).
"""

import json
import os

from dagster import (AssetKey, DagsterEventType, DagsterRunStatus, DefaultSensorStatus, Definitions, RunsFilter,
                     SensorEvaluationContext, SkipReason, sensor)
from dagster._core.event_api import RunStatusChangeRecordsFilter
from dagster._core.storage.asset_check_execution_record import COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES

import collect_lane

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
# How many run status changes a tick reads at most, of each kind.
CHANGES_PER_TICK = 500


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


def lane_recovered(name, by):
    return notification(":white_check_mark: Lane recovered",
                        f"lane `{name}` · {by} · location `{LOCATION}`",
                        ["dagster", "recovered", name])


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
        # The first tick starts at the newest status change and the states as they are: an incident before the
        # sensor's start was its predecessors' to send.
        context.update_cursor(json.dumps({"after": newest_status_change(instance), "open": {}, "seen": {
            key.to_user_string(): record.updated_at.timestamp() for key, record in freshness.items()}}, sort_keys=True))
        return SkipReason("started at the newest run status change; nothing sent")
    state = json.loads(context.cursor)
    opened, sent = state["open"], 0
    changes, state["after"] = status_changes(instance, state["after"])
    for _, kind, run_id in changes:
        run = instance.get_run_by_id(run_id)
        if run is None:
            continue
        name = run_name(instance, run)
        if kind == DagsterEventType.RUN_SUCCESS:
            if opened.pop(name, None) is not None:
                sent += publish(lane_recovered(name, f"run `{run_id}` succeeded"))
            continue
        why = incident(instance, run)
        if why is not None and name not in opened:
            opened[name] = run_id
            sent += publish(lane_failed(name, run_id, why))
    for key, record in sorted(freshness.items(), key=lambda item: item[0].to_user_string()):
        asset, at = key.to_user_string(), record.updated_at.timestamp()
        if at <= state["seen"].get(asset, float("-inf")):
            continue
        state["seen"][asset] = at
        name = asset_lane(instance, AssetKey(key.path))
        if record.freshness_state.value == "FAIL" and name not in opened:
            opened[name] = asset
            sent += publish(lane_stale(name, asset))
        elif record.freshness_state.value == "PASS" and opened.get(name) == asset:
            del opened[name]
            sent += publish(lane_recovered(name, f"asset `{asset}` is fresh"))
    context.update_cursor(json.dumps(state, sort_keys=True))
    if not sent:
        return SkipReason(f"{len(changes)} run status change(s), {len(opened)} open incident(s), nothing new")
    return None


def alarmed_checks(asset_graph):
    """The checks whose failure only this route reports: not blocking, not about the run itself."""
    return sorted((key for key in asset_graph.asset_check_keys
                   if key.name not in RUN_STATE_CHECKS and not asset_graph.get_check_spec(key).blocking),
                  key=lambda key: key.to_user_string())


def newest_evaluation(instance, check_key):
    """(storage id, passed, metadata keys) of the check's newest completed evaluation, or None."""
    for record in instance.event_log_storage.get_asset_check_execution_history(
            check_key, limit=1, status=COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES):
        event = record.event.dagster_event if record.event else None
        evaluation = event.event_specific_data if event is not None else None
        if evaluation is not None:
            return record.id, evaluation.passed, set((evaluation.metadata or {}).keys())
    return None


@sensor(name="alarm_on_check_failure", default_status=DefaultSensorStatus.RUNNING, minimum_interval_seconds=60)
def alarm_on_check_failure(context: SensorEvaluationContext):
    seen = json.loads(context.cursor) if context.cursor else {}
    checks = alarmed_checks(context.repository_def.asset_graph)
    sent = 0
    for key in checks:
        newest = newest_evaluation(context.instance, key)
        if newest is None:
            continue
        record_id, passed, metadata = newest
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
    return Definitions(sensors=[alarm_on_lane_incidents, alarm_on_check_failure])
