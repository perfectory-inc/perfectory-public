"""An incident of a lane, an asset that went stale and a failed check reach the alarm topic as names and ids only (root
ADR-0616 §6), one per lane per incident and one line when it is over (W134, coordinator 2026-12-10).

orchestration/dagster/aws/alerts.py against a real Dagster instance (in memory): jobs and assets that fail and succeed
under a lane's tag, freshness state changes, a check that fails, a load left behind its inputs (Dagster's clock frozen
at the hours that matter) and a sensor whose stored state a hand set. The topic is stood in for; what would be published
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
        """A tick of each polling sensor (the incident and behind sensors), each on its own cursor."""
        from dagster import build_sensor_context

        cursors = dict(cursor or {})
        for each in (self.alerts.alarm_on_lane_incidents, self.alerts.alarm_on_behind_assets):
            context = build_sensor_context(instance=self.instance, cursor=cursors.get(each.name),
                                           repository_def=repository)
            each(context)
            cursors[each.name] = context.cursor
        return cursors

    def ended(self, result):
        """The run's end handed to the run status sensors, as the daemon hands it over once."""
        from dagster import DagsterEventType, build_run_status_sensor_context

        run = self.instance.get_run_by_id(result.run_id)
        kind = DagsterEventType.RUN_FAILURE if run.is_failure else DagsterEventType.RUN_SUCCESS
        [record] = self.instance.all_logs(run.run_id, of_type=kind)
        context = build_run_status_sensor_context(sensor_name="alarm", dagster_event=record.dagster_event,
                                                  dagster_instance=self.instance, dagster_run=run)
        if run.is_failure:
            self.alerts.alarm_on_lane_failure(context.for_run_failure())
        else:
            self.alerts.alarm_on_lane_recovery(context)
        return result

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

        return self.ended(materialize([table], instance=self.instance, raise_on_error=False,
                                      tags={self.alerts.collect_lane.LANE_TAG: lane}))

    def test_a_collectors_failure_is_one_incident_named_by_its_lane_until_a_run_of_it_succeeds(self):
        table, state = self.lane_asset("x_collect")
        failed = self.launch(table, "x_collect")
        self.launch(table, "x_collect")
        state["fails"] = False
        succeeded = self.launch(table, "x_collect")
        self.launch(table, "x_collect")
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
        table, state = self.lane_asset("x_load")
        sent = []
        for _ in range(4):
            self.launch(table, "x_load")
            sent.append(len(self.topic.messages))
        state["fails"] = False
        self.launch(table, "x_load")
        self.assertEqual(sent, [0, 0, 1, 1])
        self.assertIn("still failing when asked again", self.texts()[0])
        self.assertIn("Lane recovered", self.texts()[1])

    def test_a_load_a_rule_stopped_is_an_incident_at_once(self):
        table, _ = self.lane_asset("x_load", stop=True)
        self.launch(table, "x_load")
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
        from dagster import materialize

        table, state = self.lane_asset("x_manual")
        for _ in range(2):
            self.ended(materialize([table], instance=self.instance, raise_on_error=False))
        state["fails"] = False
        self.ended(materialize([table], instance=self.instance, raise_on_error=False))
        failed, recovered = self.texts()
        self.assertIn("lane `x_manual`", failed)
        self.assertIn("Lane recovered", recovered)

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

    def test_a_load_behind_its_inputs_for_a_day_is_its_lanes_incident_until_it_caught_up(self):
        from dagster import DataVersion, Definitions, MaterializeResult, asset
        from dagster._core.test_utils import freeze_time

        version = {"value": "1"}

        @asset(name="x_collect")
        def source():
            return MaterializeResult(data_version=DataVersion(version["value"]))

        @asset(name="x_load", deps=[source])
        def table():
            return MaterializeResult()

        repository = Definitions(assets=[source, table]).get_repository_def()
        start, hour = 1_800_000_000.0, 3600.0
        with freeze_time(start):
            self.launch(source, "x_collect")
            self.launch(table, "x_load")
            cursor = self.tick(repository)
            version["value"] = "2"
            self.launch(source, "x_collect")
            cursor = self.tick(repository, cursor)
        with freeze_time(start + 23 * hour):
            cursor = self.tick(repository, cursor)
        self.assertEqual(self.texts(), [], "behind for less than a day is no incident")
        with freeze_time(start + 25 * hour):
            cursor = self.tick(repository, cursor)
            [text] = self.texts()
            self.assertIn("Lane is behind its inputs", text)
            self.assertIn("lane `x_load` · asset `x_load`", text)
            cursor = self.tick(repository, cursor)
            self.assertEqual(len(self.topic.messages), 1, "an open incident is not sent again")
            self.launch(table, "x_load")
            self.assertEqual(len(self.topic.messages), 1, "a run's success does not end it, catching up does")
            self.tick(repository, cursor)
        self.assertIn("Lane recovered", self.texts()[-1])
        self.assertIn("caught up with its inputs", self.texts()[-1])

    def test_a_load_never_made_though_its_input_was_is_behind_for_a_day_then_its_lanes_incident(self):
        # Coordinator 2026-12-16, W136: a served output had no running producer for 20 days. A load whose first run never
        # comes was skipped by the behind judge (no materialization to be behind with), so nothing alerted.
        from dagster import Definitions, MaterializeResult, asset
        from dagster._core.test_utils import freeze_time

        @asset(name="x_collect")
        def source():
            return MaterializeResult()

        @asset(name="x_load", deps=[source])
        def table():
            return MaterializeResult()

        repository = Definitions(assets=[source, table]).get_repository_def()
        start, hour = 1_800_000_000.0, 3600.0
        with freeze_time(start):
            cursor = self.tick(repository)
            cursor = self.tick(repository, cursor)
        self.assertEqual(self.texts(), [], "a load whose inputs were never made either is owed nothing")
        with freeze_time(start + hour):
            self.launch(source, "x_collect")
            cursor = self.tick(repository, cursor)
        with freeze_time(start + 24 * hour):
            cursor = self.tick(repository, cursor)
        self.assertEqual(self.texts(), [], "never made for less than a day since it was first read so is no incident")
        with freeze_time(start + 26 * hour):
            cursor = self.tick(repository, cursor)
            [text] = self.texts()
            self.assertIn("Lane is behind its inputs", text)
            self.assertIn("lane `x_load` · asset `x_load`", text)
            self.launch(table, "x_load")
        with freeze_time(start + 27 * hour):
            self.tick(repository, cursor)
        self.assertIn("caught up with its inputs", self.texts()[-1])

    def test_a_collector_never_made_is_its_lanes_incident_after_a_day_though_its_freshness_stays_unknown(self):
        # Dagster's freshness leaves a never-materialized asset UNKNOWN, never FAIL (dagster 1.13 freshness.py); its stale
        # status MISSING is what says the lane never ran, the load's input is fine to wait on it (W136 2026-12-16).
        from dagster import Definitions, MaterializeResult, asset
        from dagster._core.test_utils import freeze_time

        @asset(name="x_collect")
        def source():
            return MaterializeResult()

        @asset(name="x_load", deps=[source])
        def table():
            return MaterializeResult()

        repository = Definitions(assets=[source, table]).get_repository_def()
        start, hour = 1_800_000_000.0, 3600.0
        with freeze_time(start):
            cursor = self.tick(repository)
            cursor = self.tick(repository, cursor)
        with freeze_time(start + 26 * hour):
            self.tick(repository, cursor)
        [text] = self.texts()
        self.assertIn("lane `x_collect` · asset `x_collect`", text, "the collector's, not its load's: that one waits on it")

    def test_a_paused_load_never_made_is_stopped_on_purpose_and_no_incident(self):
        from dagster import Definitions, MaterializeResult, asset
        from dagster._core.test_utils import freeze_time

        @asset(name="x_collect")
        def source():
            return MaterializeResult()

        @asset(name="x_load", deps=[source])
        def table():
            return MaterializeResult()

        paused = {"collect": {**CONTRACT["collect"], "lanes": {**CONTRACT["collect"]["lanes"],
                                                              "x_load": {"started_by": "inputs", "paused": True}}}}
        repository = Definitions(assets=[source, table]).get_repository_def()
        start, hour = 1_800_000_000.0, 3600.0
        with mock.patch.object(self.alerts.collect_lane, "contract", return_value=paused):
            with freeze_time(start):
                self.launch(source, "x_collect")
                cursor = self.tick(repository)
            for at in (2, 26, 50):
                with freeze_time(start + at * hour):
                    cursor = self.tick(repository, cursor)
        self.assertEqual(self.texts(), [])

    def test_a_load_that_runs_but_stays_behind_its_moving_inputs_is_no_incident(self):
        from dagster import DataVersion, Definitions, MaterializeResult, asset
        from dagster._core.test_utils import freeze_time

        version = {"value": 0}

        @asset(name="x_collect")
        def source():
            version["value"] += 1
            return MaterializeResult(data_version=DataVersion(str(version["value"])))

        @asset(name="x_load", deps=[source])
        def table():
            return MaterializeResult()

        repository = Definitions(assets=[source, table]).get_repository_def()
        start, hour = 1_800_000_000.0, 3600.0
        with freeze_time(start):
            self.launch(source, "x_collect")
            self.launch(table, "x_load")
            cursor = self.tick(repository)
        # Every half day the load catches up with its input and the input moves on: each read finds it behind, for
        # longer than a day since the first, and each of its materializations restarts the day.
        for at in (1, 13, 25, 37):
            with freeze_time(start + at * hour):
                self.launch(table, "x_load")
                self.launch(source, "x_collect")
                cursor = self.tick(repository, cursor)
        self.assertEqual(self.texts(), [])

    def test_a_load_that_keeps_waiting_for_a_day_is_behind_until_a_run_settles_it(self):
        from dagster import DataVersion, Definitions, MaterializeResult, asset
        from dagster._core.test_utils import freeze_time

        waits = {"value": False}
        waiting = self.alerts.collect_lane.WAITING

        @asset(name="x_collect")
        def source():
            return MaterializeResult(data_version=DataVersion("1"))

        @asset(name="x_load", deps=[source])
        def table():
            # A run that waits materializes at its unchanged data version (definitions.collector, W129 #2279).
            return MaterializeResult(data_version=DataVersion("loaded"),
                                     metadata={"outcome": waiting if waits["value"] else "changed"})

        repository = Definitions(assets=[source, table]).get_repository_def()
        start, hour = 1_800_000_000.0, 3600.0
        with freeze_time(start):
            self.launch(source, "x_collect")
            self.launch(table, "x_load")
            cursor = self.tick(repository)
        # Its runs wait from here on: each records the inputs' current versions, and none restarts the day.
        waits["value"] = True
        for at in (1, 13):
            with freeze_time(start + at * hour):
                self.launch(table, "x_load")
                cursor = self.tick(repository, cursor)
        self.assertEqual(self.texts(), [], "waiting for less than a day is no incident")
        with freeze_time(start + 25 * hour):
            self.launch(table, "x_load")
            cursor = self.tick(repository, cursor)
            [text] = self.texts()
            self.assertIn("Lane is behind its inputs", text)
            self.assertIn("lane `x_load` · asset `x_load`", text)
        waits["value"] = False
        with freeze_time(start + 26 * hour):
            self.launch(table, "x_load")
            self.tick(repository, cursor)
        self.assertIn("Lane recovered", self.texts()[-1])

    def test_a_sensor_stopped_by_hand_is_its_own_incident_until_its_stored_state_agrees_with_its_code(self):
        from dagster import DefaultSensorStatus, Definitions, SkipReason, sensor
        from dagster._core.definitions.run_request import InstigatorType
        from dagster._core.remote_origin import (RegisteredCodeLocationOrigin, RemoteInstigatorOrigin,
                                                 RemoteRepositoryOrigin)
        from dagster._core.scheduler.instigation import InstigatorState, InstigatorStatus
        from dagster._core.test_utils import instance_for_test

        # An instance on disk with the schedule storage the AWS one has; an ephemeral one stores no states.
        held = instance_for_test()
        self.instance = held.__enter__()
        self.addCleanup(held.__exit__, None, None, None)

        @sensor(name="x_collect_automation", default_status=DefaultSensorStatus.RUNNING)
        def lane_sensor(context):
            return SkipReason("nothing to start")

        repository = Definitions(sensors=[lane_sensor]).get_repository_def()

        def stored(status, location=self.alerts.LOCATION):
            origin = RemoteInstigatorOrigin(
                repository_origin=RemoteRepositoryOrigin(
                    code_location_origin=RegisteredCodeLocationOrigin(location_name=location),
                    repository_name=repository.name),
                instigator_name="x_collect_automation")
            return InstigatorState(origin, InstigatorType.SENSOR, status)

        cursor = self.tick(repository)
        self.instance.add_instigator_state(stored(InstigatorStatus.STOPPED, location="another-location"))
        self.instance.add_instigator_state(stored(InstigatorStatus.DECLARED_IN_CODE))
        cursor = self.tick(repository, cursor)
        self.assertEqual(self.texts(), [], "the code's own state, or another location's, is no drift")
        self.instance.update_instigator_state(stored(InstigatorStatus.STOPPED))
        cursor = self.tick(repository, cursor)
        [text] = self.texts()
        self.assertIn("Sensor state drifted", text)
        self.assertIn("`x_collect_automation` is STOPPED in storage and RUNNING in its code", text)
        cursor = self.tick(repository, cursor)
        self.assertEqual(len(self.topic.messages), 1, "an open drift is not sent again")
        self.instance.update_instigator_state(stored(InstigatorStatus.RUNNING))
        self.tick(repository, cursor)
        self.assertIn("Lane recovered", self.texts()[-1])
        self.assertIn("`x_collect_automation`", self.texts()[-1])

    def test_a_service_left_behind_its_gold_is_its_lanes_incident_until_a_run_serves_the_gold_head(self):
        from dagster import AssetKey, AssetSpec, Definitions, MaterializeResult, multi_asset

        findings, key = self.alerts.findings, AssetKey(["collect", "x_bake"])
        found = {"gold_snapshot": "900", "served_snapshot": "900", "heads_warmed": 0, "heads_unwarmed": 0}

        @multi_asset(specs=[AssetSpec(key)], check_specs=findings.specs(key, findings.COMMAND))
        def lane():
            yield MaterializeResult(asset_key=key)
            yield from findings.results(key, {findings.SUMMARY_KEY: dict(found)})

        repository = Definitions(assets=[lane]).get_repository_def()
        self.launch(lane, "x_bake")
        cursor = self.tick(repository)
        found["gold_snapshot"] = "901"
        self.launch(lane, "x_bake")
        cursor = self.tick(repository, cursor)
        [text] = self.texts()
        self.assertIn("Lane check failed", text)
        self.assertIn("lane `x_bake` · check `served_current`", text)
        self.launch(lane, "x_bake")
        cursor = self.tick(repository, cursor)
        self.assertEqual(len(self.topic.messages), 1, "one incident per lane; its run's success does not end it")
        found["served_snapshot"] = "901"
        self.launch(lane, "x_bake")
        self.tick(repository, cursor)
        self.assertIn("Lane recovered", self.texts()[-1])
        self.assertIn("check `served_current` passed", self.texts()[-1])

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

    def test_the_checks_are_read_in_one_read_a_tick_and_a_running_one_alone(self):
        # W136 2026-12-11: read one by one, each sensor's 160 checks held the code server's 0.25 vCPU at its limit and
        # the incident sensor's tick past its 60 s.
        from dagster import AssetCheckResult, AssetCheckSpec, MaterializeResult, asset, materialize

        @asset(check_specs=[AssetCheckSpec(name, asset="fold") for name in ("one", "two")])
        def fold():
            yield MaterializeResult()
            yield AssetCheckResult(check_name="one", passed=False)
            yield AssetCheckResult(check_name="two", passed=True, metadata={"rows": 1})

        materialize([fold], instance=self.instance)
        keys = sorted(fold.check_keys, key=lambda key: key.name)
        alone = [self.alerts.newest_evaluation(self.instance, key) for key in keys]
        storage = self.instance.event_log_storage
        with mock.patch.object(type(storage), "get_asset_check_execution_history",
                               side_effect=AssertionError("a completed check is not read alone")):
            together = self.alerts.newest_evaluations(self.instance, keys)
        self.assertEqual([together[key] for key in keys], alone)
        self.assertEqual([(passed, metadata) for _, passed, metadata, _ in alone], [(False, set()), (True, {"rows"})])

    def test_the_behind_sensor_reads_from_where_its_last_tick_stopped_and_every_asset_in_turn(self):
        # W147 2026-12-16: read all at once at each hour's start, the incident sensor's tick ran past the daemon's 60 s.
        from dagster import Definitions, MaterializeResult, asset, build_sensor_context

        @asset(name="x_collect")
        def source():
            return MaterializeResult()

        loads = []
        for name in ("a_load", "b_load", "c_load"):
            @asset(name=name, deps=[source])
            def load():
                return MaterializeResult()
            loads.append(load)

        repository = Definitions(assets=[source, *loads]).get_repository_def()
        cursor, read = None, []
        with mock.patch.object(self.alerts, "TICK_BUDGET", self.alerts.datetime.timedelta(0)), \
                mock.patch.object(self.alerts, "behind_now",
                                  side_effect=lambda *args: read.append(args[4].to_user_string())):
            for _ in range(5):
                context = build_sensor_context(instance=self.instance, cursor=cursor, repository_def=repository)
                self.alerts.alarm_on_behind_assets(context)
                cursor = context.cursor
        self.assertEqual(read, ["a_load", "b_load", "c_load", "x_collect", "a_load"],
                         "a spent tick reads one and the next goes on from it")

    def test_an_asset_that_waits_for_a_cron_is_held_a_beat_longer_and_one_with_a_freshness_policy_not_at_all(self):
        from dagster import AutomationCondition, Definitions, FreshnessPolicy, MaterializeResult, asset

        @asset(name="x_collect", freshness_policy=FreshnessPolicy.time_window(
            fail_window=self.alerts.datetime.timedelta(days=3)))
        def source():
            return MaterializeResult()

        @asset(name="x_maintenance", deps=[source],
               automation_condition=AutomationCondition.on_cron("30 4 * * *", cron_timezone="Asia/Seoul"))
        def maintenance():
            return MaterializeResult()

        graph = Definitions(assets=[source, maintenance]).get_repository_def().asset_graph
        self.assertEqual(self.alerts.behind_window(graph, maintenance.key), self.alerts.datetime.timedelta(days=2))
        self.assertEqual([self.alerts.held_by_inputs(graph, key) for key in (source.key, maintenance.key)],
                         [False, True])

    def test_the_location_loads_the_alarm_sensors(self):
        names = {sensor.name for sensor in self.alerts.definitions().sensors}
        self.assertEqual(names, {"alarm_on_lane_failure", "alarm_on_lane_recovery", "alarm_on_lane_incidents",
                                 "alarm_on_behind_assets", "alarm_on_check_failure"})


if __name__ == "__main__":
    unittest.main()