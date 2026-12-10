"""Run with RUN_SPARK_TESTS=1 in the pinned Spark 3.5.6 container."""
import json
import os
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "jobs"))


@unittest.skipUnless(os.environ.get("RUN_SPARK_TESTS") == "1", "requires the pinned Spark runtime")
class UnitPriceHistorySparkTest(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        from pyspark.sql import SparkSession, functions as F
        import building_panel_silver_to_gold as gold
        cls.F, cls.gold = F, gold
        cls.spark = (SparkSession.builder.master("local[2]").appName("unit-reference-date-fixture")
                     .config("spark.sql.shuffle.partitions", "2")
                     .config("spark.ui.enabled", "false").getOrCreate())
        cls.spark.sparkContext.setLogLevel("ERROR")
        cls.pnu = "9999900000100000000"
        # The composed prices (root ADR-0317 2026-12-10 addendum, `unit_official_price_stage`): each
        # (unit, reference date)'s confirmed notice under its exclusive unit's PNU, one vintage.
        cls.prices = cls.spark.createDataFrame([
            ("UNIT-1", cls.pnu, "101동", "101호", "20100101", 36000000),
            ("UNIT-1", cls.pnu, "101동", "101호", "20100601", 35000000),
            ("UNIT-2", cls.pnu, "101동", "102호", "20100601", 100),
        ], "mgm_bldrgst_pk string,pnu string,dong_name string,ho_name string,base_date string,price_won long") \
            .withColumn("sido", F.lit("99")).withColumn("vintage", F.lit("209906")) \
            .withColumn("source_snapshot_id", F.lit("synthetic-source-a")) \
            .withColumn("source_record_id", F.lit("unit-official-price/base-date-v2/99/fixture")) \
            .withColumn("ingested_at_utc", F.lit("2099-06-02 00:00:00").cast("timestamp")) \
            .withColumn("row_state", F.lit(None).cast("string"))
        cls.units = cls.spark.createDataFrame([
            (cls.pnu, "UNIT-1", "BLDG-1", "", "101동", "101호", "101호", 1, "above_ground"),
            (cls.pnu, "UNIT-2", None, "", "101동", "102호", "102호", 1, "above_ground"),
        ], "pnu string,mgm_bldrgst_pk string,building_mgm_bldrgst_pk string,dong_join_name string,"
           "dong_name_raw string,unit_label_ko string,unit_name_raw string,floor_number int,floor_kind string")
        cls.units = (cls.units.withColumn("unit_row_id", F.concat(F.lit("synthetic-row:"), F.col("mgm_bldrgst_pk")))
                     .withColumn("building_link_method", F.when(F.col("building_mgm_bldrgst_pk").isNotNull(), F.lit("parent_key")).otherwise(F.lit("unresolved")))
                     .withColumn("building_link_source_record_id", F.lit("synthetic-basis#line=1"))
                     .withColumn("building_link_input_sha256", F.lit("a" * 64))
                     .withColumn("building_link_reason", F.lit(None).cast("string"))
                     .withColumn("normalization_application_id", F.lit(None).cast("string")))
        cls.titles = cls.spark.createDataFrame([
            # No names: the shared fixture's documents (and the golden packs) stay as they were.
            (cls.pnu, "BLDG-1", "03000", "  ", None, None, 0.0, None, 0, None),
        ], "pnu string,mgm_bldrgst_pk string,purpose_code_raw string,purpose_name_raw string,"
           "structure_code_raw string,structure_name_raw string,floor_area_m2 double,ground_floor_count int,basement_floor_count int,approval_year int")
        cls.areas = cls.spark.createDataFrame([
            ("AREA-1", "UNIT-1", "exclusive", 50.0, "공장", "", "above_ground"),
        ], "area_row_id string,mgm_bldrgst_pk string,area_kind string,area_m2 double,"
           "usage_name_raw string,structure_name_raw string,floor_kind string")
        cls.floors = cls.spark.createDataFrame([
            # The natural floor id (root ADR-0331): BLDG-1, 지상(20), 1층, first occurrence.
            ("BLDG-1", "building-register-floor:nk1:8fa16ea5e062fe48024599c8114e720c", "above_ground", 1, 1, "1층"),
        ], "mgm_bldrgst_pk string,floor_row_id string,floor_kind string,floor_number int,"
           "floor_index int,floor_display_ko string")

    @classmethod
    def tearDownClass(cls):
        cls.spark.stop()

    def test_silver_parquet_to_gold_matches_shared_rust_fixture(self):
        from platform_contracts import column_names, load_lakehouse_contract, spark_sql_type
        contract = load_lakehouse_contract(self.gold.PRICE_SOURCE)
        self.assertEqual(tuple(self.prices.columns), column_names(contract))
        actual_types = dict(self.prices.dtypes)
        for column in contract["columns"]:
            self.assertEqual(actual_types[column["name"]], spark_sql_type(column["logical_type"]).lower())
        with tempfile.TemporaryDirectory() as temp:
            # An older vintage's versions of the same (unit, date)s stay in the table; they are not current.
            older = (self.prices.withColumn("source_snapshot_id", self.F.lit("older-source"))
                     .withColumn("vintage", self.F.lit("209905"))
                     .withColumn("ingested_at_utc", self.F.lit("2099-05-02 00:00:00").cast("timestamp"))
                     .withColumn("price_won", self.F.col("price_won") + 7))
            self.prices.unionByName(older).write.parquet(temp + "/unit_official_price")
            args = SimpleNamespace(input_mode="parquet", input_root=temp)
            prices = self.gold.read_source(self.spark, args, self.gold.PRICE_SOURCE, {})
            self.assertEqual(self.gold.assert_single_snapshot(prices, self.gold.PRICE_SOURCE), "synthetic-source-a")
            self.assertEqual(prices.count(), 3, "each (unit, date) once, its newest vintage")
            frames = {self.gold.PRICE_SOURCE: prices, self.gold.UNIT_SOURCE: self.units,
                      self.gold.TITLE_SOURCE: self.titles, self.gold.AREA_SOURCE: self.areas,
                      self.gold.FLOOR_SOURCE: self.floors}
            frame = self.gold.build_gold_panel_frame(frames, "synthetic-source-a", "2099-01-01T00:00:00Z", {})
            row = frame.first().asDict()
            fixture = Path(__file__).parent / "fixtures" / "building_panel_gold_row.json"
            if os.environ.get("UPDATE_BUILDING_PRICE_FIXTURE") == "1":
                fixture.write_text(json.dumps(row, ensure_ascii=False, indent=2) + "\n", encoding="utf-8")
            self.assertEqual(row, json.loads(fixture.read_text(encoding="utf-8")))
            # A blank or absent register name is null beside its code, never the code itself.
            building = json.loads(row["buildings_json"])[0]
            self.assertEqual((building["purpose_code"], building["purpose_name"]), ("03000", None))
            self.assertEqual((building["structure_code"], building["structure_name"]), (None, None))
            self.assertEqual(json.loads(row["buildings_json"])[0]["units"][0]["official_price_history"], [
                {"base_date": "20100601", "price_won": 35000000},
                {"base_date": "20100101", "price_won": 36000000},
            ])
            self.assertEqual(json.loads(row["unlinked_units_json"])[0]["official_price_history"], [
                {"base_date": "20100601", "price_won": 100},
            ])

    def test_the_registers_names_travel_beside_its_codes(self):
        titles = self.spark.createDataFrame([
            (self.pnu, "BLDG-1", "03000", " 공장 ", "21", "철근콘크리트구조", 0.0, None, 0, None),
        ], self.titles.schema)
        frames = {self.gold.PRICE_SOURCE: self.prices, self.gold.UNIT_SOURCE: self.units,
                  self.gold.TITLE_SOURCE: titles, self.gold.AREA_SOURCE: self.areas,
                  self.gold.FLOOR_SOURCE: self.floors}
        row = self.gold.build_gold_panel_frame(frames, "synthetic-source-a", "2099-01-01T00:00:00Z", {}).first()
        building = json.loads(row.buildings_json)[0]
        self.assertEqual((building["purpose_code"], building["purpose_name"]), ("03000", "공장"))
        self.assertEqual((building["structure_code"], building["structure_name"]), ("21", "철근콘크리트구조"))

    def test_the_panel_reads_each_unit_dates_newest_vintage(self):
        # Root ADR-0317 2026-12-10 addendum: a vintage appends only the (unit, date)s it changed and
        # a removal marker for each it no longer holds; the panel reads the current rows.
        newer = (self.prices.withColumn("source_snapshot_id", self.F.lit("synthetic-source-b"))
                 .withColumn("vintage", self.F.lit("209907"))
                 .withColumn("ingested_at_utc", self.F.lit("2099-07-02 00:00:00").cast("timestamp")))
        changed = newer.where("mgm_bldrgst_pk = 'UNIT-1' AND base_date = '20100601'") \
            .withColumn("price_won", self.F.col("price_won") + 1)
        removed = newer.where("mgm_bldrgst_pk = 'UNIT-2'").withColumn("price_won", self.F.lit(None).cast("long")) \
            .withColumn("row_state", self.F.lit("removed"))
        with tempfile.TemporaryDirectory() as temp:
            self.prices.unionByName(changed).unionByName(removed).write.parquet(temp + "/unit_official_price")
            args = SimpleNamespace(input_mode="parquet", input_root=temp)
            prices = self.gold.read_source(self.spark, args, self.gold.PRICE_SOURCE, {})
            self.assertEqual(sorted((r.mgm_bldrgst_pk, r.base_date, r.price_won, r.vintage) for r in prices.collect()), [
                ("UNIT-1", "20100101", 36000000, "209906"),
                ("UNIT-1", "20100601", 35000001, "209907"),
            ])
            self.assertEqual(self.gold.assert_single_snapshot(prices, self.gold.PRICE_SOURCE), "synthetic-source-b")

    def test_duplicate_dates_invalid_dates_and_negative_values_fail_closed(self):
        titles = self.titles.withColumn("id", self.gold.canonical_id("building", self.F.col("mgm_bldrgst_pk")))
        invalid_frames = [
            self.prices.unionByName(self.prices),
            self.prices.withColumn("base_date", self.F.lit("2010-01-01")),
            self.prices.withColumn("base_date", self.F.lit(None).cast("string")),
            self.prices.withColumn("price_won", self.F.lit(-1)),
        ]
        for index, prices in enumerate(invalid_frames):
            with self.subTest(case=index), self.assertRaises(ValueError):
                self.gold.build_units(self.units, titles, self.areas, prices)


if __name__ == "__main__":
    unittest.main()
