"""Every Silver lane's first load into an empty table runs here, on real Iceberg (root ADR-0389).

2026-10-30 silver.land_ownership and silver.land_use_zone_area were new tables. Their first load
was the first time their writer met a table with no snapshot: the first batch went straight to main,
the compare refused the release ("main records 4 of the release's 17 objects; a release is one
commit"), and both lanes failed after an hour of CPU (#986). The sibling lanes had never taken that
path because their tables were made by hand. A lane's first load is a path of its own, so it is
exercised for every lane, before the lane's first production run.

The lanes are not listed here. `FirstLoadCaseTableTest` (no Spark) reads them from the two places
that declare a Silver table — the lakehouse contracts and the pipeline graph — and gives each one the
case its writer needs:

| case | lanes | first load must |
|---|---|---|
| release | every `silver_refresh` lane (`*-source-objects.json`) | be one append of the whole release by the publisher's DuckDB load, compared against an empty main when the table has no snapshot (root ADR-0599) |
| object | a job that writes through `append_source_object` | commit each object once, recording it, even with no rows |
| batch | a job that writes through `append_batch_once` on main | commit the batch once; the same batch again writes nothing |
| own | `OWN_WRITERS`: a writer of its own, with the test that loads its empty table | (that test) |
| none | no job writes the table yet | nothing to load |

A table that fits no case fails the case table, so a lane cannot land without its first load here.
Rows are synthetic (PNUs start 99999).
"""
import json
import os
import sys
import tempfile
import unittest
from datetime import date, datetime, timezone
from decimal import Decimal
from pathlib import Path
from types import SimpleNamespace
from unittest import mock

SPARK_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SPARK_DIR / "jobs"))

AREA = SPARK_DIR.parents[2]
REPOSITORY = AREA.parents[1]
CONTRACTS = SPARK_DIR.parent / "contracts"
# Quoted by name so a change to either declaration selects this file (root ADR-0365 §1).
LAKEHOUSE_CONTRACTS = CONTRACTS / "industrial_complex_lakehouse_contracts.json"
PIPELINE_GRAPH = AREA / "docs" / "catalog" / "pipeline-graph.v1.json"
JOBS = "platforms/foundation-platform/infra/lakehouse/spark/jobs/"

# The call that makes a job's write one of the shared cases; the first that matches wins.
SHARED_WRITERS = (("object", "append_source_object("), ("batch", "append_batch_once("),
                  ("batch", "append_and_read_back("))
NOTICE_FIRST_LOAD = ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                     "a_notice_object_is_the_first_append_into_each_empty_table_and_one_with_no_row_is_recorded")
ONBID_FIRST_LOAD = ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                    "an_onbid_object_is_the_first_append_into_each_empty_table")
FILE_DATA_FIRST_LOAD = ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                        "a_file_data_edition_is_the_first_append_into_each_empty_table")
FACTORY_FIRST_LOAD = ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                      "a_registered_factory_edition_is_the_first_append_into_the_empty_table")
COMPLEX_BOUNDARY_FIRST_LOAD = ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests/"
                               "complex_boundary_first_load.rs::"
                               "a_complex_boundary_file_is_the_first_append_into_the_empty_table")
