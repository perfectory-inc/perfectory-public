"""A bake lane reads the one Basin table its packs still answer from, and nothing of Basin is left once it is off.

Root ADR-0564 §6-5, 2026-12-10 addendum (coordinator option B, W129). A lane switching tables attributes each
document its first whole generation changes to its Gold rows, so it reads its served Basin table at the snapshot its
packs reflect. Basin's paths are its own ids, so the Lakekeeper stack's resolver (infra/aws-lakekeeper/basin.tf,
probes/basin.py), which alone holds Basin's token, writes {lane: table, snapshot, prefix, metadata file} to one SSM
parameter; the credential vendor (infra/aws/r2-vend) mints a lane marked `basin_reads` read-only on its own entry's
prefix; collect_lane hands the run the table, snapshot and metadata file. At A9 (root ADR-0624) every piece goes, and
this file fails while one is left.
"""

import contextlib
import io
import json
import os
import pathlib
import re
import sys
import types
import unittest
import unittest.mock
import urllib.error

import aws_stack

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
LAKEKEEPER = PLATFORM / "infra" / "aws-lakekeeper"
NAMING = PLATFORM / "config" / "naming.contract.json"
# The bake's half (root ADR-0564 §6-5, 2026-12-10 addendum): the names it reads and the step that reads the table.
RUST_SETTINGS = PLATFORM / "crates" / "publisher" / "foundation-publisher-core" / "src" / "by_pnu_gateway_contract.rs"
TAKEOVER = (PLATFORM / "crates" / "publisher" / "foundation-publisher-by-pnu" / "src" / "building_by_pnu_serving_export" /
            "section_packs" / "takeover.rs")
BUCKET = "foundation-platform-lakehouse-prod"
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster" / "aws"))
import collect_lane  # noqa: E402


def basin_on():
    """Whether Basin is still on: the naming contract's r2_data_catalog area, live or retiring (A9 retires it)."""
    area = json.loads(NAMING.read_text(encoding="utf-8"))["areas"].get("r2_data_catalog") or {}
    return area.get("status") in ("live", "retiring")


def leftovers():
    """Every piece of the Basin read the tree still declares."""
    found = []
    if (LAKEKEEPER / "basin.tf").exists() or (LAKEKEEPER / "probes" / "basin.py").exists():
        found.append("infra/aws-lakekeeper basin.tf / probes/basin.py")
    for name, path in (("basin_reads", PLATFORM / "infra" / "aws" / "collect.tf"),
                       ("BASIN_PARAMETER", PLATFORM / "infra" / "aws" / "collect.tf"),
                       ("basin_tables", PLATFORM / "infra" / "aws" / "r2-vend" / "vend.py"),
                       ("basin_environment", PLATFORM / "orchestration" / "dagster" / "aws" / "collect_lane.py"),
                       ("BASIN_SETTINGS", RUST_SETTINGS),
                       ("read_basin", TAKEOVER)):
        if name in path.read_text(encoding="utf-8"):
            found.append(f"{path.relative_to(PLATFORM).as_posix()}: {name}")
    return found


def resolver():
    """probes/basin.py as its task loads it: `common` first, from the probes' environment."""
    probes = str(LAKEKEEPER / "probes")
    env = {"CATALOG_URL": "https://catalog.invalid", "TOKEN_URL": "https://token.invalid", "SCOPE": "s",
           "OTHER_SCOPE": "", "PRINCIPAL": "operator", "PRINCIPALS": "{}", "WAREHOUSE": json.dumps({"bucket": BUCKET})}
    with unittest.mock.patch.dict(os.environ, env), unittest.mock.patch.dict(sys.modules, {"boto3": types.SimpleNamespace()}), \
            unittest.mock.patch.object(sys, "path", [probes, *sys.path]):
        sys.modules.pop("common", None)
        sys.modules.pop("basin", None)
        import basin
        import common
    return basin, common


