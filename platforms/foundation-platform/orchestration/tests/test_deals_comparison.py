"""The question of the deals (orchestration/foundation_dagster/deals_comparison.py; deleted with it): placed by the old
rules and the new. The numbers and names are synthetic."""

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


def deal(key, town, jibun, area=300.0, **more):
    return {"dataset_slug": "real_transaction_land_trade", "deal_ym": "202001", "row_key": key, "deal_date": "2020-01-05",
            "address_raw": f"합성도 {town} 가리", "jibun_raw": jibun, "land_area_m2": area, "land_use": "자연녹지",
            "jimok": "전", "cancelled": False, **READ, **more}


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
        deal("masked, its land under two numbers then", "새시", "7*", 777.0), deal("masked, a second land", "새시", "9*", 888.0),
        deal("masked, the lineage alone knows its land", "새시", "2*", 321.0)],
    "silver.land_characteristic": [land(shown, 420.0 if lot == "C" else 500.0, zone_name_1="자연녹지지역",
                                        data_reference_date="2026-01-01") for lot, (shown, _) in LOTS.items()],
    # D and H sold at the area they had then, which the register says under the dong's former code alone. F and G had their
    # other number by then, though a row under today's stands open too. Three lands no place has are 21, 41 and 42.
    "silver.land_transfer_history": [
        land(pnu, area, moved_at=day, transfer_history_seq=at, parcel_history_seq=str(at)) for at, (pnu, area, day) in enumerate([
            (LOTS["C"][0], 420.0, "1990-01-01"), (LOTS["D"][1][0], 660.0, "1990-01-01"), (LOTS["D"][0], 500.0, "2024-01-01"),
            (LOTS["F"][0], 777.0, "1990-01-01"), (LOTS["F"][1][0], 700.0, "2010-01-01"), (LOTS["G"][0], 888.0, "1990-01-01"),
            (LOTS["G"][1][0], 650.0, "2010-01-01"), (LOTS["H"][1][0], 888.0, "1990-01-01"), (LOTS["H"][0], 500.0, "2024-01-01"),
            (LINEAGE["predecessor_pnu"], 321.0, "1990-01-01"), (f"{NOW}100410000", 330.0, "1990-01-01"),
            (f"{NOW}100420000", 330.0, "1990-01-01")])],
    "silver.parcel_lineage": [LINEAGE],
    "silver.parcel_lineage_run": [{"from_snapshot_id": "s1", "to_snapshot_id": "s2", "sido": "99", "derivation_run_id": "run",
                                   "row_count": 1, "derived_at_utc": "2026-01-01", "marker_id": "m"}],
    # D's owner changed in the month after its deal: no other land of its block has all the deal says.
    "silver.land_ownership": [{"pnu": LOTS["D"][0], "ownership_changed_on": "2020-02-01", "ownership_change_reason": "소유권이전",
                               "data_reference_date": "2026-01-01", **READ}],
    "silver.building_register_title": [], "silver.building_register_sub_parcel": [],
    "silver.housing_permit_act_outline": [], "silver.real_transaction_rejected": []}
# Six lands alike, of which one is gone since and written under both codes of its dong: a deal lists five, and the old
# rule gave the one gone two of them.
ALIKE = [f"{NOW}1005{at}0000" for at in range(1, 6)]
SIX = {**ROWS,
       "gold.place_number": [*ROWS["gold.place_number"], *({"pnu": pnu, "place_id": pnu[14], "place_unit": NOW, "version_seq": 1}
                                                           for pnu in ALIKE)],
       "gold.place_id_registry": [*ROWS["gold.place_id_registry"], *(
           {"unit": "parcel", "scope": "99", "place_id": pnu[14], "status": "current", "current_code": pnu, "version_seq": 1}
           for pnu in ALIKE)],
       "silver.real_transaction": [deal("masked, one of six", "새시", "5*", 555.0)],
       "silver.land_transfer_history": [
           land(pnu, 555.0, moved_at="1990-01-01", transfer_history_seq=at, parcel_history_seq=str(at))
           for at, pnu in enumerate([*ALIKE, f"{WAS}100500000", f"{NOW}100500000"])]}