REGISTRY_FIRST_LOAD = ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                       "a_parcel_registry_step_is_the_first_append_into_the_empty_table")
HISTORY_FIRST_LOAD = ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                      "a_parcel_number_change_file_is_the_first_append_into_the_empty_table")
COURT_AUCTION_FIRST_LOAD = ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                            "a_court_auction_object_is_the_first_append_into_each_empty_table")
CROSSWALK_FIRST_LOAD = ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                        "a_crosswalk_build_is_the_first_append_into_the_empty_table")
# A table whose job writes it its own way: the test that loads its empty table, as module.Class.method.
OWN_WRITERS = {
    "silver.industrial_complex_boundary": COMPLEX_BOUNDARY_FIRST_LOAD,
    "silver.administrative_boundary": "test_silver_first_load_iceberg.AdministrativeBoundariesFirstLoadTest."
                                        "test_the_first_snapshot_into_an_empty_table_is_one_commit",
    "silver.map_edit_ledger": "test_silver_first_load_iceberg.MapEditLedgerFirstLoadTest."
                              "test_the_first_edits_into_an_empty_ledger_are_appended_once",
    "silver.building_register_apartment_price_versions": "test_vintage_versions_iceberg.VintageVersionsIcebergTest."
                                                         "test_both_tables_migrate_with_parity_and_a_second_run_appends_nothing",
    "silver.unit_official_price_versions": "test_vintage_versions_iceberg.VintageVersionsIcebergTest."
                                           "test_both_tables_migrate_with_parity_and_a_second_run_appends_nothing",
    # Written by the publisher's own Iceberg append, not by Spark (root ADR-0560): DuckDB stages the rows
    # and `lakehouse_data_commit` appends them. Its first append into the empty table is a Rust test on a
    # real Iceberg table of this contract, named as rust:<file under the platform>::<test function>.
    "silver.parcel_lineage": "rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                             "duckdb_staged_rows_are_appended_with_their_record_and_read_back",
    # The ILIS notice Silver load's two tables, appended by the publisher the same way (root ADR-0559).
    "silver.industrial_complex_notice_detail": NOTICE_FIRST_LOAD,
    "silver.industrial_complex_notice_attachment": NOTICE_FIRST_LOAD,
    # The industrial land sale notice Silver load's two tables, the same test (root ADR-0603).
    "silver.industrial_land_sale_notice_fetch_attempt": NOTICE_FIRST_LOAD,
    "silver.industrial_land_sale_notice_attachment": NOTICE_FIRST_LOAD,
    # The FLOOR cycle's whole-edition load (run-building-register-floor-cycle), appended by the publisher (root ADR-0599).
    "silver.building_register_floors": ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                                        "a_floor_edition_is_the_first_append_into_the_empty_table"),
    # The industrial-complex Silver load (load-industrial-complex-silver), appended by the publisher (root ADR-0559).
    "silver.industrial_complex": ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                                    "an_industrial_complex_export_is_the_first_append_into_the_empty_table"),
    # The 차세대 온비드 Silver load's eight tables, appended by the publisher the same way (root ADR-0559).
    "silver.onbid_real_estate_item": ONBID_FIRST_LOAD,
    "silver.onbid_item_bid_result": ONBID_FIRST_LOAD,
    "silver.onbid_real_estate_item_photo": ONBID_FIRST_LOAD,
    "silver.onbid_real_estate_item_detail": ONBID_FIRST_LOAD,
    "silver.onbid_item_bid_info": ONBID_FIRST_LOAD,
    "silver.onbid_announcement": ONBID_FIRST_LOAD,
    "silver.onbid_announcement_bid_result": ONBID_FIRST_LOAD,
    "silver.onbid_announcement_detail": ONBID_FIRST_LOAD,
    # The data.go.kr file data Silver load's fourteen tables, appended by the publisher the same way (root ADR-0559).
    "silver.highway_access_point": FILE_DATA_FIRST_LOAD,
    "silver.administrative_dong_household": FILE_DATA_FIRST_LOAD,
    "silver.administrative_dong_population": FILE_DATA_FIRST_LOAD,
    "silver.railway_station": FILE_DATA_FIRST_LOAD,
    "silver.port": FILE_DATA_FIRST_LOAD,
    "silver.airport": FILE_DATA_FIRST_LOAD,
    "silver.commercial_district": FILE_DATA_FIRST_LOAD,
    "silver.administrative_dong_to_legal_dong": FILE_DATA_FIRST_LOAD,
    "silver.school_location": FILE_DATA_FIRST_LOAD,
    "silver.university": FILE_DATA_FIRST_LOAD,
    "silver.subway_station": FILE_DATA_FIRST_LOAD,
    "silver.standard_land_price": FILE_DATA_FIRST_LOAD,
    "silver.elevator_installation": FILE_DATA_FIRST_LOAD,
    "silver.knowledge_industry_center": FILE_DATA_FIRST_LOAD,
    # The registered factories, appended by the publisher the same way (root ADR-0559).
    "silver.registered_factory": FACTORY_FIRST_LOAD,
    # The parcel id registry, appended by the publisher the same way (root ADR-0559).
    "silver.parcel_registry": REGISTRY_FIRST_LOAD,
    # The official parcel number changes, appended by the publisher the same way (root ADR-0559).
    "silver.parcel_number_change_history": HISTORY_FIRST_LOAD,
    # The lineage stewardship lane's crosswalk builds (root ADR-0635).
    "silver.sigungu_crosswalk": CROSSWALK_FIRST_LOAD,
    # The lineage lane's relation lines of the land movement history (root ADR-0645 §2).
    "silver.land_transfer_relation": ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests.rs::"
                                      "a_relation_build_is_the_first_append_into_the_empty_table"),
    # The lineage lane's run markers, one per bundle and derivation (root ADR-0645, 2026-12-09 addendum).
    "silver.parcel_lineage_run": ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests/lineage_run_first_load.rs::"
                                  "a_lineage_run_marker_is_the_first_append_into_the_empty_table"),
    # The 법정동 code tables, Silver since the root switch (root ADR-0635): the snapshot load and the pairing.
    "silver.legal_dong_code": ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/tests/"
                               "legal_dong_first_load.rs::a_legal_dong_code_table_is_the_first_append_into_the_empty_table"),
    "silver.legal_dong_code_change": ("rust:crates/publisher/foundation-publisher-silver/src/duckdb_parquet_stage/"
                                      "tests/legal_dong_first_load.rs::"
                                      "a_legal_dong_pairing_is_the_first_append_into_the_empty_change_table"),
    # The 법원경매정보 tables the publisher's DuckDB load appends (root ADR-0559).
    "silver.court_auction_code": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_appraisal_report": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_appraisal_report_fetch_attempt": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_sale_specification_fetch_attempt": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_dividend_notice": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_dividend_property": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_sale_notice": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_sale_notice_item": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_case": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_related_case": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_case_property": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_case_party": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_case_document_fetch_attempt": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_survey": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_survey_property": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_appraisal": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_case_filing": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_case_delivery": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_survey_tenant": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_item_photo": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_item_spec": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_item_schedule": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_item_property": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_item_annex": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_appraisal_point": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_item_detail": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_item": COURT_AUCTION_FIRST_LOAD,
    "silver.court_auction_sale_result": COURT_AUCTION_FIRST_LOAD,
}
RUST_TEST = "rust:"


