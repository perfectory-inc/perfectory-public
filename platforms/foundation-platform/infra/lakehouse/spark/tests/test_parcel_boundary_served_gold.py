"""The parcel served-Gold job's rules that need no Spark runtime (root ADR-0133 §2).

The Spark half — the duplicate PNU refusal, the served arithmetic and the parts the executors
write — is in `test_parcel_boundary_served_gold_spark.py`.
"""

import hashlib
import json
import sys
import tempfile
import unittest
from pathlib import Path


JOBS_DIR = Path(__file__).resolve().parents[1] / "jobs"
sys.path.insert(0, str(JOBS_DIR))

import served_gold_common as common  # noqa: E402
from parcel_boundary_served_gold import (  # noqa: E402
    FEATURE_ID_PROPERTY,
    GEOMETRY_SRID,
    SERVED_COLUMNS,
    TILE_PROPERTIES,
    parse_args,
    validate_args,
)

# A synthetic PNU: the 99999 prefix is no real district.
P1 = "9999910100100010000"


def summary_args(served):
    return dict(
        job="parcel_boundary_served_gold", unit="parcels", feature_id_property="pnu", srid=GEOMETRY_SRID,
        gold_snapshot="1", through=0, handoff=0, appended=0, ledger=0, served=served, base=served,
        output=Path("parts"), generated_at="2099-01-01T00:00:00Z", counts={}, extra={},
    )


class ContractTest(unittest.TestCase):
    def test_the_table_comes_from_the_contract_artifact(self):
        self.assertEqual(GEOMETRY_SRID, 4326)
        self.assertEqual(FEATURE_ID_PROPERTY, "pnu")
        self.assertEqual(TILE_PROPERTIES, (), "the tile carries the PNU and nothing else")
        for name in ("pnu", "geometry_wkb", "origin", "source_snapshot_id", "edits_through_change_seq"):
            self.assertIn(name, SERVED_COLUMNS)

    def test_a_real_table_needs_an_explicit_flag(self):
        args = parse_args(["--source-snapshot-id", "synthetic-1", "--allow-non-served-edition", "--output-dir", "parts"])
        with self.assertRaisesRegex(ValueError, "allow-non-smoke-write"):
            validate_args(args)

    def test_the_job_takes_no_edits(self):
        # Root ADR-0621 §1: parcel geometry takes no staff edits, so there is no ledger and no fold.
        for flag in ("--edits-input", "--fold", "--ledger-iceberg-table"):
            with self.subTest(flag=flag), self.assertRaises(SystemExit):
                parse_args(["--source-snapshot-id", "synthetic-1", "--allow-non-served-edition",
                            "--output-dir", "parts", flag, "x"])

    def test_a_snapshot_id_that_could_break_out_of_the_query_is_refused(self):
        args = parse_args(
            ["--source-snapshot-id", "x' OR '1'='1", "--allow-non-served-edition", "--output-dir", "parts", "--allow-non-smoke-write"]
        )
        with self.assertRaisesRegex(ValueError, "snapshot id"):
            validate_args(args)


class HandoffLineTest(unittest.TestCase):
    def test_a_parcel_line_is_the_v1_row_with_no_properties(self):
        line = common.bake_handoff_line(P1, {}, "0106", GEOMETRY_SRID, "source")
        self.assertEqual(
            line,
            '{"feature_id":"9999910100100010000","geometry_srid":4326,"geometry_wkb_hex":"0106",'
            '"origin":"source","properties":{}}',
        )
        self.assertEqual(
            common.bake_handoff_lines(
                [{"pnu": P1, "geometry_wkb_hex": "0106", "origin": "source"}], "pnu", (), GEOMETRY_SRID
            ),
            line + "\n",
            "the v1 file and a v2 part are made of the same line",
        )


