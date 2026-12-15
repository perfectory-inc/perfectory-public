"""The 국토교통부 실거래가 Silver load's AWS lane (run-rt-molit-real-transaction-silver, collect_lane): its pass bound,
and that no Dagster lane module names a host path. Its Dagster asset prototype (rt_molit_lane.py) was deleted when
the job left the host list (host retirement B2, 2026-12-15): the lane is the AWS collect lane's.
"""

import json
import pathlib
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
DAGSTER = PLATFORM / "orchestration" / "dagster"


class NoHostTest(unittest.TestCase):
    def test_no_lane_module_names_a_host_path_unit_or_journal(self):
        for module in ("publisher_lane.py", "court_auction_lane.py"):
            text = (DAGSTER / module).read_text(encoding="utf-8")
            code = "\n".join(line for line in text.split('"""')[2].splitlines() if not line.lstrip().startswith("#"))
            for forbidden in ("/var/lib", "/opt/", "/etc/", "/data/", "systemctl", "journal", ".service", "ssh"):
                self.assertNotIn(forbidden, code, f"{module} names {forbidden}")


class PassBoundIsMeasured(unittest.TestCase):
    """The AWS lane's pass bound comes from its measurements (coordinator 2026-12-04): the objects that fit the
    pass's time budget at their measured p90 after the pass's own work, and their stage fits the lane's disk."""

    def test_max_objects_is_what_the_budget_fits_and_its_stage_fits_the_disk(self):
        root = pathlib.Path(__file__).resolve().parents[2]
        load = json.loads((root / "infra/lakehouse/contracts/rt-molit-real-transaction.contract.json")
                          .read_text(encoding="utf-8"))["silver_load"]
        derived = int((load["run_time_budget_seconds"] - load["run_start_seconds"]) // load["measured_object_seconds"]["p90"])
        self.assertEqual(load["max_objects"], derived)
        collect = json.loads((root / "config/aws-platform.contract.json").read_text(encoding="utf-8"))["collect"]
        lane = next(lane for lane in collect["lanes"].values() if lane["command"] == "run-rt-molit-real-transaction-silver")
        disk = collect["size_classes"][lane["size"]].get("ephemeral_storage_gib", 20) * 2**30
        # A quarter: the plan's downloaded exports and the stage's spill share the disk.
        self.assertLess(load["max_objects"] * load["measured_stage_bytes_per_object"]["max"], disk / 4)


if __name__ == "__main__":
    unittest.main()
