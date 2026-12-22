"""refetch.py: only a run tagged to refetch, of a lane whose command reads the switch, downloads held files again."""

import unittest

from foundation_dagster import collect_lane, refetch

LANES = collect_lane.contract()["collect"]["lanes"]


class Refetch(unittest.TestCase):
    def test_only_a_tagged_run_of_a_lane_that_reads_the_switch_gets_it(self):
        lane, tag = LANES["parcel_number_change_history"], {refetch.TAG: "1"}
        self.assertEqual(refetch.environment(lane, tag), {"FOUNDATION_PLATFORM_BRONZE_FORCE_REFETCH": "1"})
        self.assertEqual(refetch.environment(lane, {}), {})
        self.assertEqual(refetch.environment(LANES["vworld_dataset_sweep"], tag), {})


if __name__ == "__main__":
    unittest.main()