def silver_refresh_lanes(contracts_dir=CONTRACTS):
    """{table: silver_refresh block} of every lane: a hand lane's contract and a HUB family's entries
    (root ADR-0551: `silver.<id>`, the family's load)."""
    lanes = {}
    for path in sorted(contracts_dir.glob("*-source-objects.json")):
        block = json.loads(path.read_text(encoding="utf-8")).get("silver_refresh") or {}
        if block.get("table"):
            lanes[block["table"]] = block
    for path in sorted(contracts_dir.glob("hub-lane-family-*.v1.json")):
        family = json.loads(path.read_text(encoding="utf-8"))
        for lane, entry in family["lanes"].items():
            table = "silver." + lane.replace("-", "_")
            lanes[table] = {"table": table, "load": entry.get("load", family["defaults"]["load"])}
    return lanes


def first_load_cases(contracts, graph, refresh_lanes, read_job, own=OWN_WRITERS):
    """{table: case} for every Silver table, or ValueError naming the tables that fit no case."""
    declared = {name for name in contracts if name.startswith("silver.")}
    nodes = {node["table_name"]: node["id"] for node in graph["nodes"] if node["type"] == "silver_table"}
    problems = [f"{name}: a contract and no pipeline-graph node" for name in sorted(declared - set(nodes))]
    problems += [f"{name}: a pipeline-graph node and no contract" for name in sorted(set(nodes) - declared)]
    problems += [f"{name}: OWN_WRITERS names a table no contract declares" for name in sorted(set(own) - declared)]
    cases = {}
    for table in sorted(declared & set(nodes)):
        jobs = sorted({via for edge in graph["edges"] if edge["to"] == nodes[table]
                       for via in edge.get("via", []) if via.startswith(JOBS) and via.endswith(".py")})
        sources = [read_job(job) for job in jobs]
        if table in refresh_lanes:
            cases[table] = "release"
        elif table in own:
            cases[table] = "own"
        elif shared := next((case for case, call in SHARED_WRITERS if any(call in s for s in sources)), None):
            cases[table] = shared
        elif not any(edge["to"] == nodes[table] and edge.get("via") for edge in graph["edges"]):
            cases[table] = "none"
        else:
            problems.append(f"{table}: written by {jobs or 'a non-Spark writer'} with no first-load case; "
                            "write it through a shared writer or name its first-load test in OWN_WRITERS")
    if problems:
        raise ValueError("Silver lanes without a first-load case (root ADR-0389):\n" + "\n".join(problems))
    return cases


