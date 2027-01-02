"""The tables a lane commits a 시도 at a time are cut into the contract's 시도 partitions, and nothing else is
(sido_partitions.py). The run harness is test_dagster_aws_collectors' (imported as a module, so its
tests are not collected here twice)."""

import json
import unittest
from pathlib import Path
from types import SimpleNamespace

import test_dagster_aws_collectors as base


@unittest.skipIf(base.dagster is None, "Dagster is not installed here")
class SidoPartitions(unittest.TestCase):
    def test_only_the_builds_that_commit_a_sido_at_a_time_are_partitioned_into_the_contract_s_sido(self):
        module, collect_lane = base.load()
        platform = collect_lane.contract()
        codes = platform["collect"]["sido_partitions"]["codes"]
        self.assertEqual(len(codes), len(set(codes)))
        self.assertIn(platform["collect"]["probe"]["sido"], codes, "the probe's 시도 is a partition")
        expected = {name for name, lane in platform["collect"]["lanes"].items()
                    if (lane["command"] == "run-gold-versions" or "sections" in lane)
                    and collect_lane.job(name).get("commits") == collect_lane.AS_IT_GOES}
        lanes = {definition.node_def.name: definition for definition in module.defs.assets
                 if getattr(definition, "node_def", None) and definition.node_def.name in platform["collect"]["lanes"]}
        partitioned = {name for name, definition in lanes.items() if definition.partitions_def is not None}
        self.assertEqual(partitioned, expected)
        self.assertTrue(expected, "no Gold build commits a 시도 at a time")
        in_one_run = collect_lane.in_one_run(platform, platform["collect"]["lanes"])
        self.assertLessEqual({"gold_parcel_boundary_served_versions_build", "gold_parcel_marker_versions_build",
                              "land_sections_sync"}, set(in_one_run))
        self.assertEqual({tuple(tags.values()) for tags in in_one_run.values()}, {(codes[0], codes[-1])})
        told = json.loads((Path(__file__).parents[2] / "apps" / "dawneer" / "web" / "src" / "lib" / "sido-lanes.json").read_text(encoding="utf-8"))
        self.assertEqual((told["runs"], set(told["lanes"])), (len(codes), partitioned - set(in_one_run)),
                         "the console says how many runs a run-now starts")
        for name in sorted(expected):
            self.assertEqual(lanes[name].partitions_def.get_partition_keys(), codes, name)
            checks = {key.name for key in lanes[name].check_keys}
            self.assertIn(module.sido_partitions.CHECK, checks, name)

    def test_a_run_s_sido_reaches_its_command_as_its_partition_or_its_config(self):
        # Owner 2026-12-17: until January a person's AWS run covers one 시도; a lane built whole takes it as run config.
        module, _ = base.load()
        lane = {"env_prefix": "FOUNDATION_PLATFORM_GOLD_VERSIONS"}
        self.assertEqual(module.sido_partitions.environment(lane, [], "28"), {"FOUNDATION_PLATFORM_GOLD_VERSIONS_SIDO": "28"})
        self.assertEqual(module.sido_partitions.environment(lane, ["11", "28"]),
                         {"FOUNDATION_PLATFORM_GOLD_VERSIONS_PARTITIONS": "11,28"})
        self.assertEqual(module.sido_partitions.environment(lane, []), {})
        module.sido_partitions.RunScope(sido="28")
        for wrong in ("1", "11,26", "서울"):
            with self.assertRaises(ValueError, msg=wrong):  # pydantic ValidationError
                module.sido_partitions.RunScope(sido=wrong)

    def test_a_sido_the_build_found_that_is_no_partition_fails_the_run(self):
        module, _ = base.load()
        parts = base.dagster.StaticPartitionsDefinition(["11", "28"])
        key = base.dagster.AssetKey(["iceberg", "gold", "x"])
        [inside] = module.sido_partitions.results(key, {"sidos": ["11", "28"]}, parts)
        [outside] = module.sido_partitions.results(key, {"sidos": ["11", "99"]}, parts)
        self.assertEqual((inside.passed, outside.passed), (True, False))
        self.assertEqual(outside.metadata["not partitions"].value, "99")
        self.assertEqual(module.sido_partitions.results(key, {}, parts), [], "a run that reported no 시도")
        self.assertEqual(module.sido_partitions.results(key, {"sidos": ["99"]}, None), [], "a lane not partitioned")

    def test_the_behind_judge_reads_each_sido_of_a_partitioned_table_and_no_files_partition(self):
        module, _ = base.load()
        sido = base.dagster.StaticPartitionsDefinition(["11", "28"])
        files = base.dagster.DynamicPartitionsDefinition(name="x_files")
        judged = [module.alerts.partitions_judged(SimpleNamespace(is_partitioned=parts is not None, partitions_def=parts))
                  for parts in (None, sido, files)]
        self.assertEqual(judged, [[None], ["11", "28"], []])


if __name__ == "__main__":
    unittest.main()
