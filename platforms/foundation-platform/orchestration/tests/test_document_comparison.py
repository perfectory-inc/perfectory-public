"""The one question of the documents read today and those built by place (orchestration/foundation_dagster/
document_comparison.py; deleted with it). Its numbers are synthetic."""

import json
import re
import unittest
from unittest import mock

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import collect_lane, contract_check, contract_judge, document_comparison

NUMBERS = [("9999910101100010000", "A"), ("9999910101100020000", "B"), ("9999920101100020000", "B"),
           ("9999910101100030000", "C"), ("9999910101100040000", "D"), ("9999910101100050000", "E"),
           ("9999910101100060000", "F"), ("9999920101100060000", "F"), ("9999910101100070000", "G"),
           ("9999910101100080000", "H")]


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
          ("9999910101100050000", None, 1, energy(_202602=1)), ("9999910101100080000", None, 1, energy(_202602=1)),
          ("9999990101100080000", None, 1, energy(_202602=1)), ("9999990101100090000", None, 1, energy(_202602=1))]
ENERGY_BUILT = [("9999910101100010000", "A", 1, energy(_202602=1)), ("9999910101100020000", "B", 1, energy(_202602=1)),
                ("9999910101100030000", "C", 1, energy(_202602=2)),
                ("9999910101100050000", "E", 1, energy(_202603=5, _202602=1)),
                ("9999910101100060000", "F", 1, energy(_202602=1)), ("9999910101100070000", "G", 1, energy(_202602=1)),
                ("9999910101100080000", "H", 1, energy(_202602=2))]
# (its table, its key, its number, what it tells, the day it came, its state): C's usage was told anew, D's meter was
# taken away, and F is told under another number of its lot and under the code its dong had.
ELECTRICITY, GAS = "silver.building_energy_monthly_electricity", "silver.building_energy_monthly_gas"
TOLD = [(ELECTRICITY, "c", "9999910101100030000", "1", "2026-12-05", None),
        (ELECTRICITY, "c", "9999910101100030000", "2", "2026-12-21", None),
        (ELECTRICITY, "f", "9999920101100060000", "1", "2026-12-05", None),
        (ELECTRICITY, "h", "9999910101100080000", "1", "2026-12-05", None),
        (GAS, "d", "9999910101100040000", "1", "2026-12-05", None),
        (GAS, "d", "9999910101100040000", "1", "2027-01-05", "removed"),
        (GAS, "f", "9999930101100060000", "1", "2026-12-05", None)]
DEMOLITIONS = [("9999910101100010000", None, 1, demolition(("철거", None))),
               ("9999910101100030000", None, 1, demolition(("철거", None), ("멸실", None)))]
DEMOLITIONS_BUILT = [("9999910101100010000", "A", 1, demolition((None, "20250101"), ("철거", None))),
                     ("9999910101100030000", "C", 1, demolition(("철거", None))),
                     ("9999910101100050000", "E", 1, demolition((None, "20250101")))]


def permit(use, *days):
    return json.dumps({"records": [{"main_purpose_name": use}], "regular_inspections": {
        "total": len(days), "records": [{"processed_date": day} for day in days]} if days else None})


# An inspection more; one lost; the permit's use told otherwise.
PERMITS = [("9999910101100010000", None, 1, permit("U")), ("9999910101100030000", None, 1, permit("U", "20260101")),
           ("9999910101100040000", None, 1, permit("U"))]
PERMITS_BUILT = [("9999910101100010000", "A", 1, permit("U", "20260101")), ("9999910101100030000", "C", 1, permit("U")),
                 ("9999910101100040000", "D", 1, permit("V"))]


def beside(*others):
    return json.dumps({"on_other_parcels": [{"mgmt_key": "1", "other_pnu": pnu, "other_jibun": lot} for pnu, lot in others],
                       "on_other_total": len(others), "from_other_parcels": [], "from_other_total": 0})


# The other lot by its number of now; another lot.
SUB_PARCELS = [("9999910101100010000", None, 1, beside(("9999930101100060000", "6"))),
               ("9999910101100030000", None, 1, beside(("9999910101100060000", "6")))]
SUB_PARCELS_BUILT = [("9999910101100010000", "A", 1, beside(("9999910101100060000", "6"))),
                     ("9999910101100030000", "C", 1, beside(("9999910101100070000", "7")))]


def land(zone="Z", moves=(1,), rights=(), more=0, years=None):
    """The land document's columns of a place; `years` of prices are told by those built by place alone."""
    price = {"price_per_m2": 5, "base_year": 2026, "base_month": 1, "announced_date": None}
    return (json.dumps([{"zone_code": zone}]), json.dumps({"area_m2": 1.0}), None, None,
            json.dumps(price | ({"history": [{"base_year": 2026 - year} for year in range(years)]} if years else {})),
            json.dumps([{"history_seq": move, "moved_at": move % 10, "reason_code": "20", "reason": "R"} for move in moves]),
            json.dumps([{"right_serial_no": f"{right:04}", "dong_name": "", "ho_name": f"{right % 1000}"} for right in rights]),
            len(rights) + more,
            json.dumps([{"zone_code": "R"}]) if years else None, json.dumps([]))


