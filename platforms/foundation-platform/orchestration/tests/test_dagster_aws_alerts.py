"""An incident of a lane, an asset that went stale and a failed check reach the alarm topic as names and ids only (root
ADR-0616 §6), one per lane per incident and one line when it is over (W134, coordinator 2026-12-10).

orchestration/dagster/aws/alerts.py against a real Dagster instance (in memory): jobs and assets that fail and succeed
under a lane's tag, freshness state changes, and a check that fails. The topic is stood in for; what would be published
is read back. The message is AWS Chatbot's custom notification and carries no error text: the runs' failures here say
`a secret-looking answer`, and nothing of it is sent. Skips where Dagster is not installed; the observer's image runs it
(scripts/verify/foundation-dagster-observe.sh).
"""

import importlib.util
import json
import os
import pathlib
import sys
import unittest
from unittest import mock

AWS = pathlib.Path(__file__).resolve().parents[1] / "dagster" / "aws"

try:
    import dagster  # noqa: F401
except ImportError:  # pragma: no cover - the default runner has no Dagster
    dagster = None

# The lanes the runs here carry: a collector (it waits for its beat) and a load (its condition asks again).
CONTRACT = {"collect": {"step_retry": {"max_retries": 2},
                        "lanes": {"x_collect": {"beat": "x.json#/beat"}, "x_load": {"started_by": "inputs"}}}}


