"""The one question of the building titles no lot holds (orchestration/foundation_dagster/unplaced_titles.py; deleted with
it). Its numbers are synthetic."""

import json
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import contract_check, unplaced_titles

DONG = "9999910101"


def number(lot, ledger=1):
    return f"{DONG}{ledger}{lot:04d}0000"


# Lots 1 and 2 stand. {the lot a title writes: the entries of its ledger page, oldest first}.
ENTRIES = {number(3): [("40", "지목변경", "2001-01-01"), ("31", "2번과 합병되어 말소", "2010-01-01"),
                       ("50", "옛군에서 행정구역명칭변경", "2015-01-01")],
           number(4): [("31", "9번과 합병되어 말소", "2010-01-01")], number(9): [("31", "1번과 합병되어 말소", "2012-01-01")],
           number(5, 2): [("11", "1번으로 등록전환되어 말소", "2010-01-01")],
           number(1): [("10", "산 5번에서 등록전환", "2010-01-01"), ("20", "분할되어 본번에 -1을 부함", "2010-01-01")],
           number(2): [("30", "10, 산 11번과 합병", "2011-01-01"), ("10", "산 12번에서 등록전환", "2012-01-01")],
           number(7): [("51", "옛군에서 행정관할구역변경", "2015-01-01")], number(8): [("63", "구획정리되어 폐쇄", "2015-01-01")]}