class TheResolverNamesALaneServingAnotherTableOnBasin(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.basin, cls.common = resolver()

    def setUp(self):
        self.common.FAILED.clear()
        self.lane = {"manifest": "serving/parcels/example/by-pnu/manifest.json", "table": "gold.example"}
        self.packs = {"gold_table": "gold.example_versions", "reflected_gold_iceberg_snapshot_id": 101}
        self.loaded = {"metadata-location": f"s3://{BUCKET}/__r2_data_catalog/w-1/n-1/t-1/metadata/00003.metadata.json",
                       "metadata": {"location": f"s3://{BUCKET}/__r2_data_catalog/w-1/n-1/t-1",
                                    "snapshots": [{"snapshot-id": 100}, {"snapshot-id": 101}]}}

    def served(self, packs=None, loaded=None):
        with contextlib.redirect_stdout(io.StringIO()):
            return self.basin.served_basin_table("job", self.lane, packs or self.packs, BUCKET,
                                                 load=lambda table: loaded or self.loaded)

    def test_its_prefix_snapshot_and_metadata_file(self):
        self.assertEqual(self.served(), {"table": "gold.example_versions", "snapshot": "101",
                                         "prefix": "__r2_data_catalog/w-1/n-1/t-1/",
                                         "metadata_location": self.loaded["metadata-location"]})
        self.assertEqual(self.common.FAILED, [])

    def test_a_lane_serving_its_own_table_is_not_named(self):
        self.assertIsNone(self.served(packs={**self.packs, "gold_table": "gold.example"}))
        self.assertEqual(self.common.FAILED, [])

    def test_a_snapshot_basin_does_not_hold_or_a_table_outside_basin_fails(self):
        self.assertIsNone(self.served(packs={**self.packs, "reflected_gold_iceberg_snapshot_id": 999}))
        outside = {**self.loaded, "metadata": {**self.loaded["metadata"], "location": f"s3://{BUCKET}/tables/gold/x"}}
        self.assertIsNone(self.served(loaded=outside))
        self.assertEqual(len(self.common.FAILED), 2)


    def test_a_table_basin_no_longer_holds_leaves_its_lane_out_and_fails_nothing(self):
        # 2026-12-10: the sub-parcels and building-permits packs were baked from Spark tables Basin had dropped, and
        # the resolver's failed check failed the whole lakekeeper-prod apply. A 404 leaves that lane out (its takeover
        # stops at its own bake); any other refusal still fails.
        def refusing(code):
            def get(uri, token, path):
                if "/tables/" not in path:
                    return {}
                raise urllib.error.HTTPError(uri + path, code, "refused", None, None)
            return get

        with unittest.mock.patch.object(self.common, "basin", lambda: ("https://basin.invalid", "w", "t")), \
                unittest.mock.patch.object(self.common, "basin_get", refusing(404)), \
                contextlib.redirect_stdout(io.StringIO()) as out:
            entry = self.basin.served_basin_table("job", self.lane, self.packs, BUCKET)
        self.assertIsNone(entry)
        self.assertEqual(self.common.FAILED, [])
        self.assertIn("left out", out.getvalue())
        for code in (403, 500):
            with self.subTest(code=code), unittest.mock.patch.object(
                    self.common, "basin", lambda: ("https://basin.invalid", "w", "t")), \
                    unittest.mock.patch.object(self.common, "basin_get", refusing(code)), \
                    contextlib.redirect_stdout(io.StringIO()) as out:
                self.common.FAILED.clear()
                self.assertIsNone(self.basin.served_basin_table("job", self.lane, self.packs, BUCKET))
                self.assertEqual(self.common.FAILED, ["Basin load-table"])
                self.assertNotIn("left out", out.getvalue())
        # The acceptance's T17 keeps failing on any refusal, 404 included.
        self.common.FAILED.clear()
        with unittest.mock.patch.object(self.common, "basin", lambda: ("https://basin.invalid", "w", "t")), \
                unittest.mock.patch.object(self.common, "basin_get", refusing(404)), \
                contextlib.redirect_stdout(io.StringIO()):
            self.assertIsNone(self.common.basin_load("gold.example"))
        self.assertEqual(self.common.FAILED, ["Basin load-table"])

    def test_a_name_that_is_no_gold_table_s_is_never_loaded(self):
        for table in ("silver.example", "gold.example/../x", "gold.Example", 7):
            with self.subTest(table=table):
                self.common.FAILED.clear()
                with contextlib.redirect_stdout(io.StringIO()):
                    entry = self.basin.served_basin_table("job", self.lane, {**self.packs, "gold_table": table}, BUCKET,
                                                          load=lambda name: self.fail(f"loaded {name}"))
                self.assertIsNone(entry)
                self.assertEqual(len(self.common.FAILED), 1)

    def test_no_lane_is_minted_on_another_lane_s_table_or_on_one_two_lanes_name(self):
        lanes = {"a": {"table": "gold.a"}, "b": {"table": "gold.b"}, "c": {"table": "gold.c"}}
        for served in ({"a": {"table": "gold.b"}}, {"a": {"table": "gold.old"}, "c": {"table": "gold.old"}}):
            with self.subTest(served=served):
                self.common.FAILED.clear()
                with contextlib.redirect_stdout(io.StringIO()):
                    self.basin.no_other_lanes(lanes, served)
                self.assertTrue(self.common.FAILED)
        self.common.FAILED.clear()
        with contextlib.redirect_stdout(io.StringIO()):
            self.basin.no_other_lanes(lanes, {"a": {"table": "gold.a_versions"}, "b": {"table": "gold.b_old"}})
        self.assertEqual(self.common.FAILED, [])


class TheRunIsToldItsServedTable(unittest.TestCase):
    def test_the_table_snapshot_and_metadata_file_under_the_lane_s_prefix(self):
        basin = {"table": "gold.example_versions", "snapshot": "101", "metadata_location": "s3://b/m.json"}
        self.assertEqual(collect_lane.basin_environment("FOUNDATION_PLATFORM_BY_PNU_BAKE", basin), {
            "FOUNDATION_PLATFORM_BY_PNU_BAKE_BASIN_TABLE": "gold.example_versions",
            "FOUNDATION_PLATFORM_BY_PNU_BAKE_BASIN_SNAPSHOT_ID": "101",
            "FOUNDATION_PLATFORM_BY_PNU_BAKE_BASIN_METADATA_LOCATION": "s3://b/m.json"})
        self.assertEqual(collect_lane.basin_environment("FOUNDATION_PLATFORM_BY_PNU_BAKE", None), {})

    def test_the_bake_reads_the_names_the_run_is_given(self):
        # The bake lane passes them on under the lane's own prefix, and the bake reads them (takeover.rs, read_basin).
        given = collect_lane.basin_environment("P", {"table": "t", "snapshot": "1", "metadata_location": "m"})
        names = re.search(r"pub const BASIN_SETTINGS: \[&str; 3\] =\s*\[([^\]]*)\]",
                          RUST_SETTINGS.read_text(encoding="utf-8"))
        self.assertIsNotNone(names)
        self.assertEqual(sorted(given), sorted(f"P_{name}" for name in re.findall(r'"([A-Z_]+)"', names.group(1))))


class TheStacksAgreeOnTheParameterAndBasinOffLeavesNothing(unittest.TestCase):
    def test_the_vendor_reads_the_parameter_the_resolver_writes_and_only_bake_lanes_are_marked(self):
        if not basin_on():
            self.skipTest("Basin is off")
        lakekeeper = aws_stack.stack(LAKEKEEPER)
        self.assertIn("basin_served_tables", lakekeeper["resource"]["aws_ssm_parameter"])
        self.assertTrue(lakekeeper["locals"]["basin_parameter"].endswith("/basin/served_tables"))
        platform = aws_stack.stack()
        self.assertEqual(platform["locals"]["basin_parameter"], "/${local.lakekeeper_name}/basin/served_tables")
        self.assertIn('basin_reads    = local.basin_on && lane.command == "run-by-pnu-bake"', platform["locals"]["vendor_lanes"])
        # The resolver's task role writes that parameter and nothing else.
        [statement] = aws_stack.body("data.aws_iam_policy_document.basin", LAKEKEEPER)["statement"]
        self.assertEqual((statement["actions"], statement["resources"]),
                         (["ssm:PutParameter"], ["${aws_ssm_parameter.basin_served_tables[0].arn}"]))

    def test_nothing_of_the_basin_read_is_left_once_basin_is_off(self):
        # A9 (root ADR-0624): Basin off, and every piece above goes in the same change.
        self.assertTrue(leftovers(), "the guard sees the pieces while they exist")
        if not basin_on():
            self.assertEqual(leftovers(), [])


if __name__ == "__main__":
    unittest.main()
