"""The one question of the building titles no lot holds (orchestration/foundation_dagster/unplaced_titles.py; deleted with
it). Its numbers are synthetic."""

import json
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import contract_check

DONG = "9999910101"


def number(lot):
    return f"{DONG}1{lot:04d}0000"


# The lots of the dong that stand are 1 and 2. {lot a title writes: (its purpose, how its ledger page ended, newest last)}
TITLES = {1: ("17000", []), 3: ("17000", [("40", "지목변경", "2001-01-01"), ("31", "2번에 합병되어 말소", "2010-01-01")]),
          4: (" 18000", [("31", "9-1번에 합병되어 말소", "2010-01-01")]), 5: ("01000", [("20", "분할되어 본번에 -1을 부함", "2010-01-01")]),
          6: ("01000", []), 7: ("01000", [])}


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class ATitleNoLotHoldsSaysHowItsLotEnded(unittest.TestCase):
    def test_a_number_the_map_held_once_is_told_from_one_nothing_knows(self):
        engine = duckdb.connect()
        engine.execute(f"""ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.gold; CREATE SCHEMA lakehouse.silver;
CREATE TABLE lakehouse.silver.building_register_title (mgm_bldrgst_pk VARCHAR, pnu VARCHAR, register_parcel_key VARCHAR,
  purpose_code_raw VARCHAR, valid_from_utc TIMESTAMP, ingested_at_utc TIMESTAMP, row_state VARCHAR);
CREATE TABLE lakehouse.gold.place_number AS SELECT unnest(['{number(1)}', '{number(2)}']) AS pnu, pnu AS place_id,
  1 AS version_seq, NULL::VARCHAR AS row_state;
CREATE TABLE lakehouse.gold.place_id_bridge AS SELECT 'parcel' AS unit, unnest(['{number(1)}', '{number(3)}', '{number(6)}']) AS code;
CREATE TABLE lakehouse.silver.land_transfer_history (pnu VARCHAR, reason_code VARCHAR, reason VARCHAR, moved_at VARCHAR,
  transfer_history_seq BIGINT, source_snapshot_id VARCHAR, row_state VARCHAR);
CREATE TABLE lakehouse.silver.legal_dong_code_current AS SELECT '{DONG}' AS code, code AS current_code, 'current' AS status, 0 AS hops;
CREATE TABLE lakehouse.silver.legal_dong_code_change (kind VARCHAR, old_code VARCHAR, new_code VARCHAR, source VARCHAR);
CREATE TABLE lakehouse.silver.land_forest_ledger (pnu VARCHAR, source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP,
  row_state VARCHAR);
CREATE TABLE lakehouse.silver.legal_dong_code AS SELECT '{DONG}' AS region_cd, '존재' AS status, '20260101' AS snapshot_date;""")
        for lot, (purpose, events) in TITLES.items():
            engine.execute("INSERT INTO lakehouse.silver.building_register_title VALUES (?, ?, NULL, ?, NULL, NULL, NULL)",
                           [str(lot), number(lot), purpose])
            for seq, (code, reason, moved) in enumerate(events):
                engine.execute("INSERT INTO lakehouse.silver.land_transfer_history VALUES (?, ?, ?, ?, ?, 's', NULL)",
                               [number(lot), code, reason, moved, seq])

        def read(queries):
            [(table, sql, _)] = queries
            found = engine.execute(f"SELECT to_json(q)::VARCHAR FROM ({sql.replace('{source}', f'lakehouse.{table}')}) AS q")
            return [{"table": table, "rows": [json.loads(row) for row, in found.fetchall()]}]

        lines = []
        contract_check.ONCE["silver.building_register_title"](read, log=lines.append)
        rows = [json.loads(line.removeprefix("unplaced_titles: ")) for line in lines]
        self.assertEqual({(row["written"], row["once_on_the_map"], row["ended_by"], row["sentence"],
                           row["the_lot_it_names_stands"], row["use"]): (row["rows"], row["numbers"]) for row in rows}, {
            ("attached", None, None, None, None, "factory"): (1, 1),
            ("a number", True, "31", "번에 합병되어 말소", True, "factory"): (1, 1),
            ("a number", False, "31", "번에 합병되어 말소", False, "warehouse"): (1, 1),
            ("a number", False, "20", "분할되어 본번에 을 부함", None, "other"): (1, 1),
            ("a number", True, "no event", None, None, "other"): (1, 1),
            ("a number", False, "no event", None, None, "other"): (1, 1)})


if __name__ == "__main__":
    unittest.main()
