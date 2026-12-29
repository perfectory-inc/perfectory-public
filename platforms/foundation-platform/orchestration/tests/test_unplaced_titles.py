"""The one question of the building titles no lot holds (orchestration/foundation_dagster/unplaced_titles.py; deleted with
it). Its numbers are synthetic."""

import json
import unittest
from unittest import mock

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import contract_check, unplaced_titles

DONG = "9999910101"


def number(lot, ledger=1):
    return f"{DONG}{ledger}{lot:04d}0000"


# Lots whose dong had another code until this year; the former page of the first has an entry the new one has not.
FORMER, NAMED_ANEW = (f"9999910109{number(lot)[10:]}" for lot in (20, 21))


# Lots 1, 2, 13, 14 and 14-1 stand. {the lot a title writes: the entries of its ledger page, oldest first}.
ENTRIES = {number(3): [("40", "지목변경", "2001-01-01"), ("31", "2번과 합병되어 말소", "2010-01-01"),
                       ("50", "옛군에서 행정구역명칭변경", "2015-01-01")],
           number(4): [("31", "9번과 합병되어 말소", "2010-01-01")], number(9): [("31", "1번과 합병되어 말소", "2012-01-01")],
           number(5, 2): [("11", "1번으로 등록전환되어 말소", "2010-01-01")],
           number(1): [("10", "산 5번에서 등록전환", "2010-01-01"), ("20", "분할되어 본번에 -1을 부함", "2010-01-01")],
           number(2): [("30", "10, 산 11번과 합병", "2011-01-01"), ("10", "산 12번에서 등록전환", "2012-01-01")],
           number(7): [("51", "옛군에서 행정관할구역변경", "2015-01-01")], number(8): [("63", "구획정리되어 폐쇄", "2015-01-01")],
           FORMER: [("40", "지목변경", "2001-01-01"), ("40", "지목변경", "2002-01-01")],
           number(20): [("40", "지목변경", "2002-01-01"), ("50", "옛군에서 행정구역명칭변경", "2026-07-01")]}
# (key, the lot it writes, purpose, floor area, approval, the road address it carries)
TITLES = [("t2", number(2), "17000", 100.0, "20000101", "합성도 옛군 가나로 1"), ("t2b", number(2), "01000", 500.0, "20200101", None),
          ("t1", number(1), "02000", 5.0, "20200101", "합성도 옛군 새읍 다라로 22번길 5-1 (가나동)"),
          ("t14", number(14), "02000", 5.0, "20200101", "합성도 옛군 가나로 9"),
          ("t3", number(3), " 17000", 100.0, "2000-01-01", "합성도 옛군 가나로 1"),
          ("t3b", number(3), "18000", 50.0, "20120101", "합성도 옛군 다라로22번길 5-1"),
          ("t4", number(4), "18000", 30.0, "19900101", "합성도 옛군 가나로 1"),
          ("t5", number(5, 2), "01000", 0.0, "", ""), ("t6", number(6), "01000", 10.0, "19900101", "합성도 옛군 가나로 3"),
          ("t7", number(7), "01000", 70.0, "19900101", "합성도 옛군 가나로 지하 3"),
          ("t8", number(8), "01000", 80.0, "19900101", "합성도 옛군 가나로 99"),
          # Their own pages say nothing: the page of lot 2 does.
          ("t10", number(10), "18000", 20.0, "19900101", "합성도 옛군 가나로 77"),
          ("t11", number(11, 2), "01000", 20.0, "19900101", "합성도 옛군 가나로 5"),
          ("t12", number(12, 2), "01000", 20.0, "19900101", "합성도 옛군 가나로 7"),
          # A block of a site writes no lot number.
          ("t0", f"{DONG}000010000", "17000", 9.0, "20200101", "합성도 옛군 가나로 3")]
