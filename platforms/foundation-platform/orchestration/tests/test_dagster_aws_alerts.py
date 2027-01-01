"""An incident of a lane, an asset that went stale and a failed check reach the alarm topic as names and ids only, one per lane per incident and one line
when it is over (W134, coordinator 2026-12-10).

orchestration/foundation_dagster/alerts.py against a real Dagster instance (in memory): jobs and assets that fail and succeed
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
import unittest
from unittest import mock

AWS = pathlib.Path(__file__).resolve().parents[1] / "foundation_dagster"

try:
    import dagster  # noqa: F401
except ImportError:  # pragma: no cover - the default runner has no Dagster
    dagster = None

# The lanes the runs here carry: a collector (it waits for its beat) and a load (its condition asks again).
CONTRACT = {"dagster": {"automation": {"paused": False}}, "checks": {"code_changed": {}},
            "collect": {"step_retry": {"max_retries": 2},
                        "lanes": {"x_collect": {"command": "collect-x", "beat": "x.json#/beat"},
                                  "x_load": {"command": "load-x", "started_by": "inputs"},
                                  "x_bake": {"command": "run-by-pnu-bake", "started_by": "inputs"}}}}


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

    def launch(self, table, lane, **tags):
        from dagster import materialize

        return materialize([table], instance=self.instance, raise_on_error=False,
                           tags={self.alerts.collect_lane.LANE_TAG: lane, **tags})

    def test_the_first_tick_starts_at_the_newest_change_and_sends_nothing(self):
        from dagster import Definitions

        table, _ = self.lane_asset("x_collect")
        self.launch(table, "x_collect")
        repository = Definitions(assets=[table]).get_repository_def()
        cursor = self.tick(repository)
        self.tick(repository, cursor)
        self.assertEqual(self.topic.messages, [], "a failure before the sensor's start was its predecessors' to send")

    def test_a_sensor_that_starts_over_still_says_what_had_failed_and_a_dead_database_stops_no_alarm(self):
        from dagster import Definitions

        table, state = self.lane_asset("x_collect")
        repository = Definitions(assets=[table]).get_repository_def()
        failed = self.launch(table, "x_collect")
        with mock.patch.object(self.alerts.data_status, "write") as write:
            cursor = self.tick(repository, self.tick(repository))
            [step] = write.call_args.args[0]["steps"]
            self.assertEqual((step["lane"], step["state"]), ("x_collect", "failed"))
            state["fails"] = False
            self.launch(table, "x_collect")
            cursor = self.tick(repository, cursor)
            self.assertEqual(write.call_args.args[0]["steps"], [])
            write.side_effect = OSError("no database")
            state["fails"] = True
            again = self.launch(table, "x_collect")
            self.tick(repository, cursor)
        self.assertNotIn(failed.run_id, " ".join(self.texts()))
        self.assertIn(again.run_id, self.texts()[-1])

    def test_a_data_status_not_written_for_a_while_is_one_incident_and_written_again_ends_it(self):
        from dagster import Definitions

        repository = Definitions(assets=[]).get_repository_def()
        cursor, minute = self.tick(repository), 60.0
        with mock.patch.object(self.alerts.data_status, "write", side_effect=OSError("no database")) as write, \
                mock.patch.object(self.alerts, "get_current_timestamp") as clock:
            for at in range(1, 40):
                clock.return_value = 1_800_000_000.0 + at * minute
                if at == 30:
                    write.side_effect = None
                cursor = self.tick(repository, cursor)
                self.assertEqual(len(self.topic.messages), 0 if at < 16 else 1 if at < 30 else 2, at)
        failed, written = self.texts()
        self.assertIn("실패: 자료 상태 적기", failed)
        self.assertIn("OSError", failed)
        self.assertNotIn("no database", failed)
        self.assertIn("정상: 자료 상태 적기", written)

    def test_a_lane_a_rollback_holds_is_paused_on_the_screen_with_its_reason_and_no_alarm_quotes_it(self):
        from dagster import Definitions, MaterializeResult, asset, materialize

        @asset(key=["collect", "x_bake"])
        def bake():
            return MaterializeResult(metadata={self.alerts.by_pnu_rollback.ROLLED_BACK: "a typed reason"})

        materialize([bake], instance=self.instance, tags={self.alerts.collect_lane.LANE_TAG: "x_bake"})
        repository = Definitions(assets=[bake]).get_repository_def()
        with mock.patch.object(self.alerts.data_status, "write") as write:
            self.tick(repository, self.tick(repository))
        [step] = write.call_args.args[0]["steps"]
        self.assertEqual((step["lane"], step["state"], step["why"]), ("x_bake", "paused", "a typed reason"))
        self.assertEqual(self.texts(), [])

    def test_the_screen_s_dates_are_the_last_delivery_read_s_and_none_before_it(self):
        from dagster import Definitions, MaterializeResult, asset, materialize

        slug, newest = self.alerts.data_status.endpoints()[0]["bronze"]["source_slug"], {"newest_at": "2099-01-02T00:00:00Z", "as_of": "2099-01-01"}

        @asset(key=self.alerts.source_delivery.ASSET)
        def read():
            return MaterializeResult(metadata={"summary": {"newest": {slug: newest}}})

        repository = Definitions(assets=[read]).get_repository_def()
        with mock.patch.object(self.alerts.data_status, "write") as write:
            cursor = self.tick(repository, self.tick(repository))
            self.assertNotIn("newest_at", write.call_args.args[0]["sources"][slug])
            materialize([read], instance=self.instance)
            self.tick(repository, cursor)
        self.assertLessEqual(newest.items(), write.call_args.args[0]["sources"][slug].items())

    def test_a_tick_past_its_budget_saves_where_it_got_to_and_sends_nothing_twice(self):
        # W136 2026-12-11 07:49Z: ticks past the daemon's 60 s published the dead window's backlog from a cursor they
        # never saved, so the next tick sent it again.
        from dagster import Definitions

        one, _ = self.lane_asset("x_collect")
        two, _ = self.lane_asset("y_collect")
        repository = Definitions(assets=[one, two]).get_repository_def()
        cursor = self.tick(repository)
        first = self.launch(one, "x_collect")
        second = self.launch(two, "y_collect")
        budget = self.alerts.TICK_BUDGET.total_seconds()
        # The tick's start, the first change inside the budget, then everything past it.
        with mock.patch.object(self.alerts, "get_current_timestamp", side_effect=[0.0, 0.0] + [budget] * 20):
            cursor = self.tick(repository, cursor)
        self.assertEqual(len(self.topic.messages), 1, "the second change waits for the next tick")
        cursor = self.tick(repository, cursor)
        self.tick(repository, cursor)
        sent = self.texts()
        self.assertEqual(len(sent), 2, sent)
        self.assertIn(first.run_id, sent[0])
        self.assertIn(second.run_id, sent[1])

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
        self.assertIn("정상: ", recovered)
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
        self.assertIn("정상: ", self.texts()[1])

    def test_a_load_a_rule_stopped_is_an_incident_at_once(self):
        from dagster import Definitions

        table, _ = self.lane_asset("x_load", stop=True)
        repository = Definitions(assets=[table]).get_repository_def()
        cursor = self.tick(repository)
        self.launch(table, "x_load")
        self.tick(repository, cursor)
        [text] = self.texts()
        self.assertIn("not asked again", text)

    def test_a_run_its_source_refused_is_told_apart_from_any_other_failure(self):
        from dagster import Definitions

        table, _ = self.lane_asset("x_collect")
        repository = Definitions(assets=[table]).get_repository_def()
        cursor = self.tick(repository)
        self.launch(table, "x_collect", **{self.alerts.collect_lane.BLOCKED_TAG: "true"})
        self.tick(repository, cursor)
        [text] = self.texts()
        self.assertIn("막힘: x_collect", text)
        self.assertIn("the source refused the collector", text)
        self.assertNotIn("실패", text)

    def test_a_load_of_the_approved_plan_is_an_incident_at_once(self):
        # The plan asks for it once (approved_rebuilds), so no waiting tick starts it again.
        from dagster import Definitions

        table, _ = self.lane_asset("x_load")
        repository = Definitions(assets=[table]).get_repository_def()
        cursor = self.tick(repository)
        self.launch(table, "x_load", **{self.alerts.collect_lane.PLAN_TAG: "x_load@0"})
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

    def test_a_run_of_no_lane_ends_its_incident_once_other_runs_made_its_assets(self):
        from dagster import Definitions, materialize

        (one, first), (two, second) = self.lane_asset("x_one"), self.lane_asset("x_two")
        both = Definitions(assets=[one, two]).get_repository_def()
        cursor = self.tick(both)
        materialize([one, two], instance=self.instance, raise_on_error=False)
        cursor = self.tick(both, cursor)
        self.assertIn("lane `x_one +1`", self.texts()[0])
        first["fails"] = second["fails"] = False
        self.launch(one, "x_collect")
        cursor = self.tick(both, cursor)
        self.assertEqual(len(self.topic.messages), 1, "one of the two is still not made")
        self.tick(Definitions(assets=[one]).get_repository_def(), cursor)
        self.assertEqual(len(self.topic.messages), 1, "judged when a run succeeds, not every minute")
        self.launch(two, "x_load")
        cursor = self.tick(both, cursor)
        self.assertEqual(len(self.topic.messages), 2)
        self.assertIn("lane `x_one +1`", self.texts()[1])
        self.assertIn("정상: ", self.texts()[1])

    def test_a_run_of_no_lane_ends_its_incident_once_its_assets_are_no_longer_defined(self):
        from dagster import Definitions, materialize

        (gone, _), (left, state) = self.lane_asset("x_gone"), self.lane_asset("x_left")
        cursor = self.tick(Definitions(assets=[gone, left]).get_repository_def())
        materialize([gone], instance=self.instance, raise_on_error=False)
        cursor = self.tick(Definitions(assets=[gone, left]).get_repository_def(), cursor)
        state["fails"] = False
        self.launch(left, "x_load")
        self.tick(Definitions(assets=[left]).get_repository_def(), cursor)
        self.assertEqual(len(self.topic.messages), 2)
        self.assertIn("lane `x_gone`", self.texts()[1])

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
        self.assertIn("정상: ", self.texts()[-1])

    def test_a_lane_stale_because_of_the_pause_is_sent_only_when_the_pause_ends_and_it_is_stale_still(self):
        from dagster import AssetKey, Definitions
        from dagster._core.definitions.freshness import FreshnessState

        table, state = self.lane_asset("x_load")
        state["fails"] = False
        repository = Definitions(assets=[table]).get_repository_def()
        self.launch(table, "x_load")
        cursor = self.tick(repository)
        self.change(AssetKey("x_load"), FreshnessState.FAIL, FreshnessState.PASS, 5.0)
        for began, sent in ((1.0, 0), (9.0, 1)):  # stale since 5: under a pause of 1, before one of 9
            with mock.patch.object(self.alerts.data_status, "pause", return_value=(began, "")):
                self.tick(repository, cursor)
            self.assertEqual(len(self.topic.messages), sent)
        self.topic.messages.clear()
        with mock.patch.object(self.alerts.data_status, "pause", return_value=(1.0, "")):
            cursor = self.tick(repository, cursor)
        for _ in range(2):  # the pause ended: sent once
            cursor = self.tick(repository, cursor)
        [text] = self.texts()
        self.assertIn("x_load", text)

    def test_a_lane_stopped_by_its_own_contract_has_no_open_incident_and_is_judged_anew_when_it_starts(self):
        _, cursor, _ = self.late_lane()
        repository = self.repository
        stopped = {**CONTRACT, "collect": {**CONTRACT["collect"], "lanes": {
            **CONTRACT["collect"]["lanes"], "x_collect": {**CONTRACT["collect"]["lanes"]["x_collect"], "paused": True}}}}
        with mock.patch.object(self.alerts.collect_lane, "contract", return_value=stopped):
            for _ in range(2):
                cursor = self.tick(repository, cursor)
                self.assertEqual(json.loads(cursor)["open"], {})
        self.assertEqual(len(self.topic.messages), 1, "the contract says it, no message does")
        for _ in range(2):
            cursor = self.tick(repository, cursor)
        self.assertEqual(len(self.topic.messages), 2, "late still: told once")

    def test_a_late_asset_fresh_again_ends_its_incident_whatever_made_it(self):
        from dagster import AssetKey, materialize
        from dagster._core.definitions.freshness import FreshnessState

        _, cursor, _ = self.late_lane()
        materialize([self.table], instance=self.instance)
        self.change(AssetKey(["collect", "x_collect"]), FreshnessState.PASS, FreshnessState.FAIL, 2.0)
        cursor = self.tick(self.repository, cursor)
        self.assertEqual(json.loads(cursor)["open"], {})
        self.assertIn("lane `x_collect`", self.texts()[-1])

    def nothing_open_without(self, cursor):
        """Whether code that defines another asset alone leaves nothing open, once a run of it succeeded."""
        from dagster import Definitions

        other, state = self.lane_asset("x_left")
        state["fails"] = False
        self.launch(other, "x_load")
        cursor = json.loads(self.tick(Definitions(assets=[other]).get_repository_def(), cursor))
        self.assertEqual((cursor["open"], cursor["check_failed"]), ({}, {}))

    def test_a_late_asset_no_longer_defined_has_no_open_incident(self):
        self.nothing_open_without(self.late_lane()[1])

    def test_a_failed_check_no_longer_defined_has_no_open_incident(self):
        check = sorted(self.alerts.findings.CHECKS)[0]
        state, cursor, run_and_tick = self.late_lane([check])
        cursor = json.dumps({**json.loads(cursor), "open": {}})
        state["bad"] = {check}
        cursor, _, _ = run_and_tick(cursor)
        self.assertIn("check:", json.dumps(json.loads(cursor)["open"]))
        self.nothing_open_without(cursor)

    def test_a_failed_job_no_longer_defined_has_no_open_incident(self):
        from dagster import Definitions, job, op

        @op
        def fails():
            raise RuntimeError("no")

        @job
        def moved_once():
            fails()

        other, state = self.lane_asset("x_right")
        state["fails"] = False
        both = Definitions(assets=[other], jobs=[moved_once]).get_repository_def()
        cursor = self.tick(both)
        moved_once.execute_in_process(instance=self.instance, raise_on_error=False)
        cursor = self.tick(both, cursor)
        self.launch(other, "x_load")
        cursor = self.tick(both, cursor)
        self.assertEqual(list(json.loads(cursor)["open"]), ["moved_once"], "defined still")
        self.nothing_open_without(cursor)

    def late_lane(self, checks=()):
        """A lane whose asset is late (its incident open) and says `state["says"]` when it fails, or fails the `checks` in
        `state["bad"]`."""
        from dagster import AssetCheckResult, AssetCheckSpec, AssetKey, Definitions, MaterializeResult, asset
        from dagster._core.definitions.freshness import FreshnessState

        key, state = AssetKey(["collect", "x_collect"]), {"says": None, "bad": set()}

        @asset(key=key, check_specs=[AssetCheckSpec(name, asset=key) for name in checks])
        def table():
            if state["says"]:
                raise RuntimeError(state["says"])
            yield MaterializeResult()
            yield from (AssetCheckResult(check_name=name, passed=name not in state["bad"]) for name in checks)

        self.table = table
        repository = self.repository = Definitions(assets=[table]).get_repository_def()
        self.launch(table, "x_collect")
        cursor = self.tick(repository)
        self.change(key, FreshnessState.FAIL, FreshnessState.PASS, 1.0)
        cursor = self.tick(repository, cursor)
        self.assertEqual(len(self.topic.messages), 1)

        def run_and_tick(cursor, **tags):
            run, before = self.launch(table, "x_collect", **tags), len(self.topic.messages)
            return self.tick(repository, cursor), run.run_id, self.texts()[before:]

        return state, cursor, run_and_tick

    def test_an_open_incident_buries_no_failure_of_another_cause(self):
        state, cursor, run_and_tick = self.late_lane()
        state["says"] = "file 11 of run 0a1b did not land"
        cursor, run, sent = run_and_tick(cursor)
        self.assertEqual(len(sent), 1, "late is no failure")
        self.assertIn(run, sent[0])
        self.assertNotIn("did not land", sent[0])
        state["says"] = "file 12 of run 9f8e did not land"
        cursor, _, sent = run_and_tick(cursor)
        self.assertEqual(sent, [], "the same cause with other numbers is told once")
        state["says"] = "the catalog refused the token"
        cursor, run, sent = run_and_tick(cursor)
        self.assertEqual(len(sent), 1)
        self.assertIn(run, sent[0])
        state["says"] = "file 13 of run 77aa did not land"
        cursor, _, sent = run_and_tick(cursor)
        self.assertEqual(sent, [], "a cause told in this incident is told once")
        state["says"] = None
        cursor, _, sent = run_and_tick(cursor)
        self.assertEqual(len(sent), 1)
        self.assertIn("정상: ", sent[0])
        state["says"] = "file 14 of run 88bb did not land"
        self.assertEqual(len(run_and_tick(cursor)[2]), 1, "a new incident tells it again")

    def test_a_run_a_person_launched_tells_every_failure_and_no_success(self):
        state, cursor, run_and_tick = self.late_lane()
        by_hand = {self.alerts.collect_lane.LAUNCHED_BY["key"]: self.alerts.collect_lane.LAUNCHED_BY["value"]}
        state["says"] = "the same answer"
        for _ in range(2):
            cursor, run, sent = run_and_tick(cursor, **by_hand)
            self.assertEqual(len(sent), 1)
            self.assertIn(run, sent[0])
            self.assertIn("started by hand", sent[0])
        cursor, _, sent = run_and_tick(cursor, **by_hand, **{self.alerts.WILL_RETRY_TAG: "true"})
        self.assertEqual(sent, [], "the retry says how it ended")
        state["says"] = None
        cursor, _, sent = run_and_tick(cursor, **by_hand)
        self.assertEqual(len(sent), 1, "it ends the incident")
        self.assertEqual(run_and_tick(cursor, **by_hand)[2], [])

    def test_an_open_incident_buries_no_check_that_newly_fails(self):
        one, two = sorted(self.alerts.findings.CHECKS)[:2]
        state, cursor, run_and_tick = self.late_lane([one, two])
        state["bad"] = {one}
        cursor, _, sent = run_and_tick(cursor)
        self.assertIn(f"check `{one}`", sent[-1])
        state["bad"] = {one, two}
        cursor, _, sent = run_and_tick(cursor)
        self.assertEqual(len(sent), 1, "the one that failed already is quiet")
        self.assertIn(f"check `{two}`", sent[0])
        self.assertEqual(run_and_tick(cursor)[2], [])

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
            self.assertIn("늦음: ", text)
            self.assertIn("lane `x_load` · asset `x_load`", text)
            cursor = self.tick(repository, cursor)
            self.launch(table, "x_load")
            cursor = self.tick(repository, cursor)
        self.assertEqual(len(self.topic.messages), 1, "sent once; a run's success does not end it, catching up does")
        with freeze_time(start + 26 * hour):
            self.tick(repository, cursor)
        self.assertIn("정상: ", self.texts()[-1])
        self.assertIn("caught up with its inputs", self.texts()[-1])

    def test_the_loads_are_judged_with_no_read_of_each_one(self):
        # One read an asset, a parent and a run took over the tick's 60 s: every hour's judgement failed (2026-12-23).
        from dagster import DagsterInstance, Definitions, MaterializeResult, asset

        @asset(name="x_collect")
        def source():
            return MaterializeResult()

        def load(name):
            @asset(name=name, deps=[source])
            def table():
                return MaterializeResult()
            return table

        made, never = load("x_load"), load("y_load")
        self.launch(source, "x_collect")
        self.launch(made, "x_load")
        self.launch(source, "x_collect")
        lanes = {**CONTRACT, "collect": {"lanes": {name: {"started_by": "inputs"} for name in ("x_load", "y_load")}}}
        graph = Definitions(assets=[source, made, never]).get_repository_def().asset_graph
        with mock.patch.object(self.alerts.collect_lane, "contract", return_value=lanes), \
                mock.patch.object(DagsterInstance, "fetch_materializations", side_effect=AssertionError), \
                mock.patch.object(DagsterInstance, "get_latest_materialization_event", side_effect=AssertionError), \
                mock.patch.object(DagsterInstance, "get_run_by_id", side_effect=AssertionError):
            behind = self.alerts.behind_loads(self.instance, graph)
            self.assertEqual({shown: name for shown, (name, _, _) in behind.items()}, {"x_load": "x_load", "y_load": "y_load"})
            lanes["dagster"] = {"automation": {"paused": True}}
            self.assertEqual(self.alerts.behind_loads(self.instance, graph), {}, "every data lane is stopped on purpose")

    def test_a_load_is_behind_a_new_or_changed_file_of_an_input_of_any_number_of_files(self):
        # Dagster's stale status leaves an input of 100 partitions or more out: the load read fresh whatever landed.
        from dagster import AssetMaterialization, AssetSpec, Definitions, DynamicPartitionsDefinition, MaterializeResult, asset

        lanes = {**CONTRACT, "collect": {"lanes": {"x_load": {"started_by": "inputs"}}}}
        for count in (99, 100, 101):
            parts = DynamicPartitionsDefinition(name=f"files_{count}")
            source = AssetSpec(f"files_{count}", partitions_def=parts)

            @asset(name=f"table_{count}", deps=[source])
            def table():
                return MaterializeResult()

            def land(file, version, parts=parts, source=source):
                self.instance.add_dynamic_partitions(parts.name, [file])
                self.instance.report_runless_asset_event(AssetMaterialization(
                    source.key, partition=file, tags={"dagster/data_version": version}))

            graph = Definitions(assets=[source, table]).get_repository_def().asset_graph

            def behind(graph=graph):
                with mock.patch.object(self.alerts.collect_lane, "contract", return_value=lanes):
                    return {lane for lane, *_ in self.alerts.behind_loads(self.instance, graph).values()}

            for file in range(count):
                land(f"F{file:03}", "a")
            with self.subTest(files=count):
                self.launch(table, "x_load")
                self.assertEqual(behind(), set())
                land("F000", "a")
                self.assertEqual(behind(), set(), "the same bytes received again")
                land("F000", "b")
                self.assertEqual(behind(), {"x_load"}, "a file changed")
                self.launch(table, "x_load")
                self.assertEqual(behind(), set())
                land("new", "a")
                self.assertEqual(behind(), {"x_load"}, "a file added")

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
            self.assertIn("늦음: ", text)
            self.assertIn("lane `x_load` · asset `x_load`", text)
            self.launch(table, "x_load")
        with freeze_time(start + 27 * hour):
            self.tick(repository, cursor)
        self.assertIn("caught up with its inputs", self.texts()[-1])

    def test_a_paused_load_never_made_is_stopped_on_purpose_and_no_incident(self):
        from dagster import Definitions, MaterializeResult, asset
        from dagster._core.test_utils import freeze_time

        @asset(name="x_collect")
        def source():
            return MaterializeResult()

        @asset(name="x_load", deps=[source])
        def table():
            return MaterializeResult()

        paused = {**CONTRACT, "collect": {**CONTRACT["collect"], "lanes": {**CONTRACT["collect"]["lanes"],
                                                              "x_load": {**CONTRACT["collect"]["lanes"]["x_load"], "paused": True}}}}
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

    def test_a_run_that_waited_or_was_held_settles_nothing(self):
        # A versions build held for an input's current table not built yet read nothing under its
        # code version, as one that waited: the owner's approval gate (code_change.held) still sees the code unsettled.
        from types import SimpleNamespace

        def record(outcome):
            return SimpleNamespace(partition_key=None, asset_materialization=SimpleNamespace(
                metadata={"outcome": SimpleNamespace(value=outcome)}))

        newest_first = [record(self.alerts.collect_lane.HELD), record(self.alerts.collect_lane.WAITING), record("changed")]
        instance = SimpleNamespace(fetch_materializations=lambda key, limit, cursor: SimpleNamespace(
            records=newest_first, has_more=False, cursor=None))
        self.assertIs(self.alerts.settled(instance, "x_load"), newest_first[2])

    def test_a_load_that_keeps_waiting_for_a_day_is_behind_until_a_run_settles_it(self):
        self.reads_nothing_for_a_day(self.alerts.collect_lane.WAITING)

    def test_a_load_held_for_a_current_table_for_a_day_is_behind_until_a_run_settles_it(self):
        self.reads_nothing_for_a_day(self.alerts.collect_lane.HELD)

    def test_a_load_that_leaves_an_edition_out_for_a_day_is_behind_and_its_alarm_names_it(self):
        # Its runs go on and settle what they load, so the day counts from the first that left the edition out.
        self.reads_nothing_for_a_day("changed", left_out="20990301 regions=97")
        self.assertIn("left out: 20990301 regions=97", self.texts()[0])

    def reads_nothing_for_a_day(self, outcome, **said):
        from dagster import DataVersion, Definitions, MaterializeResult, asset
        from dagster._core.test_utils import freeze_time

        waits = {"value": False}

        @asset(name="x_collect")
        def source():
            return MaterializeResult(data_version=DataVersion("1"))

        @asset(name="x_load", deps=[source])
        def table():
            # A run that waits materializes at its unchanged data version (definitions.collector, W129 #2279).
            return MaterializeResult(data_version=DataVersion("loaded"),
                                     metadata={"outcome": outcome, **said} if waits["value"] else {"outcome": "changed"})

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
            self.assertIn("늦음: ", text)
            self.assertIn("lane `x_load` · asset `x_load`", text)
            self.assertNotIn("a rollback holds it", text)
        waits["value"] = False
        with freeze_time(start + 26 * hour):
            self.launch(table, "x_load")
            self.tick(repository, cursor)
        self.assertIn("정상: ", self.texts()[-1])

    def test_a_lane_a_rollback_holds_is_behind_and_its_alarm_says_so_but_not_what_a_person_typed(self):
        from types import SimpleNamespace

        def entry(**metadata):
            return SimpleNamespace(asset_materialization=SimpleNamespace(
                metadata={name: SimpleNamespace(value=value) for name, value in metadata.items()}))

        held = self.alerts.collect_lane.HELD
        self.assertTrue(self.alerts.waited(entry(outcome=held, rolled_back="held since a day (typed reason)")))
        with mock.patch.object(self.alerts, "behind_loads", return_value={"x": ("x_load", 0.0, self.alerts.ROLLBACK_HOLDS)}):
            self.alerts.judge_behind(self.instance, None, {"open": {}, "behind": {"x": 0.0}}, 1_800_000_000.0)
        [text] = self.texts()
        self.assertIn("a rollback holds it", text)
        self.assertNotIn("typed reason", text)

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
        self.assertIn("정상: ", self.texts()[-1])
        self.assertIn("`x_collect_automation`", self.texts()[-1])

    def test_a_file_that_joins_the_held_ones_is_sent_though_the_lane_already_fails(self):
        from dagster import AssetKey, AssetSpec, Definitions, MaterializeResult, multi_asset

        findings, key = self.alerts.findings, AssetKey(["iceberg", "silver", "x"])
        held = {}

        @multi_asset(specs=[AssetSpec(key)], check_specs=findings.load_specs(key, findings.LOAD_COMMANDS[0]))
        def load():
            yield MaterializeResult(asset_key=key)
            yield from findings.load_results(key, {findings.SUMMARY_KEY: {"to_see": dict(held), "late": {}}})

        repository = Definitions(assets=[load]).get_repository_def()

        def run_and_tick(cursor):
            self.launch(load, "x_silver")
            before = len(self.topic.messages)
            cursor = self.tick(repository, cursor)
            return cursor, self.texts()[before:]

        cursor, sent = run_and_tick(self.tick(repository))
        self.assertEqual(sent, [])
        held["railway_station"] = ["not loaded"]
        cursor, sent = run_and_tick(cursor)
        self.assertIn("`railway_station`", sent[-1])
        cursor, sent = run_and_tick(cursor)
        self.assertEqual(sent, [], "the same file held again is not news")
        held["port"] = ["not loaded"]
        cursor, sent = run_and_tick(cursor)
        self.assertEqual(len(sent), 1)
        self.assertIn("`port`", sent[0])
        self.assertNotIn("`railway_station`", sent[0])
        held.clear()
        cursor, sent = run_and_tick(cursor)
        self.assertIn("정상: ", sent[-1])

    def test_a_service_left_behind_its_gold_is_its_lanes_incident_until_a_run_serves_the_gold_head(self):
        from dagster import AssetKey, AssetSpec, Definitions, MaterializeResult, multi_asset

        findings, key = self.alerts.findings, AssetKey(["collect", "x_bake"])
        # A held first 시도 and a held verified 시도: a bare asset that reports a check of none fails its run (a lane's
        # in_selection reports such a check unjudged).
        found = {"gold_snapshot": "900", "served_snapshot": "900", "heads_warmed": 0, "heads_unwarmed": 0,
                 "first_sido": {"held": True}, "served_vs_gold": {"held": True}}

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
        self.assertIn("실패: ", text)
        self.assertIn("lane `x_bake` · check `served_current`", text)
        self.launch(lane, "x_bake")
        cursor = self.tick(repository, cursor)
        self.assertEqual(len(self.topic.messages), 1, "one incident per lane; its run's success does not end it")
        found["served_snapshot"] = "901"
        self.launch(lane, "x_bake")
        self.tick(repository, cursor)
        self.assertIn("정상: ", self.texts()[-1])
        self.assertIn("check `served_current` passed", self.texts()[-1])

    def test_a_failing_check_is_sent_once_until_it_passes_and_a_blocking_or_unjudged_one_is_not(self):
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
        verdicts["newly_stale"] = (False, {"newly_stale": 3})
        materialize([fold], instance=self.instance)
        cursor = tick(cursor)
        self.assertEqual(len(self.topic.messages), 1, "a check still failing on its next run is the same incident")
        verdicts["newly_stale"] = (True, {"newly_stale": 0})
        materialize([fold], instance=self.instance)
        cursor = tick(cursor)
        self.assertEqual(len(self.topic.messages), 2)
        self.assertIn("passed again", self.topic.messages[-1][1]["content"]["title"])
        materialize([fold], instance=self.instance)
        tick(cursor)
        self.assertEqual(len(self.topic.messages), 2, "a check that keeps passing sends nothing")

    def test_a_failing_check_that_names_another_thing_is_sent_again(self):
        from dagster import (AssetCheckResult, AssetCheckSpec, Definitions, MaterializeResult, asset,
                             build_sensor_context, materialize)

        named = []

        @asset(check_specs=[AssetCheckSpec("delivered", asset="relay")])
        def relay():
            yield MaterializeResult()
            yield AssetCheckResult(check_name="delivered", passed=not named,
                                   metadata={self.alerts.NAMES: ", ".join(named) or "none"})

        repository = Definitions(assets=[relay], sensors=[self.alerts.alarm_on_check_failure]).get_repository_def()
        cursor, sent = None, []
        for names in (["a"], ["a"], ["a", "b"], ["b"], [], ["a"]):
            named[:] = names
            materialize([relay], instance=self.instance)
            context = build_sensor_context(instance=self.instance, cursor=cursor, repository_def=repository)
            self.alerts.alarm_on_check_failure(context)
            cursor = context.cursor
            sent.append([message["content"]["description"] for _, message in self.topic.messages])
            self.topic.messages.clear()
        self.assertEqual([len(each) for each in sent], [1, 0, 1, 0, 1, 1])
        self.assertIn("`b`", sent[2][0])
        self.assertNotIn("`a`", sent[2][0])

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
        self.assertEqual([(passed, set(metadata)) for _, passed, metadata, _ in alone], [(False, set()), (True, {"rows"})])

    def test_a_tick_that_failed_does_not_make_the_next_minutes_judge_behind_again(self):
        # W136 2026-12-11: a failed tick saves no cursor; the hour's judgement is due only in its first minutes.
        from dagster import Definitions

        repository = Definitions(assets=[]).get_repository_def()
        hour = 1_800_000_000.0
        state = {"open": {}}
        with mock.patch.object(self.alerts, "behind_loads", return_value={}) as judged:
            for at in (hour + 4 * 60, hour + 30 * 60):
                self.alerts.judge_behind(self.instance, repository.asset_graph, dict(state), at)
            self.assertEqual(judged.call_count, 0, "past the hour's first minutes, an unsaved cursor judges nothing")
            self.alerts.judge_behind(self.instance, repository.asset_graph, dict(state), hour + 60)
            self.assertEqual(judged.call_count, 1)
            saved = {"open": {}, "behind_read": hour + 60}
            self.alerts.judge_behind(self.instance, repository.asset_graph, saved, hour + 120)
            self.assertEqual(judged.call_count, 1, "a saved hour is judged once")

    def test_the_location_loads_the_two_sensors(self):
        names = {sensor.name for sensor in self.alerts.definitions().sensors}
        self.assertEqual(names, {"alarm_on_lane_incidents", "alarm_on_check_failure"})


if __name__ == "__main__":
    unittest.main()