LAND_COLUMNS = ("zonings_json", "characteristics_json", "forest_ledger_json", "legal_dong_json", "price_json",
                "transfer_history_json", "land_rights_json", "land_right_total", "regulations_json", "road_addresses_json")
# The place's row read today and the one built: alike, an event told anew, an event lost, the zoning told otherwise, a
# right past the 200 a document tells, a right lost before them; of two lots renumbered since, whose moves and rights the
# source counts anew, one told whole and one without a move and a right.
LANDS = {"1": (land(), land(years=2)), "2": (land(), land(moves=(2, 1), years=1)), "3": (land(moves=(1, 2)), land()),
         "4": (land(), land(zone="Y", moves=(1, 2))),
         "5": (land(rights=(1, 900)), land(rights=range(200), more=5)),
         "6": (land(rights=(1, 5)), land(rights=range(6, 206), more=5)),
         "7": (land(moves=(1, 2), rights=(1, 2)), land(moves=(11, 12), rights=(1001, 1002))),
         "8": (land(moves=(1, 2), rights=(1, 2)), land(moves=(11,), rights=(1001,)))}


def numbered(lot, at):
    """The number of a lot of LANDS in the documents read today (0) and in those built (1)."""
    return f"99999{'30201' if lot in '78' and not at else '10201'}1000{lot}0000"


def created(schema, table, document, rows):
    held = ", ".join(f"('{pnu}', {f"'{place}'" if place else 'NULL::VARCHAR'}, {version}, '{told}', NULL::VARCHAR)"
                     for pnu, place, version, told in rows)
    return (f"CREATE TABLE {schema}.{table.partition('.')[2]} AS "
            f"SELECT * FROM (VALUES {held}) t(pnu, place_id, version_seq, {document}, row_state)")