# (the address, its lot, the road, the building's numbers, underground, ended); 가나로 5 is written of two lots.
ADDRESSES = [("a1", number(2), "가나로", 1, 0, False, None), ("a2", number(1), "다라로22번길", 5, 1, False, None),
             ("a3", number(13), "가나로", 3, 0, False, None), ("a3u", number(2), "가나로", 3, 0, True, None),
             ("a77", number(77), "가나로", 77, 0, False, None), ("a5", number(1), "가나로", 5, 0, False, None),
             ("a5b", number(2), "가나로", 5, 0, False, None), ("a7", number(2), "가나로", 7, 0, False, "removed"),
             ("a1old", number(1), "가나로", 1, 0, False, "removed"), ("a9", f"{number(14)[:-1]}1", "가나로", 9, 0, False, None)]


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class ATitleNoLotHoldsSaysWhereItsLandWent(unittest.TestCase):
    def test_a_title_follows_its_lot_to_the_one_that_stands(self):
        engine = duckdb.connect()
        engine.execute(f"""ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.gold; CREATE SCHEMA lakehouse.silver;
CREATE TABLE lakehouse.silver.building_register_title (mgm_bldrgst_pk VARCHAR, pnu VARCHAR, purpose_code_raw VARCHAR,
  floor_area_m2 DOUBLE, approval_date_raw VARCHAR, road_address_raw VARCHAR, valid_from_utc TIMESTAMP, ingested_at_utc TIMESTAMP,
  row_state VARCHAR);
CREATE TABLE lakehouse.silver.juso_road_address (road_address_management_no VARCHAR, pnu VARCHAR, road_name VARCHAR, building_main_no INTEGER,
  building_sub_no INTEGER, underground BOOLEAN, row_state VARCHAR, source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP);
CREATE TABLE lakehouse.silver.juso_related_lot AS SELECT 'a2' AS road_address_management_no, '{number(2)}' AS pnu, '1' AS source_snapshot_id,
  NULL::TIMESTAMP AS ingested_at_utc, NULL::VARCHAR AS row_state;
CREATE TABLE lakehouse.gold.place_number AS SELECT unnest(['{number(1)}', '{number(2)}', '{number(13)}', '{number(14)}', '{number(14)[:-1]}1', '{FORMER}',
  '{NAMED_ANEW}']) AS pnu, pnu AS place_id,
  1 AS version_seq, NULL::VARCHAR AS row_state;
CREATE TABLE lakehouse.silver.land_transfer_history (pnu VARCHAR, reason_code VARCHAR, reason VARCHAR, moved_at VARCHAR,
  transfer_history_seq BIGINT, parcel_history_seq BIGINT, erased_at VARCHAR, source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP, row_state VARCHAR);
CREATE TABLE lakehouse.silver.land_right_registration AS SELECT * FROM (VALUES
  ('{FORMER}', 1, '', '101', '1/2', '현재'), ('{FORMER}', 1, '가', '102', '1/3', '현재'), ('{FORMER}', 2, '가', '103', NULL, '폐쇄'),
  ('{number(20)}', 1, '', '101', '1/2', '현재'), ('{number(20)}', 1, 'A', '102', '1/3', '현재'),
  ('{NAMED_ANEW}', 1, '가', '비01', '1/4', '현재'), ('{number(21)}', 1, '가', 'B01', '1/4', '현재'),
  ('{number(20)}', 2, '가', '103', NULL, '현재'))
  AS r(pnu, right_serial_no, dong_name, ho_name, right_ratio, closure_kind_name), (SELECT '1' AS floor_name, '' AS room_name,
  '1' AS source_snapshot_id, NULL::TIMESTAMP AS ingested_at_utc, NULL::VARCHAR AS row_state)
  UNION ALL SELECT '{number(20)}', 2, '가', '103', NULL, NULL, '1', '', '2', NULL, 'removed'
  UNION ALL SELECT '{FORMER}', 1, '가', '104', '1/9', '현재', '1', '', '0', NULL, NULL;
CREATE TABLE lakehouse.silver.land_use_plan AS SELECT * FROM (VALUES ('{FORMER}', 'UQA001', '1'), ('{FORMER}', 'UQB002', '2'),
  ('{number(20)}', 'UQA001', '1')) AS r(pnu, zone_code, inclusion_code),
  (SELECT '1' AS source_snapshot_id, NULL::TIMESTAMP AS ingested_at_utc, NULL::VARCHAR AS row_state);
CREATE TABLE lakehouse.silver.land_ownership AS SELECT * FROM (VALUES ('{FORMER}', '0000', '000000'),
  ('{number(20)}', '0000', '000000')) AS r(pnu, collective_building_serial_no, co_owner_serial_no),
  (SELECT '1' AS source_snapshot_id, NULL::TIMESTAMP AS ingested_at_utc, NULL::VARCHAR AS row_state);
CREATE TABLE lakehouse.silver.legal_dong_code_current AS SELECT * FROM (VALUES ('{DONG}', 0, NULL), ('{FORMER[:10]}', 1, '20260701'))
  AS r(code, hops, last_hop_effective), (SELECT '{DONG}' AS current_code, 'current' AS status);
CREATE TABLE lakehouse.silver.building_register_closed_main AS SELECT 't6' AS mgmt_key, '{number(6)}' AS pnu, '01000' AS main_purps_cd,
  '10' AS tot_area, '19900101' AS use_apr_day, '1' AS vintage, NULL::TIMESTAMP AS ingested_at_utc, NULL::VARCHAR AS row_state;
CREATE TABLE lakehouse.silver.building_permit_demolition_loss AS SELECT * FROM (VALUES
  ('r7', '{number(7)}', '70', '2020-01-01'), ('r1', '{number(1)}', '30', '2020-01-01'), ('r8', '{number(8)}', '80', '1980-01-01'))
  AS r(mgmt_key, pnu, total_floor_area_m2, demolition_loss_date), (SELECT NULL::VARCHAR AS demolition_end_date, '1' AS vintage,
  NULL::TIMESTAMP AS ingested_at_utc, NULL::VARCHAR AS row_state);""")
        engine.executemany("INSERT INTO lakehouse.silver.building_register_title VALUES (?, ?, ?, ?, ?, ?, NULL, NULL, NULL)", TITLES)
        engine.executemany("INSERT INTO lakehouse.silver.juso_road_address VALUES (?, ?, ?, ?, ?, ?, ?, '1', NULL)", ADDRESSES)
        for lot, entries in ENTRIES.items():
            for seq, (code, reason, moved) in enumerate(entries):
                engine.execute("INSERT INTO lakehouse.silver.land_transfer_history VALUES (?, ?, ?, ?, ?, ?, ?, '1', NULL, NULL)",
                               [lot, code, reason, moved, seq, seq, "2015-01-01" if lot == number(7) else ""])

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
        with mock.patch.object(unplaced_titles, "ONE_IN", 1):
            contract_check.ONCE["silver.building_register_title"](read, log=lines.append)
        rows = [json.loads(line.removeprefix("unplaced_titles: ")) for line in lines]

        def told(part, *keys):
            return {tuple(row.get(key) for key in (*keys, "use")): row["rows"] for row in rows if row["part"] == part}

        self.assertEqual(told("there", "ended", "other_page", "there", "closed", "razed"), {
            ("merged", False, "the same building", None, None, "factory"): 1,
            ("merged", False, "another building", None, None, "warehouse"): 1,
            ("merged", False, "another building", None, "razed after it went, the same area", "warehouse"): 1,
            ("merged", True, "another building", None, None, "warehouse"): 1,
            ("merged", True, "another building", None, None, "other"): 1,
            ("converted", False, "cannot be told", None, None, "other"): 1,
            ("converted", True, "another building", None, None, "other"): 1,
            ("no entry", False, "no lot reached", "closed itself", None, "other"): 1,
            ("erased, no closing entry", False, "no lot reached", None, "razed, the same area", "other"): 1,
            ("closed, names no lot", False, "no lot reached", None, None, "other"): 1,
            ("no lot number", False, "no lot reached", None, None, "factory"): 1})
        self.assertEqual(told("days", "ended", "stood", "built_since", "road_says", "gone"), {
            ("merged", "some built since", False, "the same lot", False, "factory"): 1,
            ("merged", "some built since", True, "a further lot of it", False, "warehouse"): 1,
            ("merged", "all built since", False, "another lot", True, "warehouse"): 1,
            ("merged", "some built since", False, None, False, "warehouse"): 1,
            ("merged", "some built since", False, None, False, "other"): 1,
            ("converted", "all built since", None, None, False, "other"): 1,
            ("converted", "some built since", False, "the same lot", False, "other"): 1})
        self.assertEqual(told("road", "ended", "found", "wider", "road_there"), {
            ("merged", "one lot", False, "the same building", "factory"): 1,
            ("merged", "one lot", True, "another building", "warehouse"): 1,
            ("merged", "one lot", False, "another building", "warehouse"): 1,
            ("merged", "its lot does not stand", False, None, "warehouse"): 1,
            ("merged", "several lots", False, None, "other"): 1,
            ("converted", "none written", None, None, "other"): 1,
            ("converted", "one lot, the address ended", False, "another building", "other"): 1,
            ("no entry", "one lot", False, "no building there", "other"): 1,
            ("erased, no closing entry", "not read", None, None, "other"): 1,
            ("closed, names no lot", "no such address", None, None, "other"): 1,
            ("no lot number", "one lot", False, "no building there", "factory"): 1})
        self.assertEqual(told("placed", "found", "wider", "took_in", "road_says"), {
            ("one lot", False, True, "the same lot", "factory"): 1, ("one lot", True, True, "the same lot", "other"): 1,
            ("one lot", False, False, "the same main number", "other"): 1, ("none written", None, True, None, "other"): 1})
        self.assertEqual([tuple(row.values())[1:] for row in rows if row["part"] == "pages"], [
            ("land_transfer_history", "reason_code, moved_at", 99, True, 1, 2, 1, 1, ["40"]),
            ("land_transfer_history", "reason_code, moved_at, reason", 99, True, 1, 2, 1, 1, ["40"]),
            ("land_right_registration", "right_serial_no", 99, True, 2, 3, 1, 1, ["2"]),
            ("land_right_registration", "dong_name, floor_name, ho_name, room_name", 99, True, 2, 4, 3, 2, ["가"]),
            ("land_right_registration", "dong_name, floor_name, ho_name, room_name (by the key of now)", 99, True, 2, 5, 4, 2,
             ["가"]),
            ("land_use_plan", "zone_code, inclusion_code", 99, True, 1, 2, 1, 1, ["UQB002"]),
            ("land_ownership", "collective_building_serial_no, co_owner_serial_no", 99, True, 1, 1, 0, 0)])
        self.assertEqual([tuple(row.values())[1:] for row in rows if row["part"] == "new moves"], [
            (99, "50", "on its day", 1, 1)])
        self.assertEqual({tuple(row.values())[1:] for row in rows if row["part"] == "lacked rights"}, {
            (99, True, "fewer", "현재", True, True, "1", 1, 1), (99, True, "fewer", "폐쇄", False, False, "1", "1", 1, 1),
            (99, False, "fewer", "현재", True, True, "1", 1, 1), (99, True, "the same shares", "현재", True, False, "1", 1, 1),
            (99, False, "the same shares", "현재", True, False, "1", 1, 1)})
        self.assertEqual([row for row in rows if row["part"] == "factories"], [
            {"part": "factories", "built": "by number", "documents": 2, "factories": 7},
            {"part": "factories", "built": "by place", "documents": 1, "factories": 3}])


if __name__ == "__main__":
    unittest.main()
