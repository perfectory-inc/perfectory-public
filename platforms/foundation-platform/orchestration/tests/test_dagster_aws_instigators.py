"""The pause is one contract flag (dagster.automation.paused, instigators.py) of what collects or builds data: each
schedule and each sensor with a target starts STOPPED while it holds and RUNNING once it is lowered. A collector whose
source deletes what it showed (`source_forgets`) runs either way, and what reads its Bronze does not. A job that keeps the
platform itself (JOB_SENSORS) starts either way unless its own `paused` holds it; an alarm, an observer or a sweep starts
no run and runs either way. What failing this prevents: the audit chain and the members' erasure stopped with the lanes
for as long as the national run has no date (2026-12-23). foundation_dagster/lanes.py loaded as test_dagster_aws_collectors loads it; skips without Dagster."""

import unittest

import test_dagster_aws_collectors as collectors  # noqa: E402

dagster = collectors.dagster
if dagster is not None:
    from dagster import AssetSelection


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class ThePauseIsOneFlag(unittest.TestCase):
    def test_what_starts_a_run_starts_as_the_flag_says_and_nothing_else_does(self):
        _, collect_lane = collectors.load()
        real = collect_lane.contract
        for paused, status in ((True, "STOPPED"), (False, "RUNNING")):
            def flagged(*args, paused=paused):
                platform = real(*args)
                for lane in collectors.switched(collect_lane, platform["collect"]["lanes"]).values():
                    lane.pop("paused", None)
                platform["dagster"]["automation"]["paused"] = paused
                platform["member_api"]["standing"]["paused"] = paused
                return platform

            repository = collectors.load(contract=flagged)[0].defs.get_repository_def()
            starts = [*repository.schedule_defs,
                      *(each for each in repository.sensor_defs if each.targets or each.asset_selection is not None)]
            others = [each for each in repository.sensor_defs if each not in starts]
            jobs = {each.name: each.default_status.value for each in starts if each.name in collectors.JOB_SENSORS}
            self.assertEqual(jobs, {name: status if name == "member_standing_automation" else "RUNNING"
                                    for name in collectors.JOB_SENSORS})
            starts = [each for each in starts if each.name not in jobs]
            keeping = [each for each in starts if each.name in collectors.FORGOTTEN]
            self.assertEqual({each.name: each.default_status.value for each in keeping}, dict.fromkeys(collectors.FORGOTTEN, "RUNNING"))
            starts = [each for each in starts if each not in keeping]
            # What reads their Bronze first, and so would start on it, is none of the jobs the pause leaves running.
            graph = repository.asset_graph
            made = AssetSelection.assets(*(key for each in keeping for key in each.asset_selection.resolve(graph)))
            reads = made.downstream(depth=1, include_self=False).resolve(graph)
            readers = {each.name for each in repository.sensor_defs
                       if each.asset_selection is not None and reads & each.asset_selection.resolve(graph)}
            self.assertLessEqual({"court_auction_silver_automation", "onbid_public_auction_silver_automation"}, readers)
            self.assertFalse(readers & {*jobs, *collectors.FORGOTTEN})
            self.assertTrue(starts and others)
            self.assertEqual({each.default_status.value for each in starts}, {status}, paused)
            self.assertEqual({each.default_status.value for each in others}, {"RUNNING"}, paused)

    def test_only_a_collector_names_a_source_that_forgets(self):
        """A load reads Bronze, which forgets nothing: on one, the field would start a build through the pause."""
        _, collect_lane = collectors.load()
        for lane_id, lane in collect_lane.contract()["collect"]["lanes"].items():
            if "source_forgets" not in lane:
                continue
            with self.subTest(lane=lane_id):
                self.assertIn("beat", lane)
                self.assertEqual(lane["started_by"], "schedule")
                self.assertGreater(lane["source_forgets"]["after_days"], 0)
                self.assertTrue(lane["source_forgets"]["reason"].strip())


if __name__ == "__main__":
    unittest.main()