def the_cases():
    return first_load_cases(json.loads(LAKEHOUSE_CONTRACTS.read_text(encoding="utf-8"))["contracts"],
                            json.loads(PIPELINE_GRAPH.read_text(encoding="utf-8")), silver_refresh_lanes(),
                            lambda job: (REPOSITORY / job).read_text(encoding="utf-8"))


class FirstLoadCaseTableTest(unittest.TestCase):
    """No Spark: every Silver table has a first-load case, and each named test exists."""

    def test_every_silver_lane_has_a_first_load_case(self):
        cases = the_cases()
        self.assertGreaterEqual(len(cases), 42)
        self.assertEqual({t for t, c in cases.items() if c == "release"}, set(silver_refresh_lanes()))
        self.assertIn("silver.land_ownership", {t for t, c in cases.items() if c == "release"})

    def test_a_lane_release_is_one_append_that_creates_its_table_and_compares_with_an_empty_main(self):
        """#986 put a new table's first batch on main before its release was whole. A lane's release is now
        one commit of the publisher (root ADR-0599): the table is created on that commit, and a table with no
        snapshot is compared as empty, so every key of the release is new. The commit itself appends into an
        empty table in the Rust first-append tests OWN_WRITERS names."""
        release = (AREA / "crates/publisher/foundation-publisher-silver/src/remote_lakehouse_job/silver_refresh/"
                   "duckdb_release.rs").read_text(encoding="utf-8")
        self.assertIn("committer.create_table_if_absent(table_contract)", release)
        self.assertIn('None => format!("(SELECT * FROM {copied} WHERE false)")', release)
        self.assertIn(".append_at_head_recording(", release)

    def test_each_own_writer_names_a_runtime_test_that_exists(self):
        import ast

        for table, target in OWN_WRITERS.items():
            with self.subTest(table=table):
                if target.startswith(RUST_TEST):
                    path, function = target.removeprefix(RUST_TEST).split("::")
                    source = (AREA / path).read_text(encoding="utf-8")
                    self.assertIn(f"async fn {function}(", source, target)
                    # A real Iceberg table of this contract (the library's catalog over local files), and
                    # the first snapshot of it: the append has no parent.
                    self.assertIn("MemoryCatalogBuilder", source, f"{target} runs on real Iceberg")
                    self.assertIn(f'contract("{table}")', source, f"{target} loads this table")
                    body = source[source.index(f"async fn {function}("):]
                    self.assertIn("(None, ", body[:body.index("\n}\n")], f"{target} appends into the empty table")
                    continue
                module, cls, method = target.split(".")
                tree = ast.parse((Path(__file__).parent / f"{module}.py").read_text(encoding="utf-8"))
                found = [node for node in tree.body if isinstance(node, ast.ClassDef) and node.name == cls]
                self.assertTrue(found, target)
                self.assertIn(method, [f.name for f in found[0].body if isinstance(f, ast.FunctionDef)], target)
                self.assertIn("RUN_ICEBERG_TESTS", ast.unparse(found[0]), f"{target} runs on real Iceberg")

    def synthetic(self, via_source, refresh=None, own=None, edges=True):
        contracts = {"silver.synthetic_lane": {}}
        graph = {"nodes": [{"id": "silver-synthetic", "type": "silver_table", "table_name": "silver.synthetic_lane"}],
                 "edges": [{"to": "silver-synthetic", "via": [JOBS + "synthetic.py"]}] if edges else []}
        return first_load_cases(contracts, graph, refresh or {}, lambda _job: via_source, own or {})

    def test_a_lane_whose_writer_fits_no_case_is_refused(self):
        with self.assertRaisesRegex(ValueError, "silver.synthetic_lane: written by"):
            self.synthetic("spark.sql('INSERT INTO silver.synthetic_lane SELECT * FROM staged')")
        self.assertEqual(self.synthetic("x = append_source_object(spark, frame)"), {"silver.synthetic_lane": "object"})
        self.assertEqual(self.synthetic("INSERT INTO", own={"silver.synthetic_lane": "t.C.m"}),
                         {"silver.synthetic_lane": "own"})
        self.assertEqual(self.synthetic("", edges=False), {"silver.synthetic_lane": "none"})

    def test_a_lane_declared_in_one_place_only_is_refused(self):
        with self.assertRaisesRegex(ValueError, "a contract and no pipeline-graph node"):
            first_load_cases({"silver.synthetic_lane": {}}, {"nodes": [], "edges": []}, {}, lambda _job: "")
        with self.assertRaisesRegex(ValueError, "a pipeline-graph node and no contract"):
            first_load_cases({}, {"nodes": [{"id": "s", "type": "silver_table", "table_name": "silver.synthetic_lane"}],
                                  "edges": []}, {}, lambda _job: "")