# Two lands of a block sold on one day with four others of the dong, and a seventh whose owner is written under the dong's
# former code: lands sold together are looked for among six at most, and the old rule counted six.
DAY = [f"{NOW}1{lot}0000" for lot in ("0061", "0062", "0151", "0152", "0153", "0154", "0155")]
SEVEN = {**ROWS,
         "gold.place_number": [*ROWS["gold.place_number"], *({"pnu": pnu, "place_id": f"day {pnu[11:15]}", "place_unit": NOW, "version_seq": 1}
                                                             for pnu in (*DAY, WAS + DAY[-1][10:]))],
         "gold.place_id_registry": [*ROWS["gold.place_id_registry"], *(
             {"unit": "parcel", "scope": "99", "place_id": f"day {pnu[11:15]}", "status": "current", "current_code": pnu, "version_seq": 1}
             for pnu in DAY)],
         "silver.real_transaction": [deal("masked, both lands of a day", "새시", "6*", 250.0)],
         "silver.land_characteristic": [land(pnu, area, zone_name_1="자연녹지지역", data_reference_date="2026-01-01")
                                        for pnu, area in zip(DAY, (100.0, 150.0, *[900.0] * 5), strict=True)],
         "silver.land_transfer_history": [],
         "silver.land_ownership": [{"pnu": pnu, "ownership_changed_on": "2020-03-01", "ownership_change_reason": "소유권이전",
                                    "data_reference_date": "2026-01-01", **READ} for pnu in (*DAY[:-1], WAS + DAY[-1][10:])]}

# A land 0.05 ㎡ over its deal, which is not under 0.05, though the doubles' difference is; and one 0.1 over it.
EDGE = [f"{NOW}1{lot}0000" for lot in ("0061", "0062")]
AT_THE_EDGE = {**SEVEN,
               "gold.place_number": [{"pnu": pnu, "place_id": pnu[14], "place_unit": NOW, "version_seq": 1} for pnu in EDGE],
               "gold.place_id_registry": [{"unit": "parcel", "scope": "99", "place_id": pnu[14], "status": "current", "current_code": pnu,
                                           "version_seq": 1} for pnu in EDGE],
               "silver.real_transaction": [deal("masked, at the edge", "새시", "6*", 1000.0), deal("masked, its land", "새시", "6*", 1000.1)],
               "silver.land_characteristic": [land(pnu, area, zone_name_1="자연녹지지역", data_reference_date="2026-01-01")
                                              for pnu, area in zip(EDGE, (1000.05, 1000.1), strict=True)]}

# Six factories, the owner of one land of each block changed in the month after its deal: the first of the block, which has
# no building but in block 1. What the deal says of its building is another land's in blocks 2 to 4: of one, of two alike, of
# one no place has. In block 5 it says nothing of it, and in block 6 the year alone.
FACTORIES = {1: (300.0, 2001, 150.0), 2: (400.0, 2002, 250.0), 3: (500.0, 2003, 350.0), 4: (600.0, 2004, 450.0), 5: (700.0, None, None),
             6: (800.0, 2006, None)}
