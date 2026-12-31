"""Every collector is held to a freshness policy, and a load to the window its job states (W134, coordinator 2026-12-10;
coordinator 2026-12-16, W136): a collector to the days its source contract states, else its
beat (Dagster's cron policy: the run of each beat has materialized by the next one); a load to its job's
`expected_outcome.changes_within_hours` when it states one, else to nothing here: it runs when its inputs change, and the
incident sensor holds it to them (alerts.judge_behind, test_dagster_aws_alerts). What keeps the platform itself (the
audit chain, the erasure, the members' standing, the event log) is held to its beat the same way (coordinator 2026-12-27).

foundation_dagster/lanes.py loaded as test_dagster_aws_collectors loads it, with every lane's pause cleared. Skips where Dagster
is not installed.
"""

import datetime
import types
import unittest

import test_dagster_aws_collectors as collectors  # noqa: E402

dagster = collectors.dagster


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class EveryLaneIsHeldToItsCadence(unittest.TestCase):
    def test_every_collector_is_held_to_its_beat_and_every_load_to_the_window_its_job_states(self):
        module, collect_lane = collectors.load()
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
                    if lane.get("started_by") == collect_lane.HAND:
                        self.assertIsNone(policy)  # a person starts it; nothing is late
                    elif collect_lane.started_by_inputs(lane):
                        if hours:
                            windows += 1
                            self.assertEqual(policy.fail_window.to_timedelta(), datetime.timedelta(hours=hours))
                        else:
                            self.assertIsNone(policy)
                    elif days is not None:
                        self.assertEqual(policy.fail_window.to_timedelta(), datetime.timedelta(days=days))
                    elif "tiles" not in lane:
                        self.assertEqual((policy.deadline_cron, policy.timezone), collect_lane.beat(lane))
        self.assertTrue(windows, "some load states the window its outcome changes in, so the window is read")

    def test_what_keeps_the_platform_itself_is_late_when_no_run_made_it_by_the_next_beat(self):
        # A run that failed is told; one that never started is late, and only a rule says so.
        module, collect_lane = collectors.load()
        graph, platform = module.defs.get_repository_def().asset_graph, collect_lane.contract()
        for name, job in {"audit/import": platform["audit"]["import"], "audit/digest": platform["audit"]["digest"],
                          "dagster/event_log": platform["dagster"]["event_log_cleanup"],
                          "members/standing": platform["member_api"]["standing"],
                          "listings/wind_up": platform["member_api"]["standing"]["wind_up"],
                          "privacy/erasure": platform["privacy"]["erase"]}.items():
            with self.subTest(asset=name):
                policy = graph.get(dagster.AssetKey.from_user_string(name)).freshness_policy
                self.assertEqual((policy.deadline_cron, policy.timezone), collect_lane.cron_of(job["beat"]))

    def test_the_console_s_judgement_finds_the_lane_of_everything_the_real_definitions_hold_to_a_rule(self):
        # 2026-12-25: `source_read/<job>` has a rule and no op; one of them late stopped every tick's judgement.
        from dagster import DagsterInstance

        from foundation_dagster import alerts, data_status

        module, collect_lane = collectors.load()
        graph = module.defs.get_repository_def().asset_graph
        late = types.SimpleNamespace(freshness_state=types.SimpleNamespace(value="FAIL"),
                                     updated_at=datetime.datetime.now(datetime.timezone.utc))
        state = {"failed": {}, "check_failed": {}, "named_by": {}, "behind_read": 0.0}
        held = {key: late for key in graph.get_all_asset_keys() if graph.get(key).freshness_policy is not None}
        self.assertTrue([key for key in held if not graph.get(key).assets_def.is_executable])
        with DagsterInstance.ephemeral() as instance:
            facts = alerts.data_facts(instance, graph, held, state, 0.0)
            self.assertEqual(facts["unowned"], set())
            answer = data_status.judge(facts, collect_lane.contract())
            self.assertEqual([step for step in answer["steps"] if step["state"] == data_status.UNJUDGED], [])
            # And whatever else is in the graph, a rule or none, or left it since, names something.
            gone = {key.to_user_string(): 0.0 for key in graph.get_all_asset_keys()} | {"gone/table": 0.0}
            facts = alerts.data_facts(instance, graph, {}, {**state, "behind": gone}, 2 * alerts.BEHIND_FOR.total_seconds())
            self.assertIn("gone/table", facts["unowned"])


if __name__ == "__main__":
    unittest.main()
