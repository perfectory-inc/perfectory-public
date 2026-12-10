"""Every collector is held to a freshness policy and no load is (W134, coordinator 2026-12-10; ADR-0616 2026-12-10
addendum): the days its source contract states, else its beat (Dagster's cron policy: the run of each beat has
materialized by the next one). A load runs when its inputs change; the incident sensor holds it to them
(alerts.judge_behind, test_dagster_aws_alerts).

aws/definitions.py loaded as test_dagster_aws_collectors loads it, with every lane's pause cleared. Skips where Dagster
is not installed.
"""

import datetime
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import test_dagster_aws_collectors as collectors  # noqa: E402

dagster = collectors.dagster


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class EveryCollectorIsHeldToItsBeat(unittest.TestCase):
    def test_every_collector_is_held_to_its_source_contracts_days_or_its_beat_and_no_load_is(self):
        module, collect_lane = collectors.load(hosted=set())
        graph = module.defs.get_repository_def().asset_graph
        lanes = collect_lane.lanes_here()
        self.assertTrue(lanes)
        for job_id, lane in lanes.items():
            key = dagster.AssetKey(["collect", job_id])
            policy = graph.get(key).freshness_policy if graph.has(key) else None
            days = collect_lane.freshness_days(lane)
            with self.subTest(job_id):
                if collect_lane.started_by_inputs(lane):
                    self.assertIsNone(policy)
                elif days is not None:
                    self.assertEqual(policy.fail_window.to_timedelta(), datetime.timedelta(days=days))
                else:
                    self.assertEqual((policy.deadline_cron, policy.timezone), collect_lane.beat(lane))


if __name__ == "__main__":
    unittest.main()
