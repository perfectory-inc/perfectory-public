"""The fact rules and their checks.

Every page here is synthetic text shaped like the notice tables the rules were measured on;
no real complex, place or person is named.
"""

from __future__ import annotations

import unittest

from document_text.facts import land_use_facts, load_ksic, parcel_lot_facts, rule_facts, sale_price_facts
from document_text.pages import assemble, citation_holds

KSIC = load_ksic()


def pages_of(*texts: str, method: str = "text_layer"):
    return assemble([(method, text) for text in texts])


def land(pages):
    facts, unsolved = land_use_facts(pages)
    return {(f.value["category"], f.value["label"], f.value["parent"], f.value["area_m2"]) for f in facts}, unsolved, facts


class LandUseTest(unittest.TestCase):
    def test_a_flat_table_closes_on_its_total_and_ratios(self) -> None:
        pages = pages_of("가. 토지이용계획\n구 분 면 적 (㎡) 구성비(%) 비 고\n계 1,000 100.0\n산업시설용지 600 60.0\n지원시설용지 100 10.0\n공공시설용지 300 30.0\n나. 기반시설계획")
        got, unsolved, facts = land(pages)
        self.assertEqual(got, {("합계", "계", None, 1000.0), ("산업시설용지", "산업시설용지", None, 600.0), ("지원시설용지", "지원시설용지", None, 100.0), ("공공시설용지", "공공시설용지", None, 300.0)})
        self.assertEqual(unsolved, [])
        for fact in facts:
            self.assertEqual(fact.check, "table_total")
            self.assertTrue(citation_holds(pages, fact.page_number, fact.char_start, fact.char_end, fact.quote))

    def test_a_table_that_does_not_close_is_unsolved(self) -> None:
        pages = pages_of("토지이용계획\n계 1,000 100.0\n산업시설용지 600 60.0\n공공시설용지 300 30.0")
        got, unsolved, _ = land(pages)
        self.assertEqual(got, set())
        self.assertEqual(unsolved, [1])

    def test_a_ratio_that_disagrees_with_the_area_rejects_the_column(self) -> None:
        pages = pages_of("토지이용계획\n계 1,000 100.0\n산업시설용지 600 50.0\n공공시설용지 400 50.0")
        self.assertEqual(land(pages)[0], set())

    def test_subtotal_groups_take_their_name_from_the_merged_cell_beside_them(self) -> None:
        pages = pages_of(
            "토지이용계획\n구 분 면 적(㎡) 비 고\n합 계 1,000.0\n소계 700.0\n산업\n시설 공장용지 650.0\n용지\n폐기물처리장 50.0\n"
            "소계 300.0\n도로 200.0\n공공 녹지 60.0\n시설\n용지 배수지 40.0"
        )
        got, _, _ = land(pages)
        self.assertIn(("산업시설용지", "소계", None, 700.0), got)
        self.assertIn(("공장용지", "공장용지", "산업시설용지", 650.0), got)
        self.assertIn(("공공시설용지", "소계", None, 300.0), got)
        self.assertIn((None, "녹지", "공공시설용지", 60.0), got)
        self.assertIn((None, "배수지", "공공시설용지", 40.0), got)

    def test_the_changed_column_wins_over_the_prior_one(self) -> None:
        pages = pages_of("토지이용계획(변경)\n구 분 기정 증감 변경 구성비\n합 계 1,000 감) 10.0 990.0 100.0\n산업시설용지 600 감 10.0 590.0 59.6\n공공시설용지 400 - 400.0 40.4")
        got, _, facts = land(pages)
        self.assertIn(("산업시설용지", "산업시설용지", None, 590.0), got)
        self.assertEqual({f.value["column"] for f in facts}, {2})

    def test_a_table_goes_on_over_the_page(self) -> None:
        pages = pages_of("토지이용계획\n계 1,000 100.0\n산업시설용지 600 60.0", "- 7 -\n지원시설용지 100 10.0\n공공시설용지 300 30.0")
        got, _, facts = land(pages)
        self.assertEqual(len(got), 4)
        self.assertEqual({f.page_number for f in facts}, {1, 2})

    def test_a_total_read_only_in_part_is_not_solved(self) -> None:
        pages = pages_of("토지이용계획\n계 1,000 감x 10.0 990.0 100.0\n산업시설용지 600 감x 10.0 590.0\n공공시설용지 400 - 400.0")
        got, unsolved, _ = land(pages)
        self.assertEqual(got, set())
        self.assertEqual(unsolved, [1])


