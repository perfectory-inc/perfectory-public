"""December's pause is one contract flag (dagster.automation.paused, aws/instigators.py): each schedule, and each sensor
with a target, starts STOPPED while it holds and RUNNING once it is lowered; an alarm, an observer or a sweep starts no
run and runs either way. aws/definitions.py loaded as test_dagster_aws_collectors loads it; skips without Dagster."""

import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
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
                platform["dagster"]["automation"]["paused"] = paused
                return platform

            repository = collectors.load(contract=flagged)[0].defs.get_repository_def()
            starts = [*repository.schedule_defs,
                      *(each for each in repository.sensor_defs if each.targets or each.asset_selection is not None)]
            others = [each for each in repository.sensor_defs if each not in starts]
            self.assertTrue(repository.schedule_defs and others)
            self.assertEqual({each.default_status.value for each in starts}, {status}, paused)
            self.assertEqual({each.default_status.value for each in others}, {"RUNNING"}, paused)


if __name__ == "__main__":
    unittest.main()
