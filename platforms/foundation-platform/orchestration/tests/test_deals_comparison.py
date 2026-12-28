"""The two questions of the deals (orchestration/foundation_dagster/deals_comparison.py; deleted with it): placed by the
old rules and the new, and by a building's years as they are told and filled in. The numbers and names are synthetic."""

import json
import pathlib
import tempfile
import unittest
from functools import partial

try:
    import duckdb
except ImportError:  # pragma: no cover - CI installs it
    duckdb = None

from foundation_dagster import collect_lane, contract_judge, deals_comparison

TYPES = {"string": "VARCHAR", "timestamp": "TIMESTAMP", "long": "BIGINT", "double": "DOUBLE", "int": "INTEGER",
         "date": "DATE", "boolean": "BOOLEAN", "array<string>": "VARCHAR[]"}
WAS, NOW = "9999910101", "9999920101"
# {lot: (the number it is shown under, the others the door knows)}: a dong whose code changed, and in it B, F and G, whose
# lot number changed too, and E, whose former number only the lineage knows.
LOTS = {"A": (f"{NOW}100010000", [f"{WAS}100010000"]), "B": (f"{NOW}100070000", [f"{NOW}100050000"]),
        "C": (f"{NOW}100120000", []), "D": (f"{NOW}100130000", [f"{WAS}100130000"]), "E": (f"{NOW}100300000", []),
        "F": (f"{NOW}100710000", [f"{NOW}100820000"]), "G": (f"{NOW}100910000", [f"{NOW}100850000"]),
        "H": (f"{NOW}100920000", [f"{WAS}100920000"])}
LINEAGE = {"predecessor_pnu": f"{NOW}100210000", "successor_pnu": LOTS["E"][0], "relation": "registration_conversion",
           "grade": "official", "evidence_kind": "x", "evidence_ref": "x", "from_snapshot_id": "s1",
           "to_snapshot_id": "s2", "derivation_run_id": "run"}
READ = {"source_snapshot_id": "s1", "ingested_at_utc": "2026-01-01"}


def deal(key, town, jibun, area=300.0):
    return {"dataset_slug": "real_transaction_land_trade", "deal_ym": "202001", "row_key": key, "deal_date": "2020-01-05",
            "address_raw": f"합성도 {town} 가리", "jibun_raw": jibun, "land_area_m2": area, "land_use": "자연녹지",
            "jimok": "전", "cancelled": False, **READ}


def land(pnu, area, **more):
    return {"pnu": pnu, "land_category": "전", "area_m2": area, **READ, **more}


