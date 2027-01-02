"""The January run's preview (orchestration/foundation_dagster/january_preview.py, coordinator 2026-12-19): the lanes approving
the code-changed ones starts, each one's runs in Dagster's order, and the sensors a change of names would move."""

from __future__ import annotations

import pathlib
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
from foundation_dagster import january_preview  # noqa: E402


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

    def test_a_tile_lane_s_prefixes_are_its_assets_too(self):
        nodes = [{"assetKey": {"path": ["p"]}, "jobNames": ["t_prefixes", "__ASSET_JOB"], "dependencyKeys": [{"path": ["a"]}]},
                 {"assetKey": {"path": ["a"]}, "jobNames": ["a_job"], "dependencyKeys": []}]
        self.assertEqual(january_preview.lane_graph(nodes, {"t", "a"}), {"t": {"a"}})

    def test_each_lane_runs_once_after_the_lanes_it_reads_and_the_hours_are_the_longest_line(self):
        upstream = january_preview.lane_graph(NODES, LANES)
        steps, hours = january_preview.plan({"a", "b", "d"}, upstream, LOADS, {"a": 2.0, "b": 1.0, "c": 1.0})
        self.assertEqual((steps, hours), ({"a": 0, "b": 1, "c": 2}, 4.0))

    def test_a_collector_s_code_change_starts_nothing_and_a_load_below_a_candidate_is_in_the_plan(self):
        upstream = january_preview.lane_graph(NODES, LANES)
        self.assertEqual(january_preview.downstream({"a"}, upstream, LOADS), {"b", "c"})
        steps, _ = january_preview.plan({"d"}, upstream, LOADS, {})
        self.assertEqual(steps, {})

    def test_a_lane_without_a_price_takes_no_time_and_is_still_in_the_plan(self):
        steps, hours = january_preview.plan({"a"}, {"b": {"a"}}, {"a", "b"}, {})
        self.assertEqual((steps, hours), ({"a": 0, "b": 1}, 0.0))


class TheSize(unittest.TestCase):
    CLASSES = {"small": {"cpu": 256, "memory": 1024}, "medium": {"cpu": 512, "memory": 4096},
               "big": {"cpu": 4096, "memory": 16384}}
    HOURLY = {"small": 0.014, "medium": 0.036, "big": 0.224}  # at 0.04 a vCPU hour and 0.004 a GB hour

    def test_the_fitting_size_holds_one_and_a_half_times_the_peak_in_the_least_memory(self):
        self.assertEqual([january_preview.fitting_size(self.CLASSES, peak) for peak in (682, 683, 20000, None)],
                         ["small", "medium", None, None])

    def fit(self, hours, *used):
        found = january_preview.fit(self.CLASSES, "big", hours, self.HOURLY, list(used))
        return found["fits"], found["vcpus_used"], found["usd_at_fits"]

    def test_a_held_run_s_peak_sizes_no_lane(self):
        self.assertEqual(self.fit(12.0, (20.0, 252, 5.0)), (None, 0.25, None))
        self.assertEqual(self.fit(12.0), (None, None, None))

    def test_a_run_that_used_more_vcpus_than_the_size_has_takes_as_much_longer_there(self):
        # 10 hours at 2 vCPUs are 40 at medium's half: 40 x (0.5 x 0.04 + 4 x 0.004).
        self.assertEqual(self.fit(10.0, (36000.0, 2000, 72000.0), (20.0, 252, 5.0)), ("medium", 2.0, 1.44))
        self.assertEqual(self.fit(10.0, (36000.0, 2000, 3600.0)), ("medium", 0.1, 0.36))
        # Not counted: as if it used all four.
        self.assertEqual(self.fit(10.0, (36000.0, 2000, None)), ("medium", None, 2.88))


class TheSensors(unittest.TestCase):
    def test_a_new_name_that_defaults_to_running_and_a_lost_name_are_shown(self):
        deployed = [{"kind": "sensor", "name": "a_sensor", "status": "STOPPED", "default": "STOPPED", "runs": True},
                    {"kind": "sensor", "name": "old_alerts", "status": "RUNNING", "default": "RUNNING", "runs": False}]
        head = [{"name": "a_sensor", "default_status": "STOPPED"}, {"name": "new_sensor", "default_status": "RUNNING"},
                {"name": "quiet_sensor", "default_status": "STOPPED"}]
        self.assertEqual(january_preview.renamed_instigators(deployed, head), (["new_sensor"], ["old_alerts (RUNNING)"]))

    def test_the_table_has_a_row_a_lane_the_totals_and_the_sensors(self):
        priced = [{"lane": "a", "usd_estimate": 1.0, "usd_at_fits": 0.5, "longest_run_hours": 2.0, "size": "large",
                   "fits": "medium", "plan": {"step": 0, "runs": 1}},
                  {"lane": "b", "usd_estimate": 0.2, "usd_at_fits": None, "longest_run_hours": 1.0, "size": "small",
                   "fits": None, "downstream_of": ["a"], "estimated_from": "size small median of 3",
                   "plan": {"step": 1, "runs": 17}},
                  {"lanes": 2, "total_usd_estimate": 1.0, "unpriced": [],
                   "plan": {"runs": 18, "usd": 4.4, "usd_at_fits": 0.5, "hours": 3.0, "unpriced": [], "beat": ["d"]}},
                  {"instigators": [{"kind": "sensor", "name": "a_sensor", "status": "RUNNING", "default": "STOPPED",
                                    "runs": True}]}]
        text = "\n".join(january_preview.render(priced, [{"name": "a_sensor", "default_status": "STOPPED"}]))
        self.assertIn("| 0 | a | 코드 바뀜(승인) | 1 | 2.0h | large → medium | 1.00 | 0.50 | 1.00 |", text)
        self.assertIn("| 1 | b | 하류(입력 바뀜) | 17 | 1.0h 추정 | small → ? | 0.20 추정 | ? | 3.40 추정 |", text)
        self.assertIn("실행 18번(레인마다 한 번, 시도마다 따로 도는 레인은 시도 수만큼), 합계 4.40 USD", text)
        self.assertIn("b (size small median of 3)", text)
        self.assertIn("| 지금 RUNNING(실행을 거는 것) | 1 | sensor a_sensor |", text)
        self.assertNotIn("출시 확인", text)

    def test_the_launch_check_follows_the_plan_measured_or_at_its_cost(self):
        priced = [{"lanes": 0, "total_usd_estimate": 0.0, "unpriced": [],
                   "plan": {"runs": 0, "usd": 0.0, "usd_at_fits": 0.0, "hours": 0.0, "unpriced": [], "beat": []}},
                  {"instigators": []},
                  {"acceptance": {"sido": "28", "approved": False, "usd": 0.12, "hours": 1.62, "lanes": [
                      {"lane": "a_bake", "size": "large", "hours": 0.3, "usd": 0.02, "measured": True},
                      {"lane": "b_bake", "size": "large", "hours": 1.62, "usd": 0.1, "measured": False}]}}]
        text = "\n".join(january_preview.render(priced, []))
        self.assertIn("| 출시 확인(위 계획이 다 끝난 뒤 한 번, 시도 28) | 크기 | 1번 시간 | USD |", text)
        self.assertIn("| a_bake | large | 0.3h | 0.02 |", text)
        self.assertIn("| b_bake | large | 1.62h 상한 | 0.10 상한 |", text)
        self.assertIn("확인 2번(레인마다 한 번, 서로 다른 작업이라 나란히), 합계 0.12 USD, 걸리는 시간 최대 1.62시간", text)
        self.assertIn("승인 전", text)


if __name__ == "__main__":
    unittest.main()
