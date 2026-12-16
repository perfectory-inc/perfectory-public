"""The views of `silver.legal_dong_code_change` that replaced the stored copies (root ADR-0145).

Codes are synthetic (the reserved 99999 range and the synthetic 시도 97–99), except the 27 baseline
pairs, which are read from their fixture file and dressed in made-up rows.
"""

from __future__ import annotations

import json
import sys
import unittest
from pathlib import Path

SPARK_DIR = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SPARK_DIR / "jobs"))

import legal_dong_code_change_pairs as pairs_job  # noqa: E402
import legal_dong_code_change_views as views  # noqa: E402
import vworld_parcel_editions as editions  # noqa: E402

BASELINE = json.loads((SPARK_DIR.parent / "contracts" / "sigungu-crosswalk-baseline.json").read_text(encoding="utf-8"))
CADASTRAL = pairs_job.cadastral_sido(editions.load())


def change(old, new, level, source="derived:code-go-kr:date+name:20990630", kind="pair"):
    return {"kind": kind, "old_code": old, "new_code": new, "level": level, "effective_date": "20990701", "source": source,
            "rule_verdict": "rule", "detail": None, "derivation_run_id": "run", "recorded_at_utc": None}


class SigunguCrosswalkViewTest(unittest.TestCase):
    def table(self):
        """The change table after a run that paired the baseline's merger: 시도, 시군구 and one 동 per 시군구."""

        merged = BASELINE["sido"][0]
        rows = [change(old + "00000000", merged["new_code"] + "00000000", "sido") for old in merged["old_codes"]]
        for pair in BASELINE["sigungu"]:
            rows.append(change(pair["old_code"] + "00000", pair["new_code"] + "00000", "sigungu"))
            rows.append(change(pair["old_code"] + "10100", pair["new_code"] + "10100", "eupmyeondong"))
        return rows

    def test_the_view_of_the_table_reproduces_the_27_baseline_pairs(self):
        crosswalk, review = views.sigungu_crosswalk_view(self.table(), CADASTRAL)
        expected = {(p["old_code"], p["new_code"]) for p in BASELINE["sigungu"]}
        self.assertEqual(len(expected), 27)
        self.assertEqual({(e["old_code"], e["new_code"]) for e in crosswalk["sigungu"]}, expected)
        self.assertEqual(crosswalk["sido"], [{"new_code": BASELINE["sido"][0]["new_code"],
                                              "old_codes": sorted(BASELINE["sido"][0]["old_codes"]), "effective_date": "20990701"}])
        self.assertEqual(review, [])

    def test_a_pair_recorded_twice_is_one_entry_and_other_kinds_are_not_pairs(self):
        rows = self.table()
        again = [{**row, "derivation_run_id": "run2"} for row in rows]
        noise = [{**rows[2], "kind": "note"}, {**rows[2], "old_code": None}]
        self.assertEqual(views.sigungu_crosswalk_view(rows + again + noise, CADASTRAL),
                         views.sigungu_crosswalk_view(rows, CADASTRAL))

    def test_a_split_sigungu_is_not_an_entry(self):
        # 심은 분리: 옛 시군구 하나가 두 새 시군구로 → 크로스워크 한 칸이 될 수 없다.
        rows = [change("9800000000", "9900000000", "sido"), change("9811000000", "9911000000", "sigungu"),
                change("9811000000", "9912000000", "sigungu", source="steward:a")]
        crosswalk, review = views.sigungu_crosswalk_view(rows, ["98"])
        self.assertEqual(crosswalk["sigungu"], [])
        self.assertEqual({item["reason"] for item in review}, {"not_one_to_one"})


class LeafPairWindowTest(unittest.TestCase):
    def test_only_pairs_effective_inside_the_window_both_ends_included(self):
        rows = [{**change("9999910100", "9999920100", "eupmyeondong"), "effective_date": "20990601"},
                {**change("9999910200", "9999920200", "eupmyeondong"), "effective_date": "20991001"},
                {**change("9999910300", "9999920300", "eupmyeondong"), "effective_date": "20991002"},
                {**change("9999910400", "9999920400", "eupmyeondong"), "effective_date": "20990531"},
                {**change("9999910500", "9999920500", "eupmyeondong"), "effective_date": None}]
        self.assertEqual(sorted(views.leaf_pairs(rows, "2099-06-01", "2099-10-01")), ["9999910100", "9999910200"])
        self.assertEqual(len(views.leaf_pairs(rows)), 5, "without a window every pair is a pair")


