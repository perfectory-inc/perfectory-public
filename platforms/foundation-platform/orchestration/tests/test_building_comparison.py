"""The one question of the building documents read today and those made by place (orchestration/foundation_dagster/
building_comparison.py; deleted with it). Its numbers and names are synthetic."""

import json
import pathlib
import tempfile
import unittest

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import building_comparison, collect_lane, contract_check, contract_judge

BUILDINGS, PRICES = building_comparison.FOLDERS
TYPES = {"string": "VARCHAR", "timestamp": "TIMESTAMP", "long": "BIGINT", "double": "DOUBLE", "int": "INTEGER",
         "array<string>": "VARCHAR[]"}
WAS, NOW = "9999910900", "9999910100"
A, B, C, ENDED, NOWHERE = (f"{NOW}1000{lot}0000" for lot in (1, 2, 3, 4, 9))
# B's title is written under the code its dong had, which the numbers do not hold: the codes in force say it.
FORMER = f"{WAS}100020000"
OF_A_PERSON = "홍길순씨 축사"
SINCE = "2099-01-02"
METHOD = json.loads((collect_lane.LAKEHOUSE_CONTRACTS / "building-unit-handoff.json").read_text(encoding="utf-8"))[
    "relationship_evidence_policy"]["source_method"]


def title(pk, pnu, **more):
    return {"mgm_bldrgst_pk": pk, "pnu": pnu, "purpose_name_raw": "공장", "basement_floor_count": 0, **more}


def unit(pk, pnu, building=None):
    linked = {"building_mgm_bldrgst_pk": building, "building_link_method": METHOD, "building_link_source_record_id": "r",
              "building_link_input_sha256": "a" * 64} if building else {}
    return {"mgm_bldrgst_pk": pk, "pnu": pnu, "unit_row_id": pk, "dong_name_raw": OF_A_PERSON, "unit_label_ko": "1호",
            **linked}


PLACES = {"A": A, "B": B, "C": C}
ROWS = {
    "gold.place_number": [{"pnu": pnu, "place_id": place, "place_unit": NOW, "version_seq": 1}
                          for place, pnu in PLACES.items()],
    "gold.place_id_registry": [{"unit": "parcel", "scope": "99", "place_id": place, "status": "current",
                                "current_code": pnu, "version_seq": 1} for place, pnu in PLACES.items()],
    "gold.place_id_bridge": [{"unit": "parcel", "scope": "99", "place_id": place, "code": pnu, "valid_from": "",
                              "version_seq": 1} for place, pnu in {**PLACES, "D": ENDED}.items()],
    "silver.legal_dong_code_current": [{"code": WAS, "current_code": NOW, "status": "current", "hops": 1}],
    "silver.building_register_title": [
        title("t1", A), title("t2", FORMER), title("t3", C, purpose_name_raw="창고시설"),
        title("t4", A, approval_date_raw="1999"),
        # Loaded since: what was not read before is no other building, and another purpose is.
        title("t4", A, approval_date_raw="1999", approval_year=1999, height_m=9.5, ingested_at_utc=SINCE),
        title("t5", A), title("t5", A, purpose_name_raw="창고시설", dong_name_raw="가동", ingested_at_utc=SINCE),
        title("t6", A), title("t6", A, row_state="removed", ingested_at_utc=SINCE)],
    "silver.building_register_master": [
        {"mgmt_key": "m1", "pnu": C, "plot_area_m2": "1000", "building_area_m2": "300", "total_floor_area_m2": "500",
         "building_coverage_ratio": "30", "floor_area_ratio": "50", "parking_count": "0"},
        {"mgmt_key": "m2", "pnu": B, "building_area_m2": "300", "total_floor_area_m2": "123456789"}],
    "silver.building_register_unit": [unit("u1", A, "t1"), unit("u2", C)],
    "silver.building_register_unit_area": [], "silver.building_register_floor": [],
    "silver.building_register_sewage_facility": [],
    "silver.unit_official_price": [{"mgm_bldrgst_pk": pk, "base_date": "20990101", "price_won": 1000}
                                   for pk in ("u1", "u2")],
}


def told_of(pk, pnu, **more):
    """A unit as the documents read today tell of it, in the few words this test holds."""
    return {"register_pk": pk, "parcel_id": "a hash", "unit_pnu": pnu, "dong_name": OF_A_PERSON, "ho_name": "1호", **more}


