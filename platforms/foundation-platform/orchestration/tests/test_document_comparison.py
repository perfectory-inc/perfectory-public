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


def land(zone="Z", moves=(1,), rights=(), more=0, years=None):
    """The land document's columns of a place; `years` of prices are told by those built by place alone."""
    price = {"price_per_m2": 5, "base_year": 2026, "base_month": 1, "announced_date": None}
    return (json.dumps([{"zone_code": zone}]), json.dumps({"area_m2": 1.0}), None, None,
            json.dumps(price | ({"history": [{"base_year": 2026 - year} for year in range(years)]} if years else {})),
            json.dumps([{"history_seq": move} for move in moves]),
            json.dumps([{"right_serial_no": f"{right:04}", "dong_name": ""} for right in rights]), len(rights) + more,
            json.dumps([{"zone_code": "R"}]) if years else None, json.dumps([]))


LAND_COLUMNS = ("zonings_json", "characteristics_json", "forest_ledger_json", "legal_dong_json", "price_json",
                "transfer_history_json", "land_rights_json", "land_right_total", "regulations_json", "road_addresses_json")
# The place's row read today and the one built: alike, an event told anew, an event lost, the zoning told otherwise, a
# right past the 200 a document tells, a right lost before them.
LANDS = {"1": (land(), land(years=2)), "2": (land(), land(moves=(2, 1), years=1)), "3": (land(moves=(1, 2)), land()),
         "4": (land(), land(zone="Y", moves=(1, 2))),
         "5": (land(rights=(1, 900)), land(rights=range(200), more=5)),
         "6": (land(rights=(1, 5)), land(rights=range(6, 206), more=5))}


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
        for schema, at in (("lakehouse.gold", 0), ("built", 1)):
            engine.execute(f"CREATE TABLE {schema}.parcel_profile (pnu VARCHAR, place_id VARCHAR, version_seq INTEGER, "
                           f"row_state VARCHAR, {' JSON, '.join(LAND_COLUMNS)} JSON)")
            engine.executemany(f"INSERT INTO {schema}.parcel_profile VALUES ({', '.join('?' * 14)})", [
                (f"99999102011000{lot}0000", f"L{lot}" if at else None, 1, None, *rows[at]) for lot, rows in LANDS.items()])
            engine.execute(created(schema, "gold.parcel_sub_parcel", "sub_parcels_json", ENERGY))
        engine.executemany("INSERT INTO lakehouse.gold.place_number VALUES (?, ?, 1, NULL)",
                           [(f"99999102011000{lot}0000", f"L{lot}") for lot in LANDS])
        engine.execute("DELETE FROM built.parcel_sub_parcel")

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
        *told, lands = [json.loads(line.removeprefix("document_comparison: ")) for line in lines]
        self.assertEqual(lands, {"table": "gold.parcel_profile", "sido": "99", "places": 6, "with_a_plan": 2,
                                 "with_regulations": 2, "with_road_addresses": 0, "with_a_price": 6,
                                 "with_several_years": 1, "most_years": 2})
        self.assertIn({"table": "gold.parcel_sub_parcel", "why": "none of them is built yet"}, told)
        self.assertEqual({(row["why"], *(row["parts"] or [])): [pnu[14] for pnu in row["sample"]]
                          for row in told if row["table"] == "gold.parcel_profile"}, {
            ("same",): ["1"], ("known", "transfers"): ["2"], ("differs", "transfers"): ["3"],
            ("differs", "transfers", "zonings"): ["4"], ("known", "right_total", "rights"): ["5"],
            ("differs", "right_total", "rights"): ["6"]})
        told = [row for row in told if row["table"] in ("gold.parcel_energy_use", "gold.parcel_demolition")]
        self.assertEqual({(row["table"], row["why"], row["renumbered"]): (row["parts"], row["places"], row["sample"])
                          for row in told}, {
            ("gold.parcel_energy_use", "same", False): (None, 1, ["9999910101100010000"]),
            ("gold.parcel_energy_use", "several documents in one", True): (None, 1, ["9999910101100020000"]),
            ("gold.parcel_energy_use", "differs", False): (["months"], 1, ["9999910101100030000"]),
            ("gold.parcel_energy_use", "known", False): (["latest_use_ym", "months"], 1, ["9999910101100050000"]),
            ("gold.parcel_energy_use", "gone", False): (None, 1, ["9999910101100040000"]),
            ("gold.parcel_energy_use", "new", True): (None, 1, ["9999910101100060000"]),
            ("gold.parcel_energy_use", "gone, its number has no place", None): (None, 1, ["9999990101100090000"]),
            ("gold.parcel_demolition", "known", False): (["records"], 2, ["9999910101100010000", "9999910101100050000"]),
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