def value(column, kind, n):
    if column == "pnu":
        return f"99999101001{n:04d}0000"
    if kind == "string":
        return f"{column}-{n}"
    if kind in ("int", "long"):
        return n
    if kind == "double":
        return float(n)
    if kind == "boolean":
        return True
    if kind.startswith("decimal("):
        return Decimal(n)
    if kind == "array<string>":
        return [f"{column}-{n}"]
    if kind == "binary":
        return bytearray(f"{column}-{n}".encode())
    if kind == "date":
        return date(2099, 1, 1)
    if kind == "timestamp":
        return datetime(2099, 1, 1, tzinfo=timezone.utc)
    raise AssertionError(f"no synthetic {kind}")


def session(name):
    from pyspark.sql import SparkSession

    directory = tempfile.TemporaryDirectory()
    spark = (SparkSession.builder.master("local[2]").appName(name)
             .config("spark.sql.extensions", "org.apache.iceberg.spark.extensions.IcebergSparkSessionExtensions")
             .config("spark.sql.catalog.proof", "org.apache.iceberg.spark.SparkCatalog")
             .config("spark.sql.catalog.proof.type", "hadoop")
             .config("spark.sql.catalog.proof.warehouse", directory.name)
             .config("spark.sql.shuffle.partitions", "2")
             .config("spark.sql.session.timeZone", "UTC")
             .config("spark.ui.enabled", "false")
             .getOrCreate())
    spark.sparkContext.setLogLevel("ERROR")
    spark.sql("CREATE NAMESPACE IF NOT EXISTS proof.silver")
    return spark, directory


def tables_of(case):
    return sorted(table for table, found in the_cases().items() if found == case)


def target(table):
    name = table.split(".", 1)[1]
    return f"`proof`.`silver`.`{name}`", f"proof.silver.{name}"


def frame(spark, contract, obj, numbers):
    """Rows of one source object: its load identity in the contract's column, every column filled."""
    from platform_contracts import column_names, create_table_columns_sql

    load, latest = contract["load"], contract.get("current_row_latest") or {}
    kinds = {c["name"]: c["logical_type"] for c in contract["columns"]}
    rows = []
    for n in numbers:
        row = []
        for column in column_names(contract):
            if column == load.get("column"):
                prefix, separator = load.get("object_prefix") or "", load.get("object_suffix_separator")
                row.append(f"{prefix}{obj}{separator}{n}" if separator else f"{prefix}{obj}")
            elif column == latest.get("removal_column"):
                row.append(None)
            else:
                row.append(value(column, kinds[column], n))
        rows.append(tuple(row))
    return spark.createDataFrame(rows, " ".join(create_table_columns_sql(contract, indent=0).split()))


