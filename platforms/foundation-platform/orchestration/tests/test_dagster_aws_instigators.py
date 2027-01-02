"""The pause is one contract flag (dagster.automation.paused, instigators.py) of what builds data: each schedule and each
sensor with a target starts STOPPED while it holds and RUNNING once it is lowered. What asks a provider and what keeps the
platform itself (collectors.unheld) start either way unless their own `paused` holds them; an alarm, an observer or a
sweep starts no run and runs either way. What failing this prevents: with the lanes stopped, the audit chain and the
members' erasure stood still (2026-12-23), and a week of sale results a court shows for seven days was never read
(2026-12-19..31). foundation_dagster/lanes.py loaded as test_dagster_aws_collectors loads it; skips without Dagster."""

import unittest

import test_dagster_aws_collectors as collectors  # noqa: E402

dagster = collectors.dagster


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
                # An approval written stops the lanes' own sensors whatever the flag says (test_approved_rebuilds).
                platform["checks"]["code_changed"]["approved"] = {}
                platform["dagster"]["automation"]["paused"] = paused
                platform["member_api"]["standing"]["paused"] = paused
                return platform

            repository = collectors.load(contract=flagged)[0].defs.get_repository_def()
            starts = [*repository.schedule_defs,
                      *(each for each in repository.sensor_defs if each.targets or each.asset_selection is not None)]
            others = [each for each in repository.sensor_defs if each not in starts]
            unheld = collectors.unheld(collect_lane)
            jobs = {each.name: each.default_status.value for each in starts if each.name in unheld}
            self.assertEqual(jobs, {name: status if name in ("member_standing_automation", "listing_wind_up_automation") else "RUNNING"
                                    for name in unheld})
            starts = [each for each in starts if each.name not in jobs]
            self.assertTrue(starts and others)
            self.assertEqual({each.default_status.value for each in starts}, {status}, paused)
            self.assertEqual({each.default_status.value for each in others}, {"RUNNING"}, paused)


if __name__ == "__main__":
    unittest.main()
