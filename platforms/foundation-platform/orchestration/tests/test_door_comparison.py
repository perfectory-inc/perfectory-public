"""The one question of the old way and the door (orchestration/foundation_dagster/door_comparison.py; deleted with it).
Its numbers are synthetic."""

import json
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import contract_check, contract_judge, door_comparison

PLACES = {letter: f"{at:08d}-0000-0000-0000-000000000000" for at, letter in enumerate("ABCDEFG")}
# The number each lot is shown under, and those it had before.
LOTS = {"A": ["9999910101100010000"], "B": ["9999920101100020000", "9999910101100020000"],
        "C": ["9999940101100030000"], "D": ["9999930101100030000"],
        "E": ["9999940101100050000", "9999930101100050000"], "F": ["9999960101100010000"],
        "G": ["9999960201100010000"]}
TABLES = f"""CREATE SCHEMA lakehouse.gold; CREATE SCHEMA lakehouse.silver;
CREATE TABLE lakehouse.gold.place_id_registry AS SELECT 'parcel' AS unit, '99' AS scope, place_id, 'current' AS status,
  current_code, 1 AS version_seq, NULL::VARCHAR AS row_state
  FROM (VALUES {", ".join(f"('{PLACES[lot]}', '{held[0]}')" for lot, held in LOTS.items())}) t(place_id, current_code);
CREATE TABLE lakehouse.gold.place_number AS SELECT pnu, place_id, 1 AS version_seq, NULL::VARCHAR AS row_state
  FROM (VALUES {", ".join(f"('{pnu}', '{PLACES[lot]}')" for lot, held in LOTS.items() for pnu in held)}) t(pnu, place_id);
CREATE TABLE lakehouse.silver.legal_dong_code_change AS SELECT 'pair' AS kind, old_code, new_code,
  'eupmyeondong' AS level, day AS effective_date, 's' AS source FROM (VALUES ('9999930101', '9999940101', '20250101'),
  ('9999950101', '9999930101', '20200101'), ('9999970101', '9999960101', '20240101')) t(old_code, new_code, day);
CREATE TABLE lakehouse.silver.legal_dong_code_current AS SELECT code, current_code, 'current' AS status, hops
  FROM (VALUES ('9999940101', '9999940101', 0), ('9999930101', '9999940101', 1), ('9999950101', '9999940101', 2),
  ('9999960101', '9999960101', 0), ('9999970101', '9999960101', 1)) t(code, current_code, hops);
CREATE TABLE lakehouse.silver.registered_factory AS SELECT * FROM (VALUES ('9999910101100010000'),
  ('9999910101100020000'), ('9999930101100030000'), ('9999930101100050000'), ('9999950101100030000'),
  ('9999950101100050000'), ('9999950101100990000'), ('9999970101100010000'), (NULL)) t(pnu);
CREATE TABLE lakehouse.silver.land_use_plan AS SELECT '9999920101100020000' AS pnu;"""


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class EveryNumberIsLookedUpBothWays(unittest.TestCase):
    def test_a_number_that_would_lose_its_lot_or_change_it_is_told_apart(self):
        engine = duckdb.connect()
        engine.execute(f"ATTACH ':memory:' AS lakehouse; {TABLES}")

        def read(queries):
            answers = []
            for table, sql, _ in queries:
                try:
                    found = engine.execute(sql.replace("{source}", f"lakehouse.{table}"))
                except duckdb.CatalogException:
                    answers.append({"table": table, "absent": True, "rows": []})
                    continue
                names = [column[0] for column in found.description]
                answers.append({"table": table, "rows": [dict(zip(names, row, strict=True)) for row in found.fetchall()]})
            return answers

        lines = []
        contract_check.ONCE["gold.place_number"](read, log=lines.append)
        rows = [json.loads(line.removeprefix("door_comparison: ")) for line in lines]
        self.assertEqual({(row["source"], row["why"]): (row["dong"], row["numbers"], row["rows"], row["sample"])
                          for row in rows if "why" in row}, {
            ("silver.land_use_plan.pnu", "same"): (None, 0, 1, None),
            ("silver.registered_factory.pnu", "same"): (None, 1, 3, [9999970101100010000]),
            ("silver.registered_factory.pnu", "no number"): (None, 0, 1, None),
            ("silver.registered_factory.pnu", "none"): (None, 1, 1, [9999950101100990000]),
            ("silver.registered_factory.pnu", "new, a former number"): (None, 1, 1, [9999910101100020000]),
            ("silver.registered_factory.pnu", "new, another code"): (None, 1, 1, [9999950101100050000]),
            ("silver.registered_factory.pnu", "another place"): (9999930101, 1, 1, [9999930101100030000]),
            ("silver.registered_factory.pnu", "lost, two places"): (9999950101, 1, 1, [9999950101100030000])})
        self.assertEqual(sum("absent" in row for row in rows), len(door_comparison.SOURCES) - 2)

    def test_a_question_that_was_not_answered_fails_its_run(self):
        """Its run is asked again: a day has one successful one."""
        def read(queries):
            return [{"table": table, "rows": [], "error": "out of memory"} for table, _, _ in queries]

        for ask in contract_check.ONCE.values():
            with self.assertRaisesRegex(contract_judge.NotCounted, "out of memory"):
                ask(read, log=lambda _: None)


if __name__ == "__main__":
    unittest.main()