# (key, the lot it writes, purpose, floor area, approval)
TITLES = [("t2", number(2), "17000", 100.0, "20000101"), ("t3", number(3), " 17000", 100.0, "2000-01-01"),
          ("t3b", number(3), "18000", 50.0, "20000101"), ("t4", number(4), "18000", 30.0, "19900101"),
          ("t5", number(5, 2), "01000", 0.0, ""), ("t6", number(6), "01000", 10.0, "19900101"),
          ("t7", number(7), "01000", 70.0, "19900101"), ("t8", number(8), "01000", 80.0, "19900101"),
          # Their own pages say nothing: the page of lot 2 does.
          ("t10", number(10), "18000", 20.0, "19900101"), ("t11", number(11, 2), "01000", 20.0, "19900101"),
          ("t12", number(12, 2), "01000", 20.0, "19900101")]


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class ATitleNoLotHoldsSaysWhereItsLandWent(unittest.TestCase):
    def test_a_title_follows_its_lot_to_the_one_that_stands(self):
        engine = duckdb.connect()
        engine.execute(f"""ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.gold; CREATE SCHEMA lakehouse.silver;
CREATE TABLE lakehouse.silver.building_register_title (mgm_bldrgst_pk VARCHAR, pnu VARCHAR, purpose_code_raw VARCHAR,
  floor_area_m2 DOUBLE, approval_date_raw VARCHAR, valid_from_utc TIMESTAMP, ingested_at_utc TIMESTAMP, row_state VARCHAR);
CREATE TABLE lakehouse.gold.place_number AS SELECT unnest(['{number(1)}', '{number(2)}']) AS pnu, pnu AS place_id,
  1 AS version_seq, NULL::VARCHAR AS row_state;
CREATE TABLE lakehouse.silver.land_transfer_history (pnu VARCHAR, reason_code VARCHAR, reason VARCHAR, moved_at VARCHAR,
  transfer_history_seq BIGINT, erased_at VARCHAR, row_state VARCHAR);
CREATE TABLE lakehouse.silver.legal_dong_code_current AS SELECT '{DONG}' AS code, code AS current_code, 'current' AS status, 0 AS hops;
CREATE TABLE lakehouse.silver.parcel_lineage AS SELECT '{number(5, 2)}' AS predecessor_pnu, 'official' AS grade;
CREATE TABLE lakehouse.silver.land_forest_ledger AS SELECT '{number(5, 2)}' AS pnu, '2009-01-01' AS data_reference_date;
CREATE TABLE lakehouse.silver.building_register_closed_main AS SELECT 't6' AS mgmt_key, '{number(6)}' AS pnu, '01000' AS main_purps_cd,
  '10' AS tot_area, '19900101' AS use_apr_day, '1' AS vintage, NULL::TIMESTAMP AS ingested_at_utc, NULL::VARCHAR AS row_state;
CREATE TABLE lakehouse.silver.building_permit_demolition_loss AS SELECT * FROM (VALUES
  ('r7', '{number(7)}', '70', '2020-01-01'), ('r1', '{number(1)}', '30', '2020-01-01'), ('r8', '{number(8)}', '80', '1980-01-01'))
  AS r(mgmt_key, pnu, total_floor_area_m2, demolition_loss_date), (SELECT NULL::VARCHAR AS demolition_end_date, '1' AS vintage,
  NULL::TIMESTAMP AS ingested_at_utc, NULL::VARCHAR AS row_state);""")
        engine.executemany("INSERT INTO lakehouse.silver.building_register_title VALUES (?, ?, ?, ?, ?, NULL, NULL, NULL)", TITLES)
        for lot, entries in ENTRIES.items():
            for seq, (code, reason, moved) in enumerate(entries):
                engine.execute("INSERT INTO lakehouse.silver.land_transfer_history VALUES (?, ?, ?, ?, ?, ?, NULL)",
                               [lot, code, reason, moved, seq, "2015-01-01" if lot == number(7) else ""])

        # A document read today, an older version of it, one whose number is of no lot, one taken away.
        *counted, unread = unplaced_titles.BY_NUMBER
        for table in counted:
            engine.execute(f"""CREATE TABLE lakehouse.{table} AS SELECT *, NULL::VARCHAR AS place_id, 'b' AS building_id FROM (VALUES
              ('{number(1)}', 2, NULL), ('{number(1)}', 1, NULL), ('{number(6)}', 1, NULL), ('{number(2)}', 1, 'removed'))
              AS r(pnu, version_seq, row_state)""")

        engine.execute(f"""CREATE TABLE lakehouse.gold.parcel_factory AS SELECT * FROM (VALUES ('{number(1)}', 'A', 2, 3, NULL),
          ('{number(1)}', 'A', 1, 9, NULL), ('{number(2)}', 'A', 1, 4, NULL)) AS r(pnu, place_id, version_seq, factory_total, row_state)""")

        def read(queries):
            [(table, sql, _)] = queries
            sql = sql.replace(f" AT (VERSION => {unplaced_titles.BY_NUMBER_LAST})", "")  # which a table of the engine's own has not
            try:
                found = engine.execute(f"SELECT to_json(q)::VARCHAR FROM ({sql.replace('{source}', f'lakehouse.{table}')}) AS q")
            except duckdb.CatalogException:
                return [{"table": table, "rows": [], "error": "not there"}]
            return [{"table": table, "rows": [json.loads(row) for row, in found.fetchall()]}]

        lines = []
        contract_check.ONCE["silver.building_register_title"](read, log=lines.append)
        rows = [json.loads(line.removeprefix("unplaced_titles: ")) for line in lines]
        told = {tuple(row.get(key) for key in ("ended", "other_page", "entry", "renamed_last", "in_steps", "conversion", "reached", "use")):
                row["rows"] for row in rows if row["part"] == "why"}
        self.assertEqual(told, {
            ("merged", False, None, True, False, None, True, "factory"): 1,
            ("merged", False, None, True, False, None, True, "warehouse"): 1,
            ("merged", False, None, False, True, None, True, "warehouse"): 1,
            ("merged", True, None, False, False, None, True, "warehouse"): 1,
            ("merged", True, None, False, False, None, True, "other"): 1,
            ("converted", False, None, False, False, "linked, split that day or later", True, "other"): 1,
            ("converted", True, None, False, False, "not linked", True, "other"): 1,
            ("no entry", False, None, False, False, None, False, "other"): 1,
            ("erased, no closing entry", False, "51", True, False, None, False, "other"): 1,
            ("closed, names no lot", False, "63", False, False, None, False, "other"): 1})
        told = {tuple(row.get(key) for key in ("ended", "other_page", "there", "closed", "razed", "use")): (row["rows"], row["places"])
                for row in rows if row["part"] == "there"}
        self.assertEqual(told, {
            ("merged", False, "the same building", None, None, "factory"): (1, 1),
            ("merged", False, "another building", None, None, "warehouse"): (1, 1),
            ("merged", False, "no building there", None, "razed after it went, the same area", "warehouse"): (1, 1),
            ("merged", True, "another building", None, None, "warehouse"): (1, 1),
            ("merged", True, "another building", None, None, "other"): (1, 1),
            ("converted", False, "no building there", None, None, "other"): (1, 1),
            ("converted", True, "another building", None, None, "other"): (1, 1),
            ("no entry", False, "no lot reached", "closed itself", None, "other"): (1, 0),
            ("erased, no closing entry", False, "no lot reached", None, "razed, the same area", "other"): (1, 0),
            ("closed, names no lot", False, "no lot reached", None, None, "other"): (1, 0)})
        self.assertEqual([row for row in rows if row["part"] == "factories"], [
            {"part": "factories", "built": "by number", "documents": 2, "factories": 7},
            {"part": "factories", "built": "by place", "documents": 1, "factories": 3}])
        self.assertEqual([row for row in rows if row["part"] == "documents"], [
            {"part": "documents", "table": table, "sido": 99, "documents": 2, "on_a_lot": 1, "lots": 1}
            for table in counted] + [{"part": "documents", "table": unread, "error": "not there"}])


if __name__ == "__main__":
    unittest.main()
