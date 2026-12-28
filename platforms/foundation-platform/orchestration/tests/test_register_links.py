"""The one question of the registered factories read again (orchestration/foundation_dagster/register_links.py; deleted
with it). Its numbers are synthetic."""

import json
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import contract_check, register_links


def number(lot):
    return f"99999101011{lot:04d}0000"


# {line of the file: the number read before, the one read now}. Lots 1 (once 2) and 3 stand; none has 4.
READ = {1: (number(1), number(1)), 2: (number(2), number(1)), 3: (number(1), number(3)), 4: (number(3), None),
        5: (None, number(3)), 6: (None, None), 7: (number(4), number(4))}


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class AFactoryReadAgainSaysWhatBecameOfItsLot(unittest.TestCase):
    def test_the_lost_and_the_moved_are_named(self):
        engine = duckdb.connect()
        engine.execute(f"""ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.gold; CREATE SCHEMA lakehouse.silver;
CREATE TABLE lakehouse.gold.place_number AS SELECT *, 1 AS version_seq, NULL::VARCHAR AS row_state
  FROM (VALUES ('{number(1)}', 'A'), ('{number(2)}', 'A'), ('{number(3)}', 'B')) AS r(pnu, place_id);
CREATE TABLE lakehouse.silver.registered_factory (source_line_number BIGINT, pnu VARCHAR, pnu_basis VARCHAR,
  pnu_unresolved_reason VARCHAR, source_snapshot_id VARCHAR, ingested_at_utc TIMESTAMP);""")
        rows = [(line, pnu, None, None, "20251231", day) for line, pair in READ.items()
                for pnu, day in zip(pair, ("2026-12-21", "2026-12-29"), strict=True)]
        # An older load of the edition, and an older edition.
        rows += [(4, None, None, None, "20251231", "2026-12-16"), (1, None, None, None, "20241231", "2026-12-29")]
        engine.executemany("INSERT INTO lakehouse.silver.registered_factory VALUES (?, ?, ?, ?, ?, ?)", rows)

        def read(asked):
            [(table, sql, _)] = asked
            found = engine.execute(f"SELECT to_json(q)::VARCHAR FROM ({sql.replace('{source}', f'lakehouse.{table}')}) AS q")
            return [{"rows": [json.loads(row) for row, in found.fetchall()]}]

        said = []
        contract_check.ONCE[register_links.REGISTER](read, log=said.append)
        rows = [json.loads(line.removeprefix("register_links: ")) for line in said]
        self.assertEqual({(row["became"], row["on_a_lot_before"], row["on_a_lot"]): (row["rows"], row.get("lines"))
                          for row in rows},
                         {("same", True, True): (1, None), ("same", False, False): (1, None),
                          ("another number of its lot", True, True): (1, None), ("moved", True, True): (1, [3]),
                          ("lost", True, False): (1, [4]), ("placed now", False, True): (1, None),
                          ("unplaced both times", False, False): (1, None)})