def held_by_sources(table):
    """The sources the question of `table` looks its places up in and the lots' registry, without a row."""
    for name in set(re.findall(r"lakehouse\.(silver\.\w+|gold\.place_id_registry)", document_comparison.question(table))):
        _, held, _ = contract_judge.contract_of(collect_lane.CONTRACTS / f"{name}.odcs.yaml")
        columns = ", ".join(f"{column['name']} {column['physicalType'].replace('array<string>', 'VARCHAR[]')}"
                            for column in held["properties"])
        yield f"CREATE TABLE IF NOT EXISTS lakehouse.{name} ({columns})"


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class TheDocumentsReadTodayAndThoseBuiltByPlace(unittest.TestCase):
    def test_every_place_is_told_with_what_became_of_its_document(self):
        engine = duckdb.connect()
        engine.execute("ATTACH ':memory:' AS lakehouse; CREATE SCHEMA lakehouse.gold; CREATE SCHEMA lakehouse.silver; "
                       "CREATE SCHEMA built")
        engine.execute("CREATE TABLE lakehouse.gold.place_number AS SELECT *, 1 AS version_seq, NULL::VARCHAR AS row_state "
                       f"FROM (VALUES {', '.join(map(str, NUMBERS))}) t(pnu, place_id)")
        for table, before, after in (("gold.parcel_energy_use", ENERGY, ENERGY_BUILT),
                                     ("gold.parcel_demolition", DEMOLITIONS, DEMOLITIONS_BUILT),
                                     ("gold.parcel_building_permit", PERMITS, PERMITS_BUILT),
                                     ("gold.parcel_sub_parcel", SUB_PARCELS, SUB_PARCELS_BUILT),
                                     ("gold.parcel_register_master", ENERGY, ENERGY)):
            document, _ = document_comparison.DOCUMENTS[table]
            engine.execute(created("lakehouse.gold", table, document, before))
            engine.execute(created("built", table, document, after))
        engine.execute("DELETE FROM built.parcel_register_master")
        for statement in {each for table in document_comparison.DOCUMENTS for each in held_by_sources(table)}:
            if "land_ownership" not in statement:
                engine.execute(statement)
        engine.executemany("""INSERT INTO lakehouse.silver.legal_dong_code_current BY NAME
          SELECT ? AS code, '9999910101' AS current_code, 'current' AS status, 1 AS hops""", [("9999930101",)])
        engine.executemany("""INSERT INTO lakehouse.gold.place_id_registry BY NAME SELECT 'parcel' AS unit, 'S' AS scope,
          ? AS place_id, ? AS current_code, ? AS status, 1 AS version_seq, ?::TIMESTAMP AS published_at_utc""", [
            ("F", "9999910101100060000", "current", "2026-12-27"), ("G", "9999910101100070000", "current", "2027-01-02"),
            ("Z", "9999990101100090000", "historic", "2027-01-02")])
        for table, *row in TOLD:
            engine.execute(f"""INSERT INTO lakehouse.{table} BY NAME SELECT ? AS mgmt_key, ? AS pnu, ? AS usage_amount,
              left($4, 7) AS vintage, $4::TIMESTAMP AS ingested_at_utc, $5 AS row_state""".replace("?", "{}").format(
                  "$1", "$2", "$3"), row)
        for schema, at in (("lakehouse.gold", 0), ("built", 1)):
            engine.execute(f"CREATE TABLE {schema}.parcel_profile (pnu VARCHAR, place_id VARCHAR, version_seq INTEGER, "
                           f"row_state VARCHAR, {' JSON, '.join(LAND_COLUMNS)} JSON)")
            engine.executemany(f"INSERT INTO {schema}.parcel_profile VALUES ({', '.join('?' * 14)})", [
                (numbered(lot, at), f"L{lot}" if at else None, 1, None, *rows[at]) for lot, rows in LANDS.items()])
        engine.executemany("INSERT INTO lakehouse.gold.place_number VALUES (?, ?, 1, NULL)",
                           {(numbered(lot, at), f"L{lot}") for lot in LANDS for at in (0, 1)})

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
        with mock.patch.object(document_comparison, "SIDOS", ("99",)), \
                self.assertRaisesRegex(contract_judge.NotCounted, "gold.parcel_ownership: Catalog Error"):
            document_comparison.ask(read, log=lines.append)
        *told, lands = [json.loads(line.removeprefix("document_comparison: ")) for line in lines]
        self.assertEqual(lands, {"table": "gold.parcel_profile", "sido": "99", "places": 8, "with_a_plan": 2,
                                 "with_regulations": 2, "with_road_addresses": 0, "with_a_price": 8,
                                 "with_several_years": 1, "most_years": 2})
        self.assertIn({"table": "gold.parcel_register_master", "why": "none of them is built yet"}, told)
        self.assertEqual({(row["why"], *(row["parts"] or [])): [pnu[14] for pnu in row["sample"]]
                          for row in told if row["table"] == "gold.parcel_profile"}, {
            ("same",): ["1"], ("known", "transfers"): ["2"], ("differs", "transfers"): ["3"],
            ("differs", "zonings"): ["4"], ("known", "right_total", "rights"): ["5"], ("differs", "rights"): ["6"],
            ("known", "rights", "transfers"): ["7"], ("differs", "right_total", "rights", "transfers"): ["8"]})
        self.assertEqual({row["sample"][0][14]: (row["moves"], row["moves_kept"]) for row in told if "moves" in row}, {
            "1": (1, 1), "2": (1, 1), "3": (2, 1), "4": (1, 1), "5": (1, 1), "6": (1, 1), "7": (2, 2), "8": (2, 1)})
        told = [row for row in told if row["table"] not in ("gold.parcel_profile", "gold.parcel_register_master")]
        energy_use, demolished, permitted, shared = (f"gold.parcel_{name}" for name in (
            "energy_use", "demolition", "building_permit", "sub_parcel"))
        (electricity, gas) = (name.partition(".")[2] for name in (ELECTRICITY, GAS))
        self.assertEqual({(row["table"], row["why"], *(row["anew"] or []), *(row["renamed"] or [])):
                          (row["parts"], [pnu[5:15] for pnu in row["sample"]]) for row in told}, {
            (energy_use, "same"): (None, ["1010110001"]),
            (energy_use, "several documents in one"): (None, ["1010110002"]),
            (energy_use, "known"): (["latest_use_ym", "months"], ["1010110005"]),
            (energy_use, "differs", electricity): (["months"], ["1010110003"]),
            (energy_use, "differs"): (["months"], ["1010110008"]),
            (energy_use, "gone", gas): (None, ["1010110004"]),
            (energy_use, "new", electricity, gas): (None, ["1010110006"]),
            (energy_use, "new, its lot was born since"): (None, ["1010110007"]),
            (energy_use, "gone, its lot ended since"): (None, ["9010110009"]),
            (energy_use, "gone, its number has no place"): (None, ["9010110008"]),
            (demolished, "known"): (["records"], ["1010110001", "1010110005"]),
            (demolished, "differs"): (["records"], ["1010110003"]),
            (permitted, "known"): (["regular_inspections"], ["1010110001"]),
            (permitted, "differs"): (["regular_inspections"], ["1010110003"]),
            (shared, "known"): (["on_other_parcels"], ["1010110001"]),
            (shared, "differs"): (["on_other_parcels"], ["1010110003"])})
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
