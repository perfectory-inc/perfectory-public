"""What the console says of each source's data (orchestration/foundation_dagster/data_status.py), from synthetic facts."""

import copy
import json
import os
import re
import unittest
from unittest import mock

from foundation_dagster import collect_lane, data_status

DAY = 86_400
PAUSED = {"paused": True, "paused_from": "2026-12-19"}
BEFORE, AFTER = data_status.day("2026-12-18").timestamp(), data_status.day("2026-12-20").timestamp()
PLATFORM = {"dagster": {"automation": {"paused": False}}, "collect": {"lanes": {
    "x_collect": {"beat": {"every": "day"}, "write_prefixes": ["bronze/source=x__port/", "bronze/source=x__station/"]},
    "y_collect": {"beat": {"every": "day"}, "write_prefixes": ["bronze/source=y__case/"]},
    "x_load": {"started_by": "inputs", "read_prefixes": ["bronze/source=x__port/", "bronze/source=x__station/"]},
    "z_bake": {"started_by": "inputs"}}}}
CATALOG = [{"bronze": {"source_slug": slug}, "display_name_ko": slug, "expected_cadence": {"release": "daily"}}
           for slug in ("x__port", "x__station", "y__case")] + [
    {"bronze": {"source_slug": "x__api"}, "display_name_ko": "x__api", "collection_decision": {"reason_ko": "같은 파일이 있다."}}]


def facts(**changed):
    return {"failed": {}, "check_failed": {}, "named": {}, "stale": {}, "behind": {}, "unread": set(), "silent": set(), "held": {},
            "unowned": set(), "delivered": {}, **changed}


