"""What on AWS reaches the alarm channel from Dagster itself (root ADR-0616 §6, W107).

Three built-in sensors of this code location publish to the account's one alarm topic (infra/aws/dagster.tf),
which AWS Chatbot posts to one Slack channel:

- a run that failed and that no retry of Dagster's will start again: its job, its run id and this location
  (`run_failure_sensor`);
- an asset of this location whose freshness state became FAIL: its key (the latest freshness state Dagster's
  freshness daemon keeps for an asset with a `FreshnessPolicy`, `get_freshness_state_records`; the cursor
  holds, per asset, the time of the last state already looked at, so a FAIL is sent once);
- an asset check that failed and that no run failure reports: its asset and check (the one shared route of every
  lane's checks, coordinator 2026-12-09, W135). A blocking check's failure fails its run, which the first sensor
  sends; the run-state checks (`RUN_STATE_CHECKS`) say the run waited or failed, the same; an evaluation that says
  it judged nothing (`NOT_JUDGED` in its metadata) is no finding. The cursor holds, per check, the storage id of
  the last evaluation already looked at, so a failure is sent once.

A lane's failed run continues a failure already sent when the lane's run before it failed too (W134, coordinator
2026-12-10): a load whose run failed is asked for again at each waiting tick until a run of it succeeds
(definitions.failed_again), so an outage of hours sends its first failure, not one per tick.

The topic's rule (coordinator 2026-11-26, infra/aws/chatbot.tf): Chatbot may store and process a
notification in a Region outside ap-northeast-2, so a message carries names and ids only, never an error
text, a log line or a row. A run's failure message can quote the source's answer or a run's last log lines
(dagster-aws quotes them), so it is not sent: the run id leads to it in Dagster.
The message is Chatbot's custom notification (docs: "Custom notifications", schema version 1.0).
"""

import json
import os

from dagster import (AssetKey, DagsterRunStatus, DefaultSensorStatus, Definitions, RunFailureSensorContext, RunsFilter,
                     SensorEvaluationContext, SkipReason, run_failure_sensor, sensor)
from dagster._core.storage.asset_check_execution_record import COMPLETED_ASSET_CHECK_EXECUTION_RECORD_STATUSES

TOPIC_ENVIRONMENT = "DAGSTER_ALARM_TOPIC_ARN"
LOCATION = "foundation-aws"
# Dagster's run retries (dagster.yaml run_retries) tag a failed run "true" when a retry of it will start, "false" when
# none will (dagster 1.13.27 _core/instance/methods/event_methods.py, as it stores the run's failure).
WILL_RETRY_TAG = "dagster/will_retry"
# The checks every collect lane's step reports about the run itself (definitions.READY, COLLECTED, LOADED): a failure
# is a wait or a failed run, which the run failure alarm reports.
RUN_STATE_CHECKS = ("ready", "collected", "loaded", "not_stopped")
# A lane's runs carry its id (collect_lane.LANE_TAG); a run of its files, the file's partition too.
LANE_TAG = "perfectory-platform/lane"
PARTITION_TAG = "dagster/partition"
FINISHED = [DagsterRunStatus.SUCCESS, DagsterRunStatus.FAILURE, DagsterRunStatus.CANCELED]
# The metadata key of an evaluation that judged nothing (a run that did not get to the check).
NOT_JUDGED = "not run"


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


def run_failed(job_name, run_id):
    return notification(":rotating_light: Dagster run failed",
                        f"job `{job_name}` · run `{run_id}` · location `{LOCATION}`",
                        ["dagster", "run-failure", job_name])


def freshness_failed(asset_key):
    key = "/".join(asset_key.path)
    return notification(":hourglass: Asset is not fresh",
                        f"asset `{key}` is FAIL · location `{LOCATION}`",
                        ["dagster", "freshness", key])


def check_failed(check_key):
    asset = "/".join(check_key.asset_key.path)
    return notification(":warning: Asset check failed",
                        f"asset `{asset}` · check `{check_key.name}` · location `{LOCATION}`",
                        ["dagster", "asset-check", check_key.name])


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


def continues_a_sent_failure(instance, run):
    """Whether the lane's finished run before `run` (of the same file, for a file's run) failed and no retry of
    Dagster's followed it: that failure, or the first of its streak, was sent. A success or a cancel ends a streak."""
    lane = run.tags.get(LANE_TAG)
    if lane is None:
        return False
    partition = run.tags.get(PARTITION_TAG)
    # Newest first, older than `run` in the run storage's own order (its timestamps are seconds in SQLite).
    for earlier in instance.get_run_records(filters=RunsFilter(tags={LANE_TAG: lane}, statuses=FINISHED), limit=50,
                                            cursor=run.run_id):
        if earlier.dagster_run.tags.get(PARTITION_TAG) == partition:
            return (earlier.dagster_run.status == DagsterRunStatus.FAILURE
                    and earlier.dagster_run.tags.get(WILL_RETRY_TAG) != "true")
    return False


@run_failure_sensor(name="alarm_on_run_failure", default_status=DefaultSensorStatus.RUNNING,
                    monitor_all_code_locations=True)
def alarm_on_run_failure(context: RunFailureSensorContext):
    if context.dagster_run.tags.get(WILL_RETRY_TAG) == "true":
        # Its retry's outcome is the verdict, and the retry's failure is sent (W123n: each failed RAON plan run and
        # its retry sent one each).
        return
    if continues_a_sent_failure(context.instance, context.dagster_run):
        return
    publish(run_failed(context.dagster_run.job_name, context.dagster_run.run_id))


@sensor(name="alarm_on_freshness_failure", default_status=DefaultSensorStatus.RUNNING, minimum_interval_seconds=60)
def alarm_on_freshness_failure(context: SensorEvaluationContext):
    seen = json.loads(context.cursor) if context.cursor else {}
    keys = list(context.repository_def.asset_graph.get_all_asset_keys())
    records = context.instance.get_freshness_state_records(keys) if keys else {}
    sent = 0
    for key, record in sorted(records.items(), key=lambda item: item[0].to_user_string()):
        name, at = key.to_user_string(), record.updated_at.timestamp()
        if at <= seen.get(name, float("-inf")):
            continue
        seen[name] = at
        if record.freshness_state.value == "FAIL":
            sent += publish(freshness_failed(AssetKey(key.path)))
    context.update_cursor(json.dumps(seen, sort_keys=True))
    if not sent:
        return SkipReason(f"{len(keys)} asset(s), no freshness state newly FAIL")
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
    return Definitions(sensors=[alarm_on_run_failure, alarm_on_freshness_failure, alarm_on_check_failure])