class IndustryTest(unittest.TestCase):
    def facts(self, text: str):
        return [f.value["ksic_division"] for f in rule_facts(pages_of(text), KSIC).facts if f.fact_kind == "invited_industry"]

    def test_a_code_counts_only_with_its_own_name(self) -> None:
        text = "주요유치업종\n◦ 섬유제품 제조업(13), 전기장비 제조업(28), 가구 제조업(30)\nC29 기타 기계 및 장비 제조업\n24.1차금속 제조업"
        self.assertEqual(self.facts(text), ["13", "28", "29", "24"])

    def test_a_section_letter_must_be_the_divisions(self) -> None:
        self.assertEqual(self.facts("유치업종\n전기장비 제조업(H28)"), [])

    def test_a_list_that_ends_in_an_exclusion_is_not_invited(self) -> None:
        text = "유치업종\n○ 금속가공제품 제조업(C25)\n음료 제조업(11), 담배 제조업(12),\n가죽, 가방 및 신발 제조업(15)\n미분류\n폐기물 수집, 운반, 처리 및 원료 재생업(38)을 제외한 업종"
        self.assertEqual(self.facts(text), ["25"])

    def test_a_prior_list_replaced_by_a_changed_one_is_not_read(self) -> None:
        text = "5. 주요 유치업종(변경)\n○ 기정 : 가구 제조업(C32)\n○ 변경 : 전기장비 제조업(C28)"
        self.assertEqual(self.facts(text), ["28"])

    def test_a_page_without_an_industry_section_yields_none(self) -> None:
        self.assertEqual(self.facts("입주현황\n전기장비 제조업(28)"), [])


class LotAndPriceTest(unittest.TestCase):
    def test_lot_rows_in_sequence_quote_up_to_the_included_area(self) -> None:
        text = "토지조서\n편입면적\n1 가나동 16 공 2,000.0 70.0 시청\n2 가나동 산20-1 잡 1,700.0 1,700.0 홍** 다라시 마바로 1\n3 가나리 21 전 900 450"
        facts = parcel_lot_facts(pages_of(text)[0])
        self.assertEqual([f.value["lot"] for f in facts], ["16", "산20-1", "21"])
        self.assertEqual(facts[1].quote, "2 가나동 산20-1 잡 1,700.0 1,700.0")  # no owner, no address
        self.assertTrue(all(f.check == "row_sequence" for f in facts))

    def test_a_gap_in_the_row_numbers_drops_the_page(self) -> None:
        self.assertEqual(parcel_lot_facts(pages_of("토지조서\n1 가나동 16 공 2,000 70\n3 가나동 18 전 500 500")[0]), [])

    def test_an_included_area_above_the_parcel_area_is_not_a_row(self) -> None:
        self.assertEqual(parcel_lot_facts(pages_of("토지조서\n1 가나동 16 공 70 2,000\n2 가나동 17 전 500 500")[0]), [])

    def test_a_sale_price_needs_its_label_and_unit(self) -> None:
        facts = sale_price_facts(pages_of("○ 분양가격 : 산업시설용지 352,000원/㎡ (부가세 별도)\n○ 면적 352,000㎡")[0])
        self.assertEqual([(f.value["won_per_unit"], f.value["per"]) for f in facts], [(352000.0, "㎡")])


if __name__ == "__main__":
    unittest.main()