ROWS = {
    "silver.legal_dong_code": [
        {"region_cd": code, "full_name": f"합성도 {town} 가리", "status": status, "snapshot_date": "2099-01-01"}
        for code, town, status in ((WAS, "옛군", "폐지"), (NOW, "새시", "존재"))],
    "silver.legal_dong_code_current": [
        {"code": code, "current_code": NOW, "status": "current", "hops": hops} for code, hops in ((WAS, 1), (NOW, 0))],
    "gold.place_number": [{"pnu": pnu, "place_id": lot, "place_unit": NOW, "version_seq": 1}
                          for lot, (shown, others) in LOTS.items() for pnu in (shown, *others)],
    "gold.place_id_registry": [{"unit": "parcel", "scope": "99", "place_id": lot, "status": "current",
                                "current_code": shown, "version_seq": 1} for lot, (shown, _) in LOTS.items()],
    "silver.real_transaction": [
        deal("same", "새시", "1"), deal("same by the dong's former name", "옛군", "1"), deal("the door knows it", "새시", "5"),
        deal("the lineage alone knows it", "새시", "21"), deal("masked, same", "새시", "3*", 500.0),
        deal("masked, by a row under the former number", "새시", "1*", 660.0),
        deal("masked, that row a candidate more", "새시", "1*", 420.0), deal("masked, both its lands ended", "새시", "4*", 330.0),
        deal("masked, its land under another number then", "새시", "7*", 777.0), deal("masked, another land", "새시", "9*", 888.0)],
    "silver.land_characteristic": [land(shown, 420.0 if lot == "C" else 500.0, zone_name_1="자연녹지지역",
                                        data_reference_date="2026-01-01") for lot, (shown, _) in LOTS.items()],
    # D and H sold at the area they had then, which the register says under the dong's former code alone. F and G had their
    # other number by then, though a row under today's stands open too. Two lands no place has are 41 and 42.
    "silver.land_transfer_history": [
        land(pnu, area, moved_at=day, transfer_history_seq=at, parcel_history_seq=str(at)) for at, (pnu, area, day) in enumerate([
            (LOTS["C"][0], 420.0, "1990-01-01"), (LOTS["D"][1][0], 660.0, "1990-01-01"), (LOTS["D"][0], 500.0, "2024-01-01"),
            (LOTS["F"][0], 777.0, "1990-01-01"), (LOTS["F"][1][0], 700.0, "2010-01-01"), (LOTS["G"][0], 888.0, "1990-01-01"),
            (LOTS["G"][1][0], 650.0, "2010-01-01"), (LOTS["H"][1][0], 888.0, "1990-01-01"), (LOTS["H"][0], 500.0, "2024-01-01"),
            (f"{NOW}100410000", 330.0, "1990-01-01"), (f"{NOW}100420000", 330.0, "1990-01-01")])],
    "silver.parcel_lineage": [LINEAGE],
    "silver.parcel_lineage_run": [{"from_snapshot_id": "s1", "to_snapshot_id": "s2", "sido": "99", "derivation_run_id": "run",
                                   "row_count": 1, "derived_at_utc": "2026-01-01", "marker_id": "m"}],
    "silver.land_ownership": [], "silver.building_register_title": [], "silver.building_register_sub_parcel": [],
    "silver.housing_permit_act_outline": [], "silver.real_transaction_rejected": []}
# A house whose land's area says little, and the one building of the masked numbers that was approved in its year, which
# the register tells as a year alone; and one the year does not find either.
HOUSE = {"dataset_slug": "real_transaction_detached_house_trade", "jimok": None, "building_type": "단독"}
HOUSES = {**ROWS, "silver.real_transaction": [*ROWS["silver.real_transaction"],
                                              {**deal("found by its year", "새시", "1*"), **HOUSE, "build_year": 1978},
                                              {**deal("found by none", "새시", "1*"), **HOUSE, "build_year": 1991}],
          "silver.building_register_title": [
              {"pnu": LOTS["D"][0], "mgm_bldrgst_pk": key, "main_or_annex_kind": "main", "floor_area_m2": 99.0,
               "approval_year": year, "approval_date_raw": raw, "valid_from_utc": "2026-01-01", "ingested_at_utc": "2026-01-01"}
              for key, year, raw in (("a", None, "1978"), ("b", 2001, "20010301"), ("c", None, "미상"), ("d", None, "0000"))]}


def lakehouse(path, tables):
    """`tables` as the lakehouse holds them, every column typed as its contract types it."""
    contracts = json.loads((collect_lane.LAKEHOUSE_CONTRACTS / "industrial_complex_lakehouse_contracts.json")
                           .read_text(encoding="utf-8"))["contracts"]
    engine = duckdb.connect()
    engine.execute(f"ATTACH '{path}' AS lakehouse; CREATE SCHEMA lakehouse.gold; CREATE SCHEMA lakehouse.silver;")
    for table, rows in tables.items():
        columns = {column["name"]: TYPES[column["logical_type"]] for column in contracts[table]["columns"]}
        columns.setdefault("row_state", "VARCHAR")
        engine.execute(f"CREATE TABLE lakehouse.{table} ({', '.join(f'{name} {kind}' for name, kind in columns.items())})")
        for row in rows:
            engine.execute(f"INSERT INTO lakehouse.{table} ({', '.join(row)}) VALUES ({', '.join('?' * len(row))})",
                           list(row.values()))
    engine.close()