class WhatEachSourceSays(unittest.TestCase):
    def judged(self, automation=None, **changed):
        platform = copy.deepcopy(PLATFORM)
        platform["dagster"]["automation"] = automation or {"paused": False}
        answer = data_status.judge(facts(**changed), platform, CATALOG)
        return {slug: each["state"] for slug, each in answer["sources"].items()}, answer

    def test_every_source_has_one_state_and_one_nothing_collects_says_why(self):
        states, answer = self.judged()
        self.assertEqual(states, {"x__port": "ok", "x__station": "ok", "y__case": "ok", "x__api": "not_collected"})
        self.assertEqual(answer["sources"]["x__api"]["why"], "같은 파일이 있다.")

    def test_a_source_carries_what_the_ledger_was_last_read_to_hold_of_it(self):
        newest = {"newest_at": "2099-01-02T00:00:00Z", "as_of": None}
        sources = self.judged(delivered={"x__port": newest, "x__api": newest, "gone": newest})[1]["sources"]
        self.assertEqual({slug for slug, each in sources.items() if newest.items() <= each.items()}, {"x__port", "x__api"})
        self.assertNotIn("newest_at", sources["y__case"])

    def test_a_failure_shows_through_the_pause_and_the_rest_is_paused(self):
        states, answer = self.judged(PAUSED, failed={"y_collect": "r1"})
        self.assertEqual(states, {"x__port": "paused", "x__station": "paused", "y__case": "failed", "x__api": "not_collected"})
        self.assertEqual(answer["paused"], "받기는 돌고, 계산은 12월 19일부터 멈춰 두었습니다. "
                                           "계산을 다시 켤 날은 아직 정하지 않았습니다.")

    def test_only_what_builds_data_is_paused_with_it(self):
        kept = {"w_copy": {"started_by": "inputs", "management": True}, "x_collect": {"beat": {"every": "day"}},
                "v_copy": {"started_by": "inputs", "management": True, "paused": True},
                "y_collect": {"beat": {"every": "day"}}, "x_load": {"started_by": "inputs"}}
        states = data_status.lane_states(facts(stale={"w_copy": AFTER, "x_collect": AFTER}), kept, (BEFORE, "멈춤"))
        self.assertEqual([states[name][0] for name in kept], ["late", "late", "paused", "ok", "paused"])

    def test_a_lane_stopped_by_its_own_contract_is_paused_whatever_it_last_did(self):
        states = data_status.lane_states(facts(failed={"x_collect": "r1"}, stale={"y_collect": AFTER}), {
            "x_collect": {"beat": {"every": "day"}, "paused": True}, "y_collect": {"beat": {"every": "day"}, "paused": True}}, None)
        self.assertEqual({state for state, _ in states.values()}, {"paused"})

    def test_only_a_load_late_since_the_pause_is_the_pause_s(self):
        self.assertEqual(self.judged(PAUSED, behind={"x_load": AFTER})[0]["x__port"], "paused")
        self.assertEqual(self.judged(PAUSED, behind={"x_load": BEFORE})[0]["x__station"], "late")
        self.assertEqual(self.judged(PAUSED, stale={"y_collect": AFTER})[0]["y__case"], "late")
        self.assertEqual(self.judged(stale={"x_collect": AFTER})[0]["x__port"], "late")
        self.assertEqual(self.judged(PAUSED, silent={"x__port"})[0]["x__port"], "late")

    def test_a_refused_file_is_its_own_source_s_failure_and_a_later_crash_is_all_of_theirs(self):
        named = {"failed": {"x_load": "r1"}, "check_failed": {"x_load:load_clean": "x_load"},
                 "named": {"x_load:load_clean": ["r1", ["station"]]}}
        states, answer = self.judged(**named)
        self.assertEqual((states["x__port"], states["x__station"]), ("ok", "failed"))
        self.assertEqual(answer["sources"]["x__station"]["why"], data_status.FILE_REFUSED)
        self.assertEqual(self.judged(**{**named, "failed": {"x_load": "r2"}})[0]["x__port"], "failed")

    def test_a_load_the_sensor_has_not_read_since_it_started_over_is_not_called_ok(self):
        states, _ = self.judged(unread={"x_load"})
        self.assertEqual((states["x__port"], states["y__case"]), ("unjudged", "ok"))

    def test_a_step_past_the_sources_is_listed_only_when_bad(self):
        self.assertEqual(self.judged()[1]["steps"], [])
        [step] = self.judged(failed={"z_bake": "r1"})[1]["steps"]
        self.assertEqual((step["lane"], step["state"]), ("z_bake", "failed"))

    def test_what_a_rule_holds_and_no_lane_makes_is_said_and_stops_nothing(self):
        states, answer = self.judged(unowned={"source_read/w_collect"}, stale={"w_collect": AFTER, "y_collect": AFTER})
        self.assertEqual(states["y__case"], "late")
        self.assertEqual([(step["lane"], step["state"], step["why"]) for step in answer["steps"]],
                         [("source_read/w_collect", "unjudged", data_status.NO_LANE)])

    def test_no_two_lanes_share_a_name_and_none_is_in_the_pipeline_s_own_words(self):
        named = {}
        for name, lane in collect_lane.contract()["collect"]["lanes"].items():
            if not data_status.slugs(lane, "write_prefixes"):  # a collector's is its source's, on the source's own line
                named.setdefault(data_status.title(name), []).append(name)
        self.assertEqual({title: names for title, names in named.items() if len(names) > 1}, {})
        self.assertEqual([title for title in named if re.search("[A-Za-z_]{2}|원장|스냅숏|서빙|판을 쌓는|묶음", title)], [])

    def test_a_lane_a_rollback_holds_is_paused_with_its_reason_and_not_late(self):
        states, answer = self.judged(held={"z_bake": "까닭"}, behind={"z_bake": BEFORE})
        self.assertEqual([(step["lane"], step["state"], step["why"]) for step in answer["steps"]], [("z_bake", "paused", "까닭")])
        self.assertEqual(states["x__port"], "ok")

    def test_the_contract_s_every_source_and_lane_judges(self):
        platform = collect_lane.contract()
        answer = data_status.judge(facts(), platform)
        self.assertEqual(set(answer["sources"]), {each["bronze"]["source_slug"] for each in data_status.endpoints()})
        self.assertEqual(data_status.title("legal_dong_code_changes"), next(
            each["display_name_ko"] for each in data_status.endpoints()
            if each["bronze"]["source_slug"] == "codegokr__legal_dong_code"))


class TheOneRow(unittest.TestCase):
    def test_a_tick_writes_when_it_judged_and_the_document_only_when_it_changed(self):
        ran = []

        class Cursor:
            rowcount = 1
            __enter__ = lambda self: self  # noqa: E731
            __exit__ = lambda self, *_: None  # noqa: E731

            def execute(self, statement, values=()):
                ran.append((statement.split()[0], values))

        class Connection(Cursor):
            cursor = lambda self: Cursor()  # noqa: E731
            close = lambda self: None  # noqa: E731

        state = {}
        data_status.write({"a": 1}, state, Connection)
        self.assertEqual((ran, state), ([], {}), "no database named: nothing")
        with mock.patch.dict(os.environ, {data_status.HOST: "db.example"}):
            for document in ({"a": 1}, {"a": 1}, {"a": 2}):
                data_status.write(document, state, Connection)
        self.assertEqual(ran, [("INSERT", (json.dumps({"a": 1}),)), ("UPDATE", ()), ("INSERT", (json.dumps({"a": 2}),))])


if __name__ == "__main__":
    unittest.main()