class PartsTest(unittest.TestCase):
    def setUp(self):
        self.workspace = tempfile.TemporaryDirectory(prefix="parcel-parts-")
        self.addCleanup(self.workspace.cleanup)
        self.directory = Path(self.workspace.name) / "parts"
        self.directory.mkdir()

    def part(self, index, lines):
        written = common.write_part(str(self.directory), index, iter(lines))
        return [{"path": name, "rows": rows, "sha256": sha} for name, rows, sha in written]

    def test_a_part_records_its_rows_and_the_digest_of_its_bytes(self):
        [part] = self.part(0, ["a", "b"])
        self.assertEqual(part["path"], "part-00000.jsonl")
        self.assertEqual(part["rows"], 2)
        self.assertEqual(part["sha256"], hashlib.sha256(b"a\nb\n").hexdigest())
        common.verify_handoff_parts(self.directory, [part], served=2)

    def test_an_empty_partition_writes_no_part(self):
        self.assertEqual(self.part(1, []), [])
        self.assertEqual(list(self.directory.iterdir()), [])

    def test_a_part_is_never_written_twice(self):
        self.part(0, ["a"])
        with self.assertRaises(FileExistsError):
            self.part(0, ["b"])

    def test_parts_that_disagree_with_their_record_are_refused(self):
        [part] = self.part(0, ["a", "b"])
        for recorded, served, message in (
            (dict(part, rows=3), 3, "recorded 3 rows"),
            (dict(part, sha256="0" * 64), 2, "sha256"),
            (part, 5, "the parts hold 2 rows, the served table 5"),
        ):
            with self.subTest(message=message), self.assertRaisesRegex(ValueError, message):
                common.verify_handoff_parts(self.directory, [recorded], served=served)
        (self.directory / "part-00009.jsonl").write_bytes(b"c\n")
        with self.assertRaisesRegex(ValueError, "the parts directory holds"):
            common.verify_handoff_parts(self.directory, [part], served=2)


class SummaryTest(unittest.TestCase):
    def test_the_summary_names_its_parts_and_only_parcels_name_the_snapshot(self):
        parts = [{"path": "part-00000.jsonl", "rows": 2, "sha256": "a" * 64},
                 {"path": "part-00001.jsonl", "rows": 1, "sha256": "b" * 64}]
        parcels = common.summary(source_snapshot_id="synthetic-1", parts=parts, **summary_args(3))
        self.assertEqual(parcels["schema_version"], "foundation-platform.polygon_served_gold.v2")
        self.assertEqual(parcels["handoff_parts"], parts)
        self.assertEqual(parcels["source_snapshot_id"], "synthetic-1")
        json.dumps(parcels)
        other = common.summary(parts=parts, **summary_args(3))
        self.assertNotIn("source_snapshot_id", other)
        with self.assertRaisesRegex(ValueError, "own argument"):
            common.summary(parts=parts, **{**summary_args(3), "extra": {"source_snapshot_id": "s"}})

    def test_parts_that_do_not_add_up_or_escape_the_directory_are_refused(self):
        with self.assertRaisesRegex(ValueError, "add up"):
            common.summary(source_snapshot_id="s", parts=[{"path": "part-00000.jsonl", "rows": 2,
                                                            "sha256": "a" * 64}], **summary_args(3))
        for path in ("../part-00000.jsonl", "/data/part-00000.jsonl", "part-0.jsonl"):
            with self.subTest(path=path), self.assertRaisesRegex(ValueError, "relative"):
                common.summary(source_snapshot_id="s", parts=[{"path": path, "rows": 3,
                                                                "sha256": "a" * 64}], **summary_args(3))

    def test_one_part_is_written_create_only_with_its_count_and_digest(self):
        with tempfile.TemporaryDirectory() as tmp:
            out = Path(tmp, "parts")
            parts = common.write_one_part(out, "a\nb\n")
            self.assertEqual([(p["path"], p["rows"]) for p in parts], [("part-00000.jsonl", 2)])
            common.verify_handoff_parts(out, parts, 2)
            with self.assertRaises(FileExistsError):
                common.write_one_part(out, "c\n")
            self.assertEqual(common.write_one_part(Path(tmp, "empty"), ""), [])


if __name__ == "__main__":
    unittest.main()