class SupersessionTest(unittest.TestCase):
    """Root ADR-0329: a `supersession` row withdraws a derived pair in every view; never a steward's."""

    INFERRED = change("9999910100", "9999910300", "eupmyeondong")
    OFFICIAL = change("9999910100", "9999910500", "eupmyeondong", source="official:parcel-history")
    WITHDRAWN = change("9999910100", "9999910300", "eupmyeondong", source="official:parcel-history", kind="supersession")

    def test_every_view_reads_the_pair_in_force(self):
        rows = [self.INFERRED, self.OFFICIAL, self.WITHDRAWN]
        self.assertEqual([(p["new_code"], p["source"]) for p in views.pair_rows(rows)], [("9999910500", "official:parcel-history")])
        self.assertEqual(views.leaf_pairs(rows), {"9999910100": {"9999910500": "official:parcel-history"}})
        self.assertEqual(views.renumbered_into(rows, {"9999910500"}), {"9999910100": "9999910500"})
        # Before the supersession the old code was a split of two pairs.
        self.assertEqual(len(views.leaf_pairs([self.INFERRED, self.OFFICIAL])["9999910100"]), 2)

    def test_a_steward_pair_is_never_withdrawn(self):
        steward = {**self.INFERRED, "source": "steward:steward-a"}
        self.assertEqual(views.leaf_pairs([steward, self.WITHDRAWN]), {"9999910100": {"9999910300": "steward:steward-a"}})

    def test_the_evidence_grades_order_a_person_then_the_official_record_then_the_inferences(self):
        ranks = [views.evidence_rank(source) for source in (
            "steward:a", "official:parcel-history", "derived:code-go-kr:date+name:20990701",
            "derived:parcel-jibun:a->b", "derived:children", "synthetic")]
        self.assertEqual(ranks, sorted(ranks))
        self.assertEqual(len(set(ranks)), len(ranks))


class RenumberedIntoTest(unittest.TestCase):
    """A 1:1 renumbering is translated into whichever side the served edition holds; nothing else is."""

    ROWS = [change("9799910100", "9899910100", "eupmyeondong"),  # renumbered with its 시도
            change("9799910221", "9899910221", "ri"),
            change("9999910300", "9999920300", "eupmyeondong"),  # split in two
            change("9999910300", "9999920400", "eupmyeondong"),
            change("9999910500", "9999920500", "eupmyeondong"),  # merged into one
            change("9999910600", "9999920500", "eupmyeondong"),
            change("9999910700", "9999910700", "eupmyeondong"),
            change("9999900000", "9999800000", "sigungu")]

    def test_new_codes_go_back_to_an_old_served_edition(self):
        served = {"9799910100", "9799910221", "9999910300", "9999910500", "9999910600"}
        self.assertEqual(views.renumbered_into(self.ROWS, served),
                         {"9899910100": "9799910100", "9899910221": "9799910221"})

    def test_old_codes_go_forward_to_a_new_served_edition(self):
        served = {"9899910100", "9899910221", "9999920300", "9999920400", "9999920500"}
        self.assertEqual(views.renumbered_into(self.ROWS, served),
                         {"9799910100": "9899910100", "9799910221": "9899910221"})

    def test_a_code_the_served_edition_holds_is_kept(self):
        served = {"9799910100", "9899910100"}
        self.assertEqual(views.renumbered_into(self.ROWS, served), {})

    def test_a_code_changed_twice_is_left_for_the_lineage(self):
        rows = [change("9999911100", "9999921100", "eupmyeondong"), change("9999921100", "9999931100", "eupmyeondong")]
        self.assertEqual(views.renumbered_into(rows, {"9999911100", "9999931100"}), {})


if __name__ == "__main__":
    unittest.main()
