"""A failed run, an asset that went stale and a failed check reach the alarm topic as names and ids only (root
ADR-0616 §6).

orchestration/dagster/aws/alerts.py against a real Dagster instance (in memory): a job that fails, a freshness
state change to FAIL and one to PASS. The topic is stood in for; what would be published is read back. The
message is AWS Chatbot's custom notification and carries no error text: the run's failure here says
`a secret-looking answer`, and nothing of it is sent. Skips where Dagster is not installed; the observer's
image runs it (scripts/verify/foundation-dagster-observe.sh).
"""

import importlib.util
import json
import os
import pathlib
import unittest
from unittest import mock

AWS = pathlib.Path(__file__).resolve().parents[1] / "dagster" / "aws"

try:
    import dagster  # noqa: F401
except ImportError:  # pragma: no cover - the default runner has no Dagster
    dagster = None


class Topic:
    def __init__(self):
        self.messages = []

    def publish(self, TopicArn, Message):  # noqa: N803 - boto3's argument names
        self.messages.append((TopicArn, json.loads(Message)))


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class AlarmsCarryNamesOnly(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        spec = importlib.util.spec_from_file_location("aws_alerts", AWS / "alerts.py")
        cls.alerts = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.alerts)

    def setUp(self):
        from dagster import DagsterInstance

        self.instance = DagsterInstance.ephemeral()
        self.addCleanup(self.instance.dispose)
        self.topic = Topic()
        patcher = mock.patch.dict(os.environ, {self.alerts.TOPIC_ENVIRONMENT: "arn:aws:sns:ap-northeast-2:000000000000:alarms"})
        patcher.start()
        self.addCleanup(patcher.stop)
        client = mock.patch.object(self.alerts, "sns", return_value=self.topic)
        client.start()
        self.addCleanup(client.stop)

    def test_a_failed_run_sends_its_job_and_run_id_and_no_error_text(self):
        from dagster import DagsterEventType, build_run_status_sensor_context, job, op

        @op
        def collect():
            raise RuntimeError("a secret-looking answer")

        @job
        def collector():
            collect()

        result = collector.execute_in_process(instance=self.instance, raise_on_error=False)
        failure = next(event for event in result.all_events if event.event_type == DagsterEventType.RUN_FAILURE)
        context = build_run_status_sensor_context(sensor_name="alarm_on_run_failure", dagster_event=failure,
                                                  dagster_instance=self.instance, dagster_run=result.dagster_run)
        self.alerts.alarm_on_run_failure(context.for_run_failure())
        [(topic, message)] = self.topic.messages
        self.assertEqual(topic, "arn:aws:sns:ap-northeast-2:000000000000:alarms")
        self.assertEqual((message["version"], message["source"]), ("1.0", "custom"))
        text = json.dumps(message)
        self.assertIn("collector", text)
        self.assertIn(result.run_id, text)
        self.assertNotIn("secret-looking", text)

    def test_a_failure_dagster_will_retry_sends_nothing_and_its_last_attempt_sends_one(self):
        # W123n: each RAON plan run that failed sent one alarm and its retry another. Dagster's run retries tag the
        # failed run dagster/will_retry as they store its failure; only a failure no retry follows is sent.
        from dagster import DagsterEventType, build_run_status_sensor_context, instance_for_test, job, op

        @op
        def collect():
            raise RuntimeError("cut")

        @job
        def collector():
            collect()

        sent = []
        with instance_for_test(overrides={"run_retries": {"enabled": True}}) as instance:
            for retries in ("1", "0"):
                result = collector.execute_in_process(instance=instance, raise_on_error=False,
                                                      tags={"dagster/max_retries": retries})
                run = instance.get_run_by_id(result.run_id)
                failure = next(event for event in result.all_events if event.event_type == DagsterEventType.RUN_FAILURE)
                context = build_run_status_sensor_context(sensor_name="alarm_on_run_failure", dagster_event=failure,
                                                          dagster_instance=instance, dagster_run=run)
                self.alerts.alarm_on_run_failure(context.for_run_failure())
                sent.append((run.tags.get(self.alerts.WILL_RETRY_TAG), len(self.topic.messages)))
        self.assertEqual(sent, [("true", 0), ("false", 1)])

    def test_a_lane_that_fails_again_is_sent_once_until_a_run_of_it_succeeds(self):
        # W134, coordinator 2026-12-10: a load whose run failed is asked for again at each waiting tick until one
        # succeeds (definitions.failed_again), so a six-hour outage fails a run every tick. The first failure of the
        # lane is sent and the rest of the streak is not; a success starts a new streak; another lane is its own.
        from dagster import DagsterEventType, build_run_status_sensor_context, job, op

        fails = {"now": True}

        @op
        def load():
            if fails["now"]:
                raise RuntimeError("the catalog answered 503")

        @job
        def lane():
            load()

        sent = []
        for name, failing in (("a", True), ("a", True), ("b", True), ("a", False), ("a", True), ("a", True)):
            fails["now"] = failing
            result = lane.execute_in_process(instance=self.instance, raise_on_error=False,
                                             tags={self.alerts.LANE_TAG: name})
            if failing:
                failure = next(event for event in result.all_events if event.event_type == DagsterEventType.RUN_FAILURE)
                context = build_run_status_sensor_context(
                    sensor_name="alarm_on_run_failure", dagster_event=failure, dagster_instance=self.instance,
                    dagster_run=self.instance.get_run_by_id(result.run_id))
                self.alerts.alarm_on_run_failure(context.for_run_failure())
            sent.append(len(self.topic.messages))
        self.assertEqual(sent, [1, 1, 2, 2, 3, 3])

    def change(self, key, new, previous):
        from dagster._core.definitions.freshness import FreshnessStateChange

        self.instance.report_runless_asset_event(FreshnessStateChange(
            key=key, new_state=new, previous_state=previous, state_change_timestamp=0.0))

    def tick(self, repository, cursor=None):
        from dagster import build_sensor_context

        context = build_sensor_context(instance=self.instance, cursor=cursor, repository_def=repository)
        self.alerts.alarm_on_freshness_failure(context)
        return context.cursor

    def test_an_asset_that_went_fail_is_sent_once_and_one_that_passes_is_not(self):
        from dagster import AssetKey, AssetSpec, Definitions
        from dagster._core.definitions.freshness import FreshnessState

        stale, fresh = AssetKey(["source_read", "x"]), AssetKey(["source_read", "y"])
        repository = Definitions(assets=[AssetSpec(stale), AssetSpec(fresh)],
                                 sensors=[self.alerts.alarm_on_freshness_failure]).get_repository_def()
        self.change(stale, FreshnessState.FAIL, FreshnessState.PASS)
        self.change(fresh, FreshnessState.PASS, FreshnessState.UNKNOWN)
        cursor = self.tick(repository)
        [(_, message)] = self.topic.messages
        self.assertIn("source_read/x", message["content"]["description"])
        self.tick(repository, cursor)
        self.assertEqual(len(self.topic.messages), 1, "a state already looked at is not sent again")

    def test_a_failed_check_is_sent_once_and_a_blocking_or_unjudged_one_is_not(self):
        # Coordinator 2026-12-09 (W135): the one route of every lane's checks. A blocking check fails its run, which
        # the run failure alarm sends; a check the run did not get to says so and is no finding.
        from dagster import (AssetCheckResult, AssetCheckSeverity, AssetCheckSpec, Definitions, MaterializeResult,
                             asset, materialize)

        verdicts = {"newly_stale": (False, {"newly_stale": 2})}

        @asset(check_specs=[AssetCheckSpec("newly_stale", asset="fold", blocking=False),
                            AssetCheckSpec("gated", asset="fold", blocking=True)])
        def fold():
            passed, metadata = verdicts["newly_stale"]
            yield MaterializeResult()
            yield AssetCheckResult(check_name="newly_stale", passed=passed, severity=AssetCheckSeverity.WARN,
                                   metadata=metadata)
            yield AssetCheckResult(check_name="gated", passed=True)

        repository = Definitions(assets=[fold], sensors=[self.alerts.alarm_on_check_failure]).get_repository_def()

        def tick(cursor=None):
            from dagster import build_sensor_context

            context = build_sensor_context(instance=self.instance, cursor=cursor, repository_def=repository)
            self.alerts.alarm_on_check_failure(context)
            return context.cursor

        self.assertEqual([key.name for key in self.alerts.alarmed_checks(repository.asset_graph)], ["newly_stale"])
        materialize([fold], instance=self.instance)
        cursor = tick()
        [(_, message)] = self.topic.messages
        self.assertIn("fold", message["content"]["description"])
        self.assertIn("newly_stale", message["content"]["description"])
        self.assertNotIn("2", json.dumps(message["content"]["keywords"]), "names only, never a count or a row")
        cursor = tick(cursor)
        self.assertEqual(len(self.topic.messages), 1, "an evaluation already looked at is not sent again")
        verdicts["newly_stale"] = (False, {self.alerts.NOT_JUDGED: "waits for an input"})
        materialize([fold], instance=self.instance)
        cursor = tick(cursor)
        self.assertEqual(len(self.topic.messages), 1, "a check that judged nothing is no finding")
        verdicts["newly_stale"] = (True, {"newly_stale": 0})
        materialize([fold], instance=self.instance)
        tick(cursor)
        self.assertEqual(len(self.topic.messages), 1)

    def test_the_location_loads_the_three_sensors(self):
        names = {sensor.name for sensor in self.alerts.definitions().sensors}
        self.assertEqual(names, {"alarm_on_run_failure", "alarm_on_freshness_failure", "alarm_on_check_failure"})


if __name__ == "__main__":
    unittest.main()