BUILT = {"11": 1, "22": 2, "32": 3, "33": 3, "42": 4, "62": 6}
STANDING = ("11", "12", "21", "22", "31", "32", "33", "41", "51", "52", "61", "62")
number = "{}100{}0000".format
KNOWN = {**ROWS,
         "gold.place_number": [{"pnu": number(NOW, lot), "place_id": lot, "place_unit": NOW, "version_seq": 1} for lot in STANDING],
         "gold.place_id_registry": [{"unit": "parcel", "scope": "99", "place_id": lot, "status": "current", "current_code": number(NOW, lot),
                                     "version_seq": 1} for lot in STANDING],
         "silver.real_transaction": [
             deal(f"factory {block}", "새시", f"{block}*", area, dataset_slug="real_transaction_industrial_trade", jimok=None,
                  build_year=str(year) if year else None, building_area_m2=floor) for block, (area, year, floor) in FACTORIES.items()],
         "silver.land_characteristic": [land(number(NOW, lot), 1.0, zone_name_1="자연녹지지역", data_reference_date="2026-01-01")
                                        for lot in (*STANDING, "42")],
         "silver.land_transfer_history": [
             land(number(NOW, lot), FACTORIES[int(lot[0])][0] + (lot == "12"), moved_at="1990-01-01", transfer_history_seq=1, parcel_history_seq="1")
             for lot in (*STANDING, "42")],
         "silver.building_register_title": [
             {"mgm_bldrgst_pk": lot, "pnu": number(NOW, lot), "approval_year": str(FACTORIES[block][1]), "floor_area_m2": FACTORIES[block][2] or 1.0,
              "main_or_annex_kind": "main", "valid_from_utc": "2026-01-01"} for lot, block in BUILT.items()],
         "silver.land_ownership": [{"pnu": number(NOW, f"{block}1"), "ownership_changed_on": "2020-02-01", "ownership_change_reason": "소유권이전",
                                    "data_reference_date": "2026-01-01", **READ} for block in FACTORIES]}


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
            (False, "없어짐", "계보를 따라갔던 것"): 1, (True, "같음", None): 2,
            (True, "늘어남", "대장의 옛 번호 줄이 제 땅에 붙음"): 1,
            (True, "수만 다름", "대장의 옛 번호 줄이 제 땅에 붙음"): 1, (True, "땅 없이 여러 줄이던 것", None): 1,
            (True, "없어짐", "계보를 따라갔던 것"): 1, (True, "달라짐", "대장의 옛 번호 줄이 제 땅에 붙음"): 1})
        every = "앞자리○ 면적○ 지목○ 용도○ 이전일×"
        self.assertEqual({row["what"]: [row[name] for name in ("old_fits", "new_fits", "shares_a_lot", "why", "old_candidates", "new_candidates",
                                                               "old_land_still_a_candidate", "old_land_under_two_numbers")]
                          for row in told if row.get("old_fits") or row.get("new_fits")}, {
            "늘어남": [None, every.replace("이전일×", "이전일○"), None, None, None, None, None, None], "달라짐": [every, every, True, None, None, None, True, True],
            "없어짐": ["앞자리× 면적× 지목○ 용도○ 이전일×", None, None, "맞는 땅이 지금은 없는 지번", 1, 1, False, False]})
        self.assertEqual([(row["what"], row["old_right"], row["new_right"], row["both_right"]) for row in told if "what" in row and row["known"]],
                         [("늘어남", 0, 1, 0)])
        # D, F, G and H have a history under two numbers, and the one shown tells none of them whole.
        self.assertEqual([(row["lands_of_a_history_under_two_numbers"], row["lands_of_an_older_history_under_a_former_number"])
                          for row in told if row["step"] == "lots new"], [(4, 4)])
        self.assertEqual((told[-1]["masked slices done"], told[-1]["of"]), (1, 1))
        self.assertNotRegex("".join(lines), r"99999\d|가리")

    def test_a_deal_of_a_rare_reason_says_which_land_left_its_five_and_which_came(self):
        lines = answered(partial(deals_comparison.ask, "silver.real_transaction_rejected", "99", 1, 60), SIX)
        [row] = [row for row in (json.loads(line.removeprefix("deals_comparison: ")) for line in lines) if row.get("cut")]
        self.assertEqual((row["what"], row["reason"], row["cut"]), (
            "달라짐", "지금 없는 땅이 두 번호로 적혀 후보가 둘이던 것",
            "후보 7 -> 6, 그 가운데 지금 없는 땅 2 -> 1: 빠진 지금 없는 땅 0.1429(같은 값 7) -> 없음, "
            "든 지금 있는 땅 0.1429(같은 값 7) -> 0.1667(같은 값 6)"))
        self.assertNotRegex("".join(lines), r"99999\d|가리")

    def test_a_day_whose_lands_sold_are_seven_once_all_are_counted_is_a_reason_of_its_own(self):
        lines = answered(partial(deals_comparison.ask, "silver.real_transaction_rejected", "99", 2, 60, only=(1, 0)), SEVEN)
        rows = [json.loads(line.removeprefix("deals_comparison: ")) for line in lines]
        [row] = [row for row in rows if row.get("faced")]
        self.assertEqual((row["what"], row["reason"], row["faced"]), (
            "없어짐", "그날 팔린 땅을 다 세니 묶음이 없어지거나 생김",
            "같은 날 묶음 1 -> 0 [그날 팔린 땅: 6 -> 7], 한 필지 2 -> 2"))
        self.assertRegex(row["cut"], r"^후보 1 -> 0, .*: 빠진 지금 있는 땅 [\d.]+\(같은 값 2\) -> 없음, 빠진 지금 있는 땅")
        self.assertEqual((rows[-1]["masked slices done"], rows[-1]["of"]), (2, 2))
        self.assertNotRegex("".join(lines), r"99999\d|가리")

    def test_what_exact_areas_move_is_told_by_the_level_that_changed_and_the_sale_after_the_deal(self):
        lines = answered(partial(deals_comparison.ask, "silver.real_transaction_rejected", "99", 2, 60, only=()), AT_THE_EDGE)
        rows = [json.loads(line.removeprefix("deals_comparison: ")) for line in lines]
        self.assertEqual([[row[name] for name in ("moved", "crossed", "known", "deals", "right_before", "right_after")]
                          for row in rows if "moved" in row], [["없어짐", "한 필지 땅 1->2", True, 1, 1, 0]])
        self.assertEqual([[row[name] for name in ("apart", "pairs", "sold", "judged_otherwise")] for row in rows if "apart" in row],
                         [["1 = 0", 1, 1, 0], ["3 = 0.05", 2, 2, 1], ["4 <= 0.1", 1, 1, 0]])
        self.assertEqual((rows[-1]["masked slices done"], rows[-1]["slices weighed both ways"], rows[-1]["of"]), (0, 2, 2))
        self.assertNotRegex("".join(lines), r"99999\d|가리")

    def test_how_often_the_rule_names_a_land_known_without_it_is_told_by_tier_and_by_the_probability_it_gave(self):
        lines = answered(partial(deals_comparison.ask, "silver.real_transaction_rejected", "99", 2, 60, only=()), KNOWN)
        rows = [json.loads(line.removeprefix("deals_comparison: ")) for line in lines]
        self.assertEqual([[row[name] for name in ("dataset_slug", "now", "one", "deals", "known", "right_now")]
                          for row in rows if row["step"] == "how right by kind"], [
            ["real_transaction_industrial_trade", *of] for of in (
                ["candidate", False, 2, 2, 1], ["linked", True, 2, 2, 1], ["sole", True, 1, 1, 1], [None, True, 1, 1, 0])])
        # Of each probability, how often the land the building register tells is there, and the one the later sale tells.
        self.assertEqual({row["p_min"]: (row["best"], row["truths"]) for row in rows if row["step"] == "how right by probability"}, {
            0.999: (3, [[3, 3], [1, 3]]), 0.99: (1, [[0, 0], [1, 1]]), 0.9: (1, [[0, 0], [0, 1]]), 0.2: (1, [[0, 0], [0, 2]]),
            0.05: (0, [[0, 0], [1, 1]])})
        self.assertEqual((rows[-1]["slices judged"], rows[-1]["of"]), (2, 2))
        self.assertNotRegex("".join(lines), r"99999\d|가리")

    def test_what_the_engine_says_of_a_value_leaves_the_value_out(self):
        def read(queries):
            return [{"table": table, "rows": [], "error": f"Could not convert string '합성도 가리 1' of {WAS} to INT32"}
                    for table, _, _ in queries]

        with self.assertRaisesRegex(contract_judge.NotCounted, "convert string … of … to INT32"):
            deals_comparison.ask("silver.real_transaction_rejected", "99", 1, 60, read, lambda _: None)


if __name__ == "__main__":
    unittest.main()
