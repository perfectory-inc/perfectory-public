"""The one question of the parcel shapes (orchestration/foundation_dagster/shape_comparison.py; deleted with it). Its
numbers are synthetic."""

import json
import unittest
from unittest import mock

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import shape_comparison


SIDO = "9999910"


def number(lot, sido=SIDO):
    return f"{sido}1001{lot:04d}0000"


# lot: (the versions the table holds, (shape, checksum, edition, row_state) each; the edition's shape and checksum;
# whether its place stands).
LOTS = {
    1: ([("old", "0", "parcel-1", None), ("a", "1", "parcel-2", None)], ("a", "1"), True),
    2: ([("b", "2", "parcel-2", None)], ("b", "2"), True),
    3: ([("c", "3", "parcel-2", None)], ("moved", "4"), True),
    4: ([("d", "5", "parcel-2", None)], ("d", "6"), True),
    5: ([("e", "7", "parcel-2", None)], ("e", "7"), False),
    6: ([("f", "8", "parcel-2", None), ("f", "8", "parcel-2", "removed")], ("f", "8"), True),
}


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class TheShapesOfOneSidoAreHeldAgainstTheRebuildS(unittest.TestCase):
    def test_a_parcel_that_would_change_is_told_apart_from_one_that_would_not(self):
        engine = duckdb.connect()
        engine.execute("""ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.gold; CREATE SCHEMA lakehouse.silver;
CREATE TABLE lakehouse.gold.parcel_boundary (place_id VARCHAR, pnu VARCHAR, geometry_wkb BLOB,
  geometry_checksum_sha256 VARCHAR, source_snapshot_id VARCHAR, version_seq BIGINT, row_state VARCHAR);
CREATE TABLE lakehouse.silver.parcel_boundary (pnu VARCHAR, geometry_wkb BLOB, geometry_checksum_sha256 VARCHAR,
  source_snapshot_id VARCHAR, valid_to_utc TIMESTAMP);
CREATE TABLE lakehouse.gold.place_number (pnu VARCHAR, place_id VARCHAR, version_seq BIGINT, row_state VARCHAR);
CREATE TABLE lakehouse.gold.place_id_registry (unit VARCHAR, scope VARCHAR, place_id VARCHAR, status VARCHAR,
  current_code VARCHAR, version_seq BIGINT, row_state VARCHAR);""")
        other_sido = [(number(1, "9999920"), [("z", "9", "parcel-2", None)], ("other", "9"), True)]
        for pnu, versions, (shape, checksum), stands in [(number(lot), *rest) for lot, rest in LOTS.items()] + other_sido:
            place = f"place-{pnu}"
            for seq, (held, label, edition, state) in enumerate(versions):
                engine.execute("INSERT INTO lakehouse.gold.parcel_boundary VALUES (NULL, ?, encode(?), ?, ?, ?, ?)",
                               [pnu, held, label, edition, seq, state])
            engine.execute("INSERT INTO lakehouse.silver.parcel_boundary VALUES (?, encode(?), ?, 'parcel-2', NULL), "
                           "(?, encode('older'), '0', 'parcel-1', NULL)", [pnu, shape, checksum, pnu])
            engine.execute("INSERT INTO lakehouse.gold.place_number VALUES (?, ?, 1, NULL)", [pnu, place])
            engine.execute("INSERT INTO lakehouse.gold.place_id_registry VALUES ('parcel', '99', ?, ?, ?, 1, NULL)",
                           [place, "current" if stands else "retired", pnu])

        def read(queries):
            [(table, sql, _)] = queries
            self.assertEqual(table, "silver.parcel_boundary")
            found = engine.execute(sql.replace("{source}", f"lakehouse.{table}"))
            names = [column[0] for column in found.description]
            return [{"table": table, "rows": [dict(zip(names, row, strict=True)) for row in found.fetchall()]}]

        lines = []
        with mock.patch.object(shape_comparison, "SIDO", SIDO):
            shape_comparison.ask(read, log=lines.append)
        rows = [json.loads(line.removeprefix("shape_comparison: ")) for line in lines]
        self.assertEqual({row["shape"]: row["parcels"] for row in rows}, {
            "same": 2, "another shape": 1, "the same shape, another label": 1, "only today": 1, "only rebuilt": 1})
        self.assertEqual({row["sido"] for row in rows}, {SIDO})


if __name__ == "__main__":
    unittest.main()