def answered(ask, tables):
    """The lines `ask` logs of a lakehouse that holds `tables`."""
    with tempfile.TemporaryDirectory() as folder:
        path = pathlib.Path(folder).as_posix() + "/lake.duckdb"
        lakehouse(path, tables)

        def read(queries):
            """As the publisher answers: a process a call, one SELECT closed around each question."""
            [(table, sql, _)] = queries
            with duckdb.connect() as engine:
                engine.execute(f"ATTACH '{path}' AS lakehouse (READ_ONLY)")
                found = engine.execute(f"SELECT to_json(q)::VARCHAR FROM ({sql.replace('{source}', f'lakehouse.{table}')}) AS q")
                return [{"table": table, "rows": [json.loads(row) for row, in found.fetchall()]}]

        lines = []
        ask(read, lines.append)
        return lines


@unittest.skipIf(duckdb is None, "duckdb is not installed")
class EveryDealIsPlacedBothWays(unittest.TestCase):
    def test_what_moved_a_deal_is_counted_by_its_reason_and_no_deal_is_told(self):
        lines = answered(partial(deals_comparison.ask, "silver.real_transaction_rejected", "99", 1, 60), ROWS)
        told = [json.loads(line.removeprefix("deals_comparison: ")) for line in lines]
        self.assertEqual({(row["masked"], row["what"], row["reason"]): row["deals"] for row in told if "what" in row}, {
            (False, "같음", None): 2, (False, "늘어남", "문이 아는 번호(지번이 바뀐 땅)"): 1,
            (False, "없어짐", "계보를 따라갔던 것"): 1, (True, "같음", None): 1,
            (True, "늘어남", "대장의 옛 번호 줄이 제 땅에 붙음"): 1,
            (True, "수만 다름", "대장의 옛 번호 줄이 제 땅에 붙음"): 1, (True, "땅 없이 여러 줄이던 것", None): 1,
            (True, "없어짐", "문이 아는 번호(지번이 바뀐 땅)"): 1,
            (True, "달라짐", "대장의 옛 번호 줄이 제 땅에 붙음 + 문이 아는 번호(지번이 바뀐 땅)"): 1})
        every = "앞자리○ 면적○ 지목○ 용도○ 이전일×"
        self.assertEqual({row["what"]: [row[name] for name in ("old_fits", "new_fits", "shares_a_lot", "why", "old_candidates", "new_candidates",
                                                               "old_land_still_a_candidate", "old_land_under_two_numbers")]
                          for row in told if row.get("old_fits") or row.get("new_fits")}, {
            "늘어남": [None, every, None, None, None, None, None, None], "달라짐": [every, every, False, None, None, None, False, True],
            "없어짐": [every, None, None, "그 지번대에 후보가 없음", 1, 0, False, True]})
        self.assertEqual((told[-1]["masked slices done"], told[-1]["of"]), (1, 1))
        self.assertNotRegex("".join(lines), r"99999\d|가리")

    def test_a_deal_the_filled_years_place_is_counted_and_no_deal_is_told(self):
        lines = answered(partial(deals_comparison.ask_years, "silver.real_transaction_rejected", "99"), HOUSES)
        told = [json.loads(line.removeprefix("deals_comparison: ")) for line in lines]
        self.assertEqual([(row["titles"], row["without_year"], row["still_without"]) for row in told if row["step"] == "years"],
                         [(4, 3, 2)])
        self.assertEqual({(row["dataset_slug"], row["what"], row["was"], row["now"]): row["deals"] for row in told if "what" in row},
                         {(HOUSE["dataset_slug"], "늘어남", None, "linked"): 1, (HOUSE["dataset_slug"], "같음", None, None): 1})
        self.assertNotRegex("".join(lines), r"99999\d|가리")

    def test_what_the_engine_says_of_a_value_leaves_the_value_out(self):
        def read(queries):
            return [{"table": table, "rows": [], "error": f"Could not convert string '합성도 가리 1' of {WAS} to INT32"}
                    for table, _, _ in queries]

        with self.assertRaisesRegex(contract_judge.NotCounted, "convert string … of … to INT32"):
            deals_comparison.ask("silver.real_transaction_rejected", "99", 1, 60, read, lambda _: None)


if __name__ == "__main__":
    unittest.main()