def main_snapshots(spark, table):
    import lakehouse_ingest as ingest

    return ingest.ref_lineage(spark, table, ingest.MAIN)


@unittest.skipUnless(os.getenv("RUN_ICEBERG_TESTS") == "1", "requires the pinned Iceberg runtime")
class ObjectFirstLoadTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.spark, cls.directory = session("silver-first-load-object")

    @classmethod
    def tearDownClass(cls):
        cls.spark.stop()
        cls.directory.cleanup()

    def test_every_object_lane_commits_each_first_object_once(self):
        import lakehouse_ingest as ingest
        from platform_contracts import column_names, ensure_contract_table, load_lakehouse_contract

        lanes = tables_of("object")
        self.assertIn("silver.real_transaction", lanes)
        for contract_name in lanes:
            with self.subTest(table=contract_name):
                table, unquoted = target(contract_name)
                contract = load_lakehouse_contract(contract_name)
                self.spark.sql(f"DROP TABLE IF EXISTS {table}")
                ensure_contract_table(self.spark, table, contract)
                columns = column_names(contract)
                with_rows = frame(self.spark, contract, "bronze/first-a.json.gz", [1, 2])
                self.assertTrue(ingest.append_source_object(self.spark, with_rows, columns, table, "bronze/first-a.json.gz", contract_table=contract_name))
                # An object with nothing new is still recorded, so it is not fetched again.
                self.assertTrue(ingest.append_source_object(self.spark, with_rows.limit(0), columns, table, "bronze/first-b.json.gz", contract_table=contract_name))
                self.assertEqual(set(ingest.read_ingested_objects(self.spark, table, unquoted)),
                                 {"bronze/first-a.json.gz", "bronze/first-b.json.gz"})
                self.assertEqual(len(main_snapshots(self.spark, table)), 2, "one commit per object")
                self.assertFalse(ingest.append_source_object(self.spark, with_rows, columns, table, "bronze/first-a.json.gz", contract_table=contract_name))
                self.assertEqual(self.spark.table(table).count(), 2)


@unittest.skipUnless(os.getenv("RUN_ICEBERG_TESTS") == "1", "requires the pinned Iceberg runtime")
class BatchFirstLoadTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.spark, cls.directory = session("silver-first-load-batch")

    @classmethod
    def tearDownClass(cls):
        cls.spark.stop()
        cls.directory.cleanup()

    def test_every_batch_lane_commits_its_first_batch_once(self):
        import lakehouse_ingest as ingest
        from platform_contracts import column_names, ensure_contract_table, load_lakehouse_contract

        lanes = tables_of("batch")
        self.assertIn("silver.parcel_boundary", lanes)
        for contract_name in lanes:
            with self.subTest(table=contract_name):
                table, unquoted = target(contract_name)
                contract = load_lakehouse_contract(contract_name)
                self.spark.sql(f"DROP TABLE IF EXISTS {table}")
                ensure_contract_table(self.spark, table, contract)
                columns = column_names(contract)
                batch = frame(self.spark, contract, "bronze/first-a.zip", [1, 2])
                first = ingest.append_batch_once(self.spark, batch, columns, table, contract_name)
                self.assertTrue(first["appended"])
                self.assertEqual(first["ref"], ingest.MAIN)
                self.assertEqual(len(main_snapshots(self.spark, table)), 1, "the first batch is one commit")
                self.assertTrue(set(first["record_ids"]) <= set(ingest.read_ingested_objects(self.spark, table, unquoted)))
                self.assertFalse(ingest.append_batch_once(self.spark, batch, columns, table, contract_name)["appended"])
                self.assertEqual(self.spark.table(table).count(), 2)