def lakehouse(path, rows):
    """`rows` as the lakehouse holds them, every column typed as its contract types it."""
    contracts = json.loads((collect_lane.LAKEHOUSE_CONTRACTS / "industrial_complex_lakehouse_contracts.json")
                           .read_text(encoding="utf-8"))["contracts"]
    with duckdb.connect() as engine:
        engine.execute(f"ATTACH '{path}' AS lakehouse; CREATE SCHEMA lakehouse.gold; CREATE SCHEMA lakehouse.silver")
        for table, written in rows.items():
            columns = {column["name"]: TYPES[column["logical_type"]] for column in contracts[table]["columns"]}
            typed = ", ".join(f"{name} {kind}" for name, kind in {**columns, "row_state": "VARCHAR"}.items())
            engine.execute(f"CREATE TABLE lakehouse.{table} ({typed})")
            loaded = {"ingested_at_utc": "2026-12-16"} if "ingested_at_utc" in columns else {}
            for row in (loaded | row for row in written):
                engine.execute(f"INSERT INTO lakehouse.{table} ({', '.join(row)}) VALUES ({', '.join('?' * len(row))})",
                               list(row.values()))


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class TheBuildingDocumentsReadTodayAndThoseMadeByPlace(unittest.TestCase):
    def test_every_building_and_unit_is_told_with_what_became_of_it(self):
        with duckdb.connect() as engine:
            engine.execute(building_comparison.folder_of(PRICES)[3][0])
            ids = {pk: engine.execute("SELECT catalog_id(?, ?)", [kind, pk]).fetchone()[0]
                   for kind, pk in (("building", "t1"), ("building_unit", "u1"), ("building_unit", "u2"))}
        history = {"official_price_history": [{"base_date": "20990101", "price_won": 1000}]}
        factory = {"purpose_name": "공장", "built_year": None, "units": []}
        documents = [
            (A, [{"register_pk": "t1", **factory, "units": [told_of("u1", A, **history)]},
                 *({"register_pk": pk, **factory} for pk in ("t4", "t5", "t6"))], []),
            (C, [{"register_pk": pk, **factory} for pk in ("t3", "t9")], [told_of("u2", C, ho_name="2호")]),
            (ENDED, [{"register_pk": "t7", **factory}], []), (NOWHERE, [{"register_pk": "t8", **factory}], [])]
        prices = [(A, ids["t1"], [{"id": ids["u1"], **history}]),
                  (C, "00000000-0000-0000-0000-000000000000", [{"id": ids["u2"], "official_price_history": []}]),
                  (NOWHERE, "a building", [{"id": "a unit", **history}])]
        today = {
            BUILDINGS: [{"pnu": pnu, "version_seq": 1, "buildings_json": json.dumps(buildings, ensure_ascii=False),
                         "unlinked_units_json": json.dumps(units, ensure_ascii=False)}
                        for pnu, buildings, units in documents],
            PRICES: [{"pnu": pnu, "version_seq": 1, "building_id": building, "units_json": json.dumps(units)}
                     for pnu, building, units in prices]}
        lines = []
        with tempfile.TemporaryDirectory() as folder:
            path = pathlib.Path(folder).as_posix() + "/lake.duckdb"
            lakehouse(path, ROWS | today)

            def read(queries):
                """As the publisher answers: a process a call, one SELECT closed around each question."""
                [(table, sql, _)] = queries
                with duckdb.connect() as engine:
                    # Its session holds this macro already (duckdb_parquet_stage.rs): made once more, it is refused.
                    engine.execute("CREATE TEMP MACRO is_pnu(v) AS "
                                   "coalesce(regexp_full_match(v, '[0-9]{10}[1289][0-9]{8}'), false)")
                    engine.execute(f"ATTACH '{path}' AS lakehouse (READ_ONLY)")
                    sql = sql.replace("{source}", f"lakehouse.{table}")
                    found = engine.execute(f"SELECT to_json(q)::VARCHAR FROM ({sql}) AS q").fetchall()
                return [{"table": table, "rows": [json.loads(row) for row, in found]}]

            building_comparison.ask("silver.legal_dong_code_current", "99", read, lines.append)
        told = [json.loads(line.removeprefix("building_comparison: ")) for line in lines]
        said = {(row["part"], *row["differs"], *([row["why"]] if row["why"] else [])): (row["entries"], row["places"])
                for row in told if row["what"] == "newly says"}
        self.assertLessEqual({
            ("building", "built_year"): (1, 1), ("building", "height_m"): (1, 1), ("building", "is_annex"): (3, 2),
            ("building", "dong_name", "a register row of it is newer"): (1, 1),
            ("whole site", "floor_area_m2"): (1, 1), ("whole site", "building_coverage_ratio"): (1, 1),
            ("whole site", "floor_area_ratio"): (1, 1)}.items(), said.items())
        self.assertNotIn(("whole site", "parking_count"), said)
        self.assertNotIn(("building", "approval_date"), said)
        self.assertEqual({(row["table"], row["part"], row["what"], *(row["differs"] or []), row["why"]):
                          (row["entries"], row["places"]) for row in told if row["what"] != "newly says"}, {
            (BUILDINGS, "document", "same", None): (2, 2),
            (BUILDINGS, "document", "came", None): (1, 1),
            (BUILDINGS, "document", "gone", "its document is of no place"): (1, 0),
            (BUILDINGS, "document", "gone", "its lot has ended"): (1, 1),
            (BUILDINGS, "whole site", "came", None): (3, 3),
            (BUILDINGS, "card of a whole site", "as its areas say", None): (1, 1),
            (BUILDINGS, "card of a whole site in the nation", "its area is kept", "500 to 500"): (1, 1),
            (BUILDINGS, "card of a whole site in the nation", "its area is left out", "123456789 to 123456789"): (1, 1),
            (BUILDINGS, "building", "same", None): (2, 1),
            (BUILDINGS, "building", "differs", "purpose_name", None): (1, 1),
            (BUILDINGS, "building", "differs", "purpose_name", "a register row of it is newer"): (1, 1),
            (BUILDINGS, "building", "gone", "a register row of it is newer"): (1, 1),
            (BUILDINGS, "silver.building_register_title", "says otherwise since", None): (2, None),
            (BUILDINGS, "building", "came", "its number is a former one of this place"): (1, 1),
            (BUILDINGS, "building", "gone", "no register row"): (1, 1),
            (BUILDINGS, "building", "gone", "its document is of no place"): (1, 0),
            (BUILDINGS, "building", "gone", "its lot has ended"): (1, 1),
            (BUILDINGS, "unit of a building", "same", None): (1, 1),
            (BUILDINGS, "unit of no building", "differs", "ho_name", None): (1, 1),
            (PRICES, "document", "same", None): (2, 2),
            (PRICES, "document", "gone", "its document is of no place"): (1, 0),
            (PRICES, "priced unit", "same", None): (1, 1),
            (PRICES, "priced unit", "differs", "official_price_history", None): (1, 1),
            (PRICES, "priced unit", "gone", "its document is of no place"): (1, 0),
            (PRICES, "silver.building_register_title", "says otherwise since", None): (1, None)})
        self.assertNotRegex("".join(lines), r"99999\d|홍길순|호\"")

    def test_a_building_is_read_once_however_many_units_it_has(self):
        buildings = [{"register_pk": pk, "units": [told_of(f"{pk}-{at}", A, ho_name="가" * 300) for at in range(1000)]}
                     for pk in ("t1", "t2")]
        with duckdb.connect(config={"memory_limit": "200MB", "threads": 1}) as engine:
            engine.execute("CREATE TABLE kept AS SELECT 'A' AS place_id, ? AS buildings_json, '[]' AS unlinked_units_json",
                           [json.dumps(buildings, ensure_ascii=False)])
            entries = building_comparison.ENTRIES[BUILDINGS].replace("{documents}", "kept")
            told = engine.execute(f"SELECT holder, count(DISTINCT pk) FROM ({entries}) WHERE holder <> '' GROUP BY ALL ORDER BY ALL")
            self.assertEqual(told.fetchall(), [("t1", 1000), ("t2", 1000)])

    def test_what_the_engine_says_of_a_value_leaves_the_value_out(self):
        def read(queries):
            return [{"table": table, "rows": [], "error": f"Could not convert string '홍길순' of {A} to INT32"}
                    for table, _, _ in queries]

        with self.assertRaisesRegex(contract_judge.NotCounted, "convert string … of … to INT32"):
            building_comparison.ask("silver.legal_dong_code", "99", read, lambda _: None)

    def test_a_run_asks_it_with_a_table_it_judges(self):
        self.assertLessEqual(set(building_comparison.ONCE), set(contract_check.writers()))
        for table, ask in building_comparison.ONCE.items():
            self.assertIs(contract_check.ONCE[table], ask)


if __name__ == "__main__":
    unittest.main()
