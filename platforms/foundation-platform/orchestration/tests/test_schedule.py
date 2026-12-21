"""When a run that keeps time starts (schedule.py): declared once, how often and where a source has a reason, a window;
the minute is the declaration's own digest, and no contract holds a time a person picked."""

import json
import pathlib
import re
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

from foundation_dagster import collect_lane, schedule  # noqa: E402

PLATFORM = collect_lane.PLATFORM_ROOT
CRON = re.compile(r"^[0-9*/,-]+( [0-9*/,-]+){4}$")


def values(document, path=""):
    """(JSON pointer, value) of every string in `document`."""
    if isinstance(document, dict):
        for key, value in document.items():
            yield from values(value, f"{path}/{key}")
    elif isinstance(document, list):
        for index, value in enumerate(document):
            yield from values(value, f"{path}/{index}")
    elif isinstance(document, str):
        yield path, document


def declarations(document):
    """Every schedule declaration (a mapping with `every`) in `document`."""
    if isinstance(document, dict):
        if "every" in document:
            yield document
        else:
            for value in document.values():
                yield from declarations(value)
    elif isinstance(document, list):
        for value in document:
            yield from declarations(value)


class Placing(unittest.TestCase):
    def test_how_often_is_a_day_an_hour_or_a_part_of_one(self):
        self.assertEqual([schedule.every_minutes(each) for each in ("day", "hour", "6 hours", "15 minutes")],
                         [1440, 60, 360, 15])
        for refused in ("week", "7 minutes", "5 hours", "0 hours", "two hours"):
            with self.assertRaises(ValueError, msg=refused):
                schedule.every_minutes(refused)

    def test_the_minute_is_the_name_s_own_and_inside_its_window(self):
        daily = schedule.placed("a/b", {"every": "day"}, None)
        self.assertEqual(daily, schedule.placed("a/b", {"every": "day"}, None), "the same name, the same minute")
        self.assertNotEqual(daily, schedule.placed("a/c", {"every": "day"}, None), "another name spreads elsewhere")
        for name in (f"lane_{n}" for n in range(200)):
            cron, timezone = schedule.placed(name, {"every": "day", "window": {"from": 23, "hours": 2,
                                                                               "timezone": "Asia/Seoul"}}, None)
            minute, hour, *_ = cron.split()
            self.assertIn(int(hour), (23, 0), name)
            self.assertTrue(0 <= int(minute) < 60 and timezone == "Asia/Seoul", name)
            hourly, _ = schedule.placed(name, {"every": "6 hours"}, None)
            minute, hours, *_ = hourly.split()
            self.assertRegex(hours, r"^[0-5]-23/6$")
            quarter, _ = schedule.placed(name, {"every": "15 minutes"}, None)
            self.assertRegex(quarter, r"^([0-9]|1[0-4])-59/15 \* \* \* \*$")

    def test_a_window_may_start_at_a_contract_s_hour_and_a_table_s_day_is_its_own(self):
        cron, _ = schedule.placed("x", {"every": "day", "window": {"from_hour_of": "h", "hours": 1, "timezone": "UTC"}},
                                  {"h": 17}.get)
        self.assertEqual(cron.split()[1], "17")
        day = {"cron": "0 0 * * *", "timezone": "Asia/Seoul"}
        self.assertEqual(schedule.placed("x", {"every": "day", "at": "d"}, {"d": day}.get), ("0 0 * * *", "Asia/Seoul"))
        for window in ({"from": 24, "hours": 1, "timezone": "UTC"}, {"from": 3, "hours": 0, "timezone": "UTC"}):
            with self.assertRaises(ValueError):
                schedule.placed("x", {"every": "day", "window": window}, None)
        with self.assertRaises(ValueError, msg="a window is for a daily start"):
            schedule.placed("x", {"every": "hour", "window": {"from": 3, "hours": 1, "timezone": "UTC"}}, None)


class TheContracts(unittest.TestCase):
    def test_no_contract_holds_a_time_a_person_picked(self):
        """Every time is placed from a declaration of the platform contract; the one cron left is a table contract's
        own day (generated from the Rust COMPUTED_DAY_CRON), which a declaration names with `at`."""
        platform = json.loads((PLATFORM / "config/aws-platform.contract.json").read_text(encoding="utf-8"))
        named = {declared["at"] for declared in declarations(platform) if "at" in declared}
        found = []
        for path in sorted(PLATFORM.glob("config/*.json")) + sorted(PLATFORM.glob("contracts/**/*.json")) + sorted(
                PLATFORM.glob("datasets/**/*.json")):
            document = json.loads(path.read_text(encoding="utf-8"))
            for pointer, value in values(document):
                if CRON.match(value.strip()):
                    found.append(f"{path.relative_to(PLATFORM).as_posix()}#{pointer.rsplit('/', 1)[0]}")
        allowed = {f"contracts/lakehouse/{each}" if not each.startswith("@") else each[1:] for each in named}
        self.assertEqual(sorted(set(found) - allowed), [])
        self.assertTrue(named, "the computed table's day is named")

    def test_every_declaration_is_placed_and_every_collector_has_one(self):
        platform = collect_lane.contract()
        placed = list(declarations(platform))
        self.assertGreaterEqual(len(placed), 30)
        for declared in placed:
            self.assertTrue(CRON.match(declared["cron"]), declared)
        for job_id, lane in platform["collect"]["lanes"].items():
            if not collect_lane.started_by_inputs(lane) and lane.get("started_by") != collect_lane.HAND:
                self.assertIn("every", lane.get("beat", {}), job_id)
            if "window" in lane.get("beat", {}):
                self.assertTrue(lane["beat"].get("reason"), f"{job_id}: a window says why")

    def test_the_lanes_of_one_site_share_its_pool(self):
        platform = collect_lane.contract()
        by_site = {}
        for job_id, lane in platform["collect"]["lanes"].items():
            if "site" in lane:
                by_site.setdefault(lane["site"], set()).add(collect_lane.pool(job_id, lane, platform))
        self.assertEqual(by_site, {"industryland.or.kr": {"site/industryland.or.kr"}, "hub.go.kr": {"site/hub.go.kr"}})


if __name__ == "__main__":
    unittest.main()