@unittest.skipUnless(os.getenv("RUN_ICEBERG_TESTS") == "1", "requires the pinned Iceberg runtime")
class MapEditLedgerFirstLoadTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.spark, cls.directory = session("silver-first-load-map-edit-ledger")

    @classmethod
    def tearDownClass(cls):
        cls.spark.stop()
        cls.directory.cleanup()

    def test_the_first_edits_into_an_empty_ledger_are_appended_once(self):
        import served_gold_common as common

        table = common.ensure_table(self.spark, "`proof`.`silver`.`map_edit_ledger`", "proof", "silver",
                                    common.LEDGER_CONTRACT)
        edits = [{"unit": "complex", "change_seq": seq, "feature_id": f"99999-{seq}", "op": "delete",
                  "geometry_geojson": None, "geometry_wkb_hex": None, "geometry_srid": 4326,
                  "geometry_checksum_sha256": None, "properties_json": "{}", "editor": "synthetic",
                  "edited_at": "2099-01-01T00:00:00Z"} for seq in (1, 2)]
        now = datetime(2099, 1, 2, tzinfo=timezone.utc)
        unpinned = list  # the pin needs a served Gold; this proof has none, so every pin stays empty
        appended, ledger = common.append_to_ledger(self.spark, table, "complex", edits, "batch-1", now, unpinned)
        self.assertEqual((appended, len(ledger)), (2, 2))
        self.assertEqual(common.append_to_ledger(self.spark, table, "complex", edits, "batch-2", now, unpinned)[0], 0)
        self.assertEqual(len(main_snapshots(self.spark, table)), 1, "the first edits are one commit")


class _KeptSession:
    """The test's session, handed to a job that stops its own when it is done."""

    def __init__(self, spark):
        self._spark = spark

    def __getattr__(self, name):
        return getattr(self._spark, name)

    def stop(self):
        pass


@unittest.skipUnless(os.getenv("RUN_ICEBERG_TESTS") == "1", "requires the pinned Iceberg runtime")
class AdministrativeBoundariesFirstLoadTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.spark, cls.directory = session("silver-first-load-administrative-boundaries")

    @classmethod
    def tearDownClass(cls):
        cls.spark.stop()
        cls.directory.cleanup()

    def test_the_first_snapshot_into_an_empty_table_is_one_commit(self):
        import administrative_boundaries_handoff_to_silver as job

        square = [[[127.1231, 36.1231], [127.1234, 36.1231], [127.1234, 36.1234], [127.1231, 36.1234], [127.1231, 36.1231]]]
        geojson = {"type": "FeatureCollection", "features": [
            {"type": "Feature", "geometry": {"type": "Polygon", "coordinates": square},
             "properties": {"EMD_CD": "99999101", "EMD_NM": "합성동", "SIGUNGU_CD": "99999", "SIGUNGU_NM": "합성구"}}]}
        builder = mock.MagicMock()
        for chained in ("appName", "config", "master"):
            getattr(builder, chained).return_value = builder
        builder.getOrCreate.return_value = _KeptSession(self.spark)
        with tempfile.TemporaryDirectory() as tmp, \
                mock.patch.object(job, "load_pyspark", return_value=SimpleNamespace(builder=builder)), \
                mock.patch.object(job, "apply_catalog_settings", side_effect=lambda b, _catalog: b), \
                mock.patch.object(job, "assert_catalog_env"):
            source = Path(tmp) / "merged.geojson"
            source.write_text(json.dumps(geojson), encoding="utf-8")
            self.assertEqual(job.main(["--input", str(source), "--source-snapshot-id", "vworldkr__boundary_emd-99999",
                                       "--source-record-id", "bronze/first.zip", "--iceberg-catalog-name", "proof",
                                       "--allow-non-smoke-write"]), 0)
        table = "`proof`.`silver`.`administrative_boundary`"
        self.assertEqual(self.spark.table(table).count(), 1)
        self.assertEqual(len(main_snapshots(self.spark, table)), 1, "the first snapshot is one commit")


if __name__ == "__main__":
    unittest.main()
