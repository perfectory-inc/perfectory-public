"""The one question of the documents read today and those built by place (orchestration/foundation_dagster/
document_comparison.py; deleted with it). Its numbers are synthetic."""

import json
import unittest
from unittest import mock

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import collect_lane, contract_check, contract_judge, document_comparison

NUMBERS = [("9999910101100010000", "A"), ("9999910101100020000", "B"), ("9999920101100020000", "B"),
           ("9999910101100030000", "C"), ("9999910101100040000", "D"), ("9999910101100050000", "E"),
           ("9999910101100060000", "F"), ("9999920101100060000", "F")]


def energy(**months):
    return json.dumps({"months": [{"use_ym": month[1:], "gas_usage": used} for month, used in months.items()],
                       "latest_use_ym": max(months)[1:]})


def demolition(*records):
    return json.dumps({"records": [dict(zip(("demolition_kind_name", "register_closure_date"), record, strict=True))
                                   for record in records]})


# (its number, its place, its version, its document) of the rows read today, then of those built by place.
ENERGY = [("9999910101100010000", None, 1, energy(_202601=1)), ("9999910101100010000", None, 2, energy(_202602=1)),
          ("9999910101100020000", None, 1, energy(_202602=1)), ("9999920101100020000", None, 1, energy(_202602=1)),
          ("9999910101100030000", None, 1, energy(_202602=1)), ("9999910101100040000", None, 1, energy(_202602=1)),
          ("9999910101100050000", None, 1, energy(_202602=1)), ("9999990101100090000", None, 1, energy(_202602=1))]
ENERGY_BUILT = [("9999910101100010000", "A", 1, energy(_202602=1)), ("9999910101100020000", "B", 1, energy(_202602=1)),
                ("9999910101100030000", "C", 1, energy(_202602=2)),
                ("9999910101100050000", "E", 1, energy(_202603=5, _202602=1)),
                ("9999910101100060000", "F", 1, energy(_202602=1))]
DEMOLITIONS = [("9999910101100010000", None, 1, demolition(("철거", None))),
               ("9999910101100030000", None, 1, demolition(("철거", None), ("멸실", None)))]
DEMOLITIONS_BUILT = [("9999910101100010000", "A", 1, demolition((None, "20250101"), ("철거", None))),
                     ("9999910101100030000", "C", 1, demolition(("철거", None))),
                     ("9999910101100050000", "E", 1, demolition((None, "20250101")))]


def created(schema, table, document, rows):
    held = ", ".join(f"('{pnu}', {f"'{place}'" if place else 'NULL::VARCHAR'}, {version}, '{told}', NULL::VARCHAR)"
                     for pnu, place, version, told in rows)
    return (f"CREATE TABLE {schema}.{table.partition('.')[2]} AS "
            f"SELECT * FROM (VALUES {held}) t(pnu, place_id, version_seq, {document}, row_state)")


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class TheDocumentsReadTodayAndThoseBuiltByPlace(unittest.TestCase):
    def test_every_place_is_told_with_what_became_of_its_document(self):
        engine = duckdb.connect()
        engine.execute("ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.gold; CREATE SCHEMA built")
        engine.execute("CREATE TABLE lakehouse.gold.place_number AS SELECT *, 1 AS version_seq, NULL::VARCHAR AS row_state "
                       f"FROM (VALUES {', '.join(map(str, NUMBERS))}) t(pnu, place_id)")
        for table, before, after in (("gold.parcel_energy_use", ENERGY, ENERGY_BUILT),
                                     ("gold.parcel_demolition", DEMOLITIONS, DEMOLITIONS_BUILT)):
            document, _ = document_comparison.DOCUMENTS[table]
            engine.execute(created("lakehouse.gold", table, document, before))
            engine.execute(created("built", table, document, after))

        def read(queries):
            answers = []
            for table, sql, _ in queries:
                try:
                    found = engine.execute(sql.replace("{source}", f"built.{table.partition('.')[2]}")
                                           .replace("{table}", f"lakehouse.{table}"))
                except duckdb.CatalogException as error:
                    answers.append({"table": table, "rows": [], "error": str(error)})
                    continue
                names = [column[0] for column in found.description]
                answers.append({"table": table, "rows": [dict(zip(names, row, strict=True)) for row in found.fetchall()]})
            return answers

        lines = []
        with mock.patch.object(document_comparison, "OF_THEM", "pnu >= '99'"), \
                self.assertRaisesRegex(contract_judge.NotCounted, "gold.parcel_ownership: Catalog Error"):
            document_comparison.ask(read, log=lines.append)
        told = [json.loads(line.removeprefix("document_comparison: ")) for line in lines]
        self.assertEqual({(row["table"], row["why"], row["renumbered"]): (row["parts"], row["places"], row["sample"])
                          for row in told}, {
            ("gold.parcel_energy_use", "same", False): (None, 1, ["9999910101100010000"]),
            ("gold.parcel_energy_use", "several documents in one", True): (None, 1, ["9999910101100020000"]),
            ("gold.parcel_energy_use", "differs", False): (["months"], 1, ["9999910101100030000"]),
            ("gold.parcel_energy_use", "known", False): (None, 1, ["9999910101100050000"]),
            ("gold.parcel_energy_use", "gone", False): (None, 1, ["9999910101100040000"]),
            ("gold.parcel_energy_use", "new", True): (None, 1, ["9999910101100060000"]),
            ("gold.parcel_energy_use", "gone, its number has no place", None): (None, 1, ["9999990101100090000"]),
            ("gold.parcel_demolition", "known", False): (None, 2, ["9999910101100010000", "9999910101100050000"]),
            ("gold.parcel_demolition", "differs", False): (["records"], 1, ["9999910101100030000"])})
        self.assertEqual({row["sido"] for row in told}, {"99"})

    def test_it_reads_the_rebuilds_the_lanes_write(self):
        branches = document_comparison.settings()[collect_lane.REBUILD_BRANCHES_ENV].split(",")
        written = {f"{table}={branch}" for lane in collect_lane.contract()["collect"]["lanes"]
                   for table, branch in collect_lane.rebuild_branches(lane).items()}
        self.assertEqual(len(branches), len(document_comparison.DOCUMENTS))
        self.assertLessEqual(set(branches), written)
        self.assertIn(document_comparison.ASKED_WITH, contract_check.writers())


if __name__ == "__main__":
    unittest.main()
