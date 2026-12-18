"""The January run's preview (orchestration/dagster/aws/january_preview.py, coordinator 2026-12-19): the lanes approving
the code-changed ones starts, each one's runs in Dagster's order, and the sensors a change of names would move."""

from __future__ import annotations

import pathlib
import sys
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster" / "aws"))
import january_preview  # noqa: E402


def node(path, lane, *reads):
    return {"assetKey": {"path": path.split("/")}, "jobNames": [f"{lane}_job", "maintenance_job"],
            "dependencyKeys": [{"path": each.split("/")} for each in reads]}


# a (a load, code changed) -> b (a load, code changed) -> c (a load); d a collector whose code changed; e reads a but
# is a collector (its beat starts it, not a's change).
NODES = [node("iceberg/a", "a"), node("iceberg/b", "b", "iceberg/a"), node("iceberg/c", "c", "iceberg/b", "observed/x"),
         node("collect/d", "d"), node("collect/e", "e", "iceberg/a")]
LANES = {"a", "b", "c", "d", "e"}
LOADS = {"a", "b", "c"}


class ThePlan(unittest.TestCase):
    def test_the_lane_graph_is_read_from_the_assets_jobs_and_dependencies(self):
        self.assertEqual(january_preview.lane_graph(NODES, LANES), {"b": {"a"}, "c": {"b"}, "e": {"a"}})

    def test_a_downstream_candidate_runs_once_upstream_first_and_twice_when_both_start_together(self):
        upstream = january_preview.lane_graph(NODES, LANES)
        steps, hours = january_preview.plan({"a", "b", "d"}, upstream, LOADS, {"a": 2.0, "b": 1.0, "c": 1.0})
        # Upstream first: b waits for a, c for b. Together: b runs beside a and again after it, c after each b.
        self.assertEqual(steps, {"a": (0, 1, 1), "b": (1, 1, 2), "c": (2, 1, 2)})
        self.assertEqual(hours, (4.0, 4.0))

    def test_a_collector_s_code_change_starts_nothing_and_a_load_below_a_candidate_is_in_the_plan(self):
        upstream = january_preview.lane_graph(NODES, LANES)
        self.assertEqual(january_preview.downstream({"a"}, upstream, LOADS), {"b", "c"})
        steps, _ = january_preview.plan({"d"}, upstream, LOADS, {})
        self.assertEqual(steps, {})

    def test_a_lane_without_a_price_takes_no_time_and_still_counts_its_runs(self):
        upstream = {"b": {"a"}}
        steps, hours = january_preview.plan({"a"}, upstream, {"a", "b"}, {})
        self.assertEqual((steps, hours), ({"a": (0, 1, 1), "b": (1, 1, 1)}, (0.0, 0.0)))


class TheSensors(unittest.TestCase):
    def test_a_new_name_that_defaults_to_running_and_a_lost_name_are_shown(self):
        deployed = [{"kind": "sensor", "name": "a_sensor", "status": "STOPPED", "default": "STOPPED", "runs": True},
                    {"kind": "sensor", "name": "old_alerts", "status": "RUNNING", "default": "RUNNING", "runs": False}]
        head = [{"name": "a_sensor", "default_status": "STOPPED"}, {"name": "new_sensor", "default_status": "RUNNING"},
                {"name": "quiet_sensor", "default_status": "STOPPED"}]
        self.assertEqual(january_preview.renamed_instigators(deployed, head), (["new_sensor"], ["old_alerts (RUNNING)"]))

    def test_the_table_has_a_row_a_lane_the_totals_and_the_sensors(self):
        priced = [{"lane": "a", "usd_estimate": 1.0, "usd_at_fits": 0.5, "longest_run_hours": 2.0, "size": "large",
                   "fits": "medium", "plan": {"step": 0, "runs": [1, 1]}},
                  {"lane": "b", "usd_estimate": None, "usd_at_fits": None, "longest_run_hours": None, "size": "small",
                   "fits": None, "downstream_of": ["a"], "plan": {"step": 1, "runs": [1, 2]}},
                  {"lanes": 1, "total_usd_estimate": 1.0, "unpriced": [],
                   "plan": {"runs": [2, 3], "usd": [1.0, 1.0], "usd_at_fits": [0.5, 0.5], "hours": [2.0, 2.0],
                            "unpriced": ["b"], "beat": ["d"]}},
                  {"instigators": [{"kind": "sensor", "name": "a_sensor", "status": "RUNNING", "default": "STOPPED",
                                    "runs": True}]}]
        text = "\n".join(january_preview.render(priced, [{"name": "a_sensor", "default_status": "STOPPED"}]))
        self.assertIn("| 0 | a | 코드 바뀜(승인) | 1 | 2.0h | large → medium | 1.00 | 0.50 | 1.00~1.00 |", text)
        self.assertIn("| 1 | b | 하류(입력 바뀜) | 1~2 | ?h | small → ? | ? | ? | ? |", text)
        self.assertIn("실행 2~3번, 합계 1.00~1.00 USD", text)
        self.assertIn("| 지금 RUNNING(실행을 거는 것) | 1 | sensor a_sensor |", text)


if __name__ == "__main__":
    unittest.main()
