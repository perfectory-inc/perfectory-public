"""Every collector is held to a freshness policy, and a load to the window its job states (W134, coordinator 2026-12-10;
ADR-0616 2026-12-10 addendum; coordinator 2026-12-16, W136): a collector to the days its source contract states, else its
beat (Dagster's cron policy: the run of each beat has materialized by the next one); a load to its job's
`expected_outcome.changes_within_hours` when it states one, else to nothing here: it runs when its inputs change, and the
incident sensor holds it to them (alerts.judge_behind, test_dagster_aws_alerts).

aws/definitions.py loaded as test_dagster_aws_collectors loads it, with every lane's pause cleared. Skips where Dagster
is not installed.
"""

import datetime
import json
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import test_dagster_aws_collectors as collectors  # noqa: E402

PLATFORM = pathlib.Path(__file__).resolve().parents[2]

dagster = collectors.dagster


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class EveryLaneIsHeldToItsCadence(unittest.TestCase):
    def test_every_collector_is_held_to_its_beat_and_every_load_to_the_window_its_job_states(self):
        module, collect_lane = collectors.load(hosted=set())
        graph = module.defs.get_repository_def().asset_graph
        lanes = collect_lane.lanes_here()
        self.assertTrue(lanes)
        # Each lane's assets: the ones its multi_asset (named by its job id) makes.
        made = {}
        for key in graph.materializable_asset_keys:
            made.setdefault(graph.get(key).assets_def.node_def.name, []).append(key)
        windows = 0
        for job_id, lane in lanes.items():
            hours = (collect_lane.job(job_id).get("expected_outcome") or {}).get("changes_within_hours")
            days = collect_lane.freshness_days(lane)
            for key in made.get(job_id, []):
                if key.path[-1] == "files" or graph.get(key).is_partitioned:
                    continue
                policy = graph.get(key).freshness_policy
                with self.subTest(job_id=job_id, asset=key.to_user_string()):
                    if collect_lane.started_by_inputs(lane):
                        if hours:
                            windows += 1
                            self.assertEqual(policy.fail_window.to_timedelta(), datetime.timedelta(hours=hours))
                        else:
                            self.assertIsNone(policy)
                    elif days is not None:
                        self.assertEqual(policy.fail_window.to_timedelta(), datetime.timedelta(days=days))
                    elif "slices" not in lane and "tiles" not in lane:
                        self.assertEqual((policy.deadline_cron, policy.timezone), collect_lane.beat(lane))
        self.assertTrue(windows, "some load states the window its outcome changes in, so the window is read")


    def test_every_served_output_is_an_asset_of_the_lane_that_writes_it(self):
        # Owner 2026-12-16 (W136): a served output is declared by its producer, so one no lane writes is no asset.
        module, collect_lane = collectors.load(hosted=set())
        graph = module.defs.get_repository_def().asset_graph
        served = 0
        for job_id, lane in collect_lane.lanes_here().items():
            if "tiles" in lane or not collect_lane.started_by_inputs(lane):
                continue
            for prefix in lane.get("write_prefixes", []):
                key = module.served_key(prefix)
                if not prefix.startswith("serving/") or not graph.has(key):
                    continue
                served += 1
                with self.subTest(job_id=job_id, prefix=prefix):
                    self.assertEqual(graph.get(key).assets_def.node_def.name, job_id)
        self.assertTrue(served, "the by-PNU bakes and the profile export write served outputs")
        # A paused lane (not here) still declares its served outputs, as an asset no run makes.
        lanes = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))["collect"]["lanes"]
        self.assertTrue(all(key.path[0] != "serving" or graph.get(key).assets_def.node_def.name in lanes
                            for key in graph.materializable_asset_keys))


if __name__ == "__main__":
    unittest.main()