class Topic:
    def __init__(self):
        self.messages = []

    def publish(self, TopicArn, Message):  # noqa: N803 - boto3's argument names
        self.messages.append((TopicArn, json.loads(Message)))


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class AlarmsCarryNamesOnly(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        sys.path.insert(0, str(AWS))
        spec = importlib.util.spec_from_file_location("aws_alerts", AWS / "alerts.py")
        cls.alerts = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(cls.alerts)

    def setUp(self):
        from dagster import DagsterInstance

        self.instance = DagsterInstance.ephemeral()
        self.addCleanup(self.instance.dispose)
        self.topic = Topic()
        for patcher in (mock.patch.dict(os.environ, {self.alerts.TOPIC_ENVIRONMENT: "arn:aws:sns:ap-northeast-2:000000000000:alarms"}),
                        mock.patch.object(self.alerts, "sns", return_value=self.topic),
                        mock.patch.object(self.alerts.collect_lane, "contract", return_value=CONTRACT)):
            patcher.start()
            self.addCleanup(patcher.stop)

    def texts(self):
        return [message["content"]["title"] + " " + message["content"]["description"] for _, message in self.topic.messages]

    def tick(self, repository, cursor=None):
        from dagster import build_sensor_context

        context = build_sensor_context(instance=self.instance, cursor=cursor, repository_def=repository)
        self.alerts.alarm_on_lane_incidents(context)
        return context.cursor

    def lane_asset(self, name, *, stop=False):
        """An asset whose run fails while `state["fails"]`, under lane `name`; with `stop`, a rule ends it."""
        from dagster import AssetCheckResult, AssetCheckSpec, Failure, MaterializeResult, asset

        state = {"fails": True}

        @asset(name=name, check_specs=[AssetCheckSpec(self.alerts.NOT_STOPPED, asset=name)])
        def table():
            if state["fails"]:
                if stop:
                    yield AssetCheckResult(check_name=self.alerts.NOT_STOPPED, passed=False)
                    raise Failure("a secret-looking answer", allow_retries=False)
                raise RuntimeError("a secret-looking answer")
            yield MaterializeResult()
            yield AssetCheckResult(check_name=self.alerts.NOT_STOPPED, passed=True)

        return table, state

    def launch(self, table, lane):
        from dagster import materialize

        return materialize([table], instance=self.instance, raise_on_error=False,
                           tags={self.alerts.collect_lane.LANE_TAG: lane})

    def test_the_first_tick_starts_at_the_newest_change_and_sends_nothing(self):
        from dagster import Definitions

        table, _ = self.lane_asset("x_collect")
        self.launch(table, "x_collect")
        repository = Definitions(assets=[table]).get_repository_def()
        cursor = self.tick(repository)
        self.tick(repository, cursor)
        self.assertEqual(self.topic.messages, [], "a failure before the sensor's start was its predecessors' to send")

    def test_a_collectors_failure_is_one_incident_named_by_its_lane_until_a_run_of_it_succeeds(self):
        from dagster import Definitions

        table, state = self.lane_asset("x_collect")
        repository = Definitions(assets=[table]).get_repository_def()
        cursor = self.tick(repository)
        failed = self.launch(table, "x_collect")
        cursor = self.tick(repository, cursor)
        self.launch(table, "x_collect")
        cursor = self.tick(repository, cursor)
        state["fails"] = False
        succeeded = self.launch(table, "x_collect")
        cursor = self.tick(repository, cursor)
        self.launch(table, "x_collect")
        self.tick(repository, cursor)
        first, recovered = self.texts()
        self.assertIn("lane `x_collect`", first)
        self.assertIn(failed.run_id, first)
        self.assertIn("Lane recovered", recovered)
        self.assertIn(succeeded.run_id, recovered)
        text = json.dumps([message for _, message in self.topic.messages])
        self.assertNotIn("secret-looking", text)
        self.assertNotIn("__ASSET_JOB", text)

    def test_a_load_asked_again_is_no_incident_until_its_streak_has_used_the_retry_budget(self):
        # The catalog's 503s of 2026-12-09 failed a load at each waiting tick for six hours: the condition asks again
        # (definitions.failed_again), so a failure is no incident until the streak passes the budget (2 here).
        from dagster import Definitions

        table, state = self.lane_asset("x_load")
        repository = Definitions(assets=[table]).get_repository_def()
        cursor = self.tick(repository)
        sent = []
        for _ in range(4):
            self.launch(table, "x_load")
            cursor = self.tick(repository, cursor)
            sent.append(len(self.topic.messages))
        state["fails"] = False
        self.launch(table, "x_load")
        self.tick(repository, cursor)
        self.assertEqual(sent, [0, 0, 1, 1])
        self.assertIn("still failing when asked again", self.texts()[0])
        self.assertIn("Lane recovered", self.texts()[1])

    def test_a_load_a_rule_stopped_is_an_incident_at_once(self):
        from dagster import Definitions

        table, _ = self.lane_asset("x_load", stop=True)
        repository = Definitions(assets=[table]).get_repository_def()
        cursor = self.tick(repository)
        self.launch(table, "x_load")
        self.tick(repository, cursor)
        [text] = self.texts()
        self.assertIn("not asked again", text)

    def test_a_failure_dagster_will_retry_is_no_incident(self):
        from dagster import instance_for_test

        table, _ = self.lane_asset("x_collect")
        with instance_for_test(overrides={"run_retries": {"enabled": True}}) as instance:
            from dagster import materialize

            verdicts = []
            for retries in ("1", "0"):
                result = materialize([table], instance=instance, raise_on_error=False,
                                     tags={"dagster/max_retries": retries, self.alerts.collect_lane.LANE_TAG: "x_collect"})
                run = instance.get_run_by_id(result.run_id)
                verdicts.append((run.tags.get(self.alerts.WILL_RETRY_TAG), self.alerts.incident(instance, run)))
        self.assertEqual(verdicts, [("true", None), ("false", "failed")])

    def test_a_run_of_no_lane_is_named_by_its_assets(self):
        from dagster import Definitions, materialize

        table, _ = self.lane_asset("x_manual")
        repository = Definitions(assets=[table]).get_repository_def()
        cursor = self.tick(repository)
        materialize([table], instance=self.instance, raise_on_error=False)
        self.tick(repository, cursor)
        [text] = self.texts()
        self.assertIn("lane `x_manual`", text)

    def change(self, key, new, previous, at):
        from dagster._core.definitions.freshness import FreshnessStateChange

        self.instance.report_runless_asset_event(FreshnessStateChange(
            key=key, new_state=new, previous_state=previous, state_change_timestamp=at))

    def test_a_lane_whose_assets_went_fail_is_sent_once_and_recovers_when_fresh(self):
        from dagster import AssetKey, AssetSpec, Definitions, MaterializeResult, multi_asset
        from dagster._core.definitions.freshness import FreshnessState

        stale, also = AssetKey(["collect", "x_collect"]), AssetKey(["collect", "x_collect", "more"])

        @multi_asset(specs=[AssetSpec(stale), AssetSpec(also)])
        def both():
            yield MaterializeResult(asset_key=stale)
            yield MaterializeResult(asset_key=also)

        repository = Definitions(assets=[both]).get_repository_def()
        self.launch(both, "x_collect")
        cursor = self.tick(repository)
        self.change(stale, FreshnessState.FAIL, FreshnessState.PASS, 1.0)
        self.change(also, FreshnessState.FAIL, FreshnessState.PASS, 1.0)
        cursor = self.tick(repository, cursor)
        [text] = self.texts()
        self.assertIn("lane `x_collect`", text)
        self.assertIn("collect/x_collect", text)
        cursor = self.tick(repository, cursor)
        self.assertEqual(len(self.topic.messages), 1, "a state already looked at is not sent again")
        self.change(stale, FreshnessState.PASS, FreshnessState.FAIL, 2.0)
        self.tick(repository, cursor)
        self.assertIn("Lane recovered", self.texts()[-1])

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

    def test_the_location_loads_the_two_sensors(self):
        names = {sensor.name for sensor in self.alerts.definitions().sensors}
        self.assertEqual(names, {"alarm_on_lane_incidents", "alarm_on_check_failure"})


if __name__ == "__main__":
    unittest.main()
