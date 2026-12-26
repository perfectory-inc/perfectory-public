"""The 유치업종 of a notice is its whole list, or none."""

import unittest

from document_text.facts import load_ksic
from document_text.industry_list import industries

KSIC = load_ksic()


def read(*pages: str) -> tuple[str, str]:
    outcome, listed = industries(list(pages), KSIC)
    return outcome, " ".join(each.division for each in listed)


class IndustryListTest(unittest.TestCase):
    def test_a_list_is_read_however_its_codes_are_printed(self) -> None:
        for printed in (
            "가. 주요 유치업종 : 식료품 제조업(C10), 전기장비 제조업(C28)",
            "1) 입주대상업종(변경)\n- 식료품 제조업(10)\n- 전기장비 제조업(28)",
            "○ 유치업종\nC10 식료품 제조업 C28 전기장비 제조업",
            "5. 주요 유치업종\n10. 식료품\n28. 전기장비",
            "⑴ 입주대상 업종\n① 식료품 제조업 (C10 : 한국표준산업분류)\n② 전기장비 제조업 (C-28)",
            "○\0주요유치업종(변경)\nC10, C28",
        ):
            with self.subTest(printed=printed):
                self.assertEqual(read(printed), ("read", "10 28"))

    def test_an_industry_says_where_it_stands_and_what_is_printed(self) -> None:
        _, listed = industries(["", "가. 유치업종\n식료품 제조업(C10),\n전기장비 제조업(C28)"], KSIC)
        self.assertEqual([(each.page, each.name, each.quote) for each in listed],
                         [(2, "식료품 제조업", "식료품 제조업(C10)"), (2, "전기장비 제조업", "전기장비 제조업(C28)")])

    def test_a_list_runs_over_its_pages_to_the_next_heading(self) -> None:
        self.assertEqual(read("가. 유치업종\n식료품 제조업(C10)", "전기장비 제조업(C28)\n나. 기반시설계획\n(32) 도로"), ("read", "10 28"))

    def test_a_line_cut_after_a_syllable_is_no_heading(self) -> None:
        self.assertEqual(read("1) 입주대상업종\n- 화학물질 및 화학제품 제조업(C20)\n※ 20119, 20421(도료 제조\n업) 입주 제한\n- 가구 제조업(C32)"), ("read", "20 32"))

    def test_what_is_barred_is_not_invited(self) -> None:
        self.assertEqual(read("가. 유치업종\n식료품 제조업(C10)\n제한업종 C12, C15"), ("read", "10"))
        self.assertEqual(read("가. 유치업종\n허용 제한업종 C12, C15")[0], "not_whole")
        self.assertEqual(read("가. 유치업종\n식료품 제조업(C10)\n가구 제조업(C32)을 제외한 업종")[0], "not_whole")

    def test_a_list_with_a_code_that_was_not_read_is_not_given(self) -> None:
        self.assertEqual(read("가. 유치업종\n식료품 제조업(C10)\n조립금속제품 제조업(D28)"), ("not_whole", ""))
        self.assertEqual(read("가. 유치업종\n식료품 제조업(C10)\n가구 제조업(C28)"), ("not_whole", ""))

    def test_a_range_or_any_manufacture_is_no_list(self) -> None:
        for printed in ("제조업(C10~C34)", "한국표준산업분류상 전 제조업, 식료품 제조업(C10)", "식료품 제조업(C10)\n제한업종 외 허용", "네거티브 구역 : 식료품 제조업(C10)"):
            with self.subTest(printed=printed):
                self.assertEqual(read(f"가. 유치업종\n{printed}"), ("range", ""))

    def test_the_prior_list_of_a_change_is_not_read(self) -> None:
        self.assertEqual(read("가. 유치업종(변경)\n기정 : 식료품 제조업(C10)\n변경 : 전기장비 제조업(C28)"), ("read", "28"))

    def test_the_list_a_title_calls_prior_is_not_read(self) -> None:
        self.assertEqual(read("○ 입주대상업종(기정)\n식료품 제조업(C10)\n○ 입주대상업종(변경)\n가구 제조업(C32)"), ("read", "32"))

    def test_a_part_of_a_division_is_not_the_division(self) -> None:
        self.assertEqual(read("가. 유치업종\n식료품 제조업(C10), 1차 철강 제조업(C241)"), ("not_whole", ""))
        self.assertEqual(read("가. 유치업종\n1차 금속 제조업(C24)\n※ C24는 철강관 제조업(C2413)에 한함"), ("not_whole", ""))
        self.assertEqual(read("가. 유치업종\n섬유제품 제조업;의복제외(13229)\n식료품 제조업(C10)"), ("not_whole", ""))
        self.assertEqual(read("가. 유치업종\n식료품 제조업(C10), 태양력 발전업(35114)"), ("read", "10"))

    def test_an_industry_said_without_its_code_leaves_the_list_unread(self) -> None:
        for printed in ("10,11 식료품 및 음료 제조업", "기타(전기·전자)", "기계, 금속, 전자, 목재·종이 등 제조업", "정보통신산업", "한국표준산업분류상 3개 업종"):
            with self.subTest(printed=printed):
                self.assertEqual(read(f"가. 유치업종\n전기장비 제조업(C28)\n{printed}"), ("not_whole", ""))

    def test_an_industry_the_change_takes_away_leaves_the_list_unread(self) -> None:
        for printed in ("가구 제조업(C32) 5,000 - △5,000 -", "C32 가구 제조업 (금회 제척)", "가구 제조업(C32, 제외)"):
            with self.subTest(printed=printed):
                self.assertEqual(read(f"가. 유치업종(변경)\n식료품 제조업(C10)\n{printed}")[0], "not_whole")
        self.assertEqual(read("가. 유치업종\n기정 변경\nC10 식료품 제조업 C10 식료품 제조업\nC32 가구 제조업 - -"), ("not_whole", ""))

    def test_a_note_says_what_no_list_may(self) -> None:
        self.assertEqual(read("가. 유치업종\n식료품 제조업(C10)\n※ 산업용지 전체가 C10~C33 제조업임"), ("range", ""))
        barred = "가. 유치업종\n식료품 제조업(C10)\n※ 다음 부지는 제조업 중 C11, C12,\nC15, C17은 입주제한업종으로 함"
        self.assertEqual(read(barred), ("named_elsewhere", ""))

    def test_the_power_of_a_roof_is_not_the_division_it_lies_in(self) -> None:
        listed = "가. 유치업종\n식료품 제조업(C10)\n전기, 가스, 증기 및 공기 조절 공급업(D35)"
        self.assertEqual(read(listed), ("read", "10 35"))
        self.assertEqual(read(listed + "\n※ D35는 건물 옥상에 한함"), ("read", "10"))

    def test_an_industry_named_elsewhere_leaves_the_list_in_doubt(self) -> None:
        listed = "가. 유치업종\n식료품 제조업(C10)\n나. 기반시설계획\n"
        self.assertEqual(read(listed + "블록 A 가구 제조업(C32)"), ("named_elsewhere", ""))
        self.assertEqual(read(listed + "지붕에는 전기, 가스, 증기 및 공기 조절 공급업(D35)만"), ("read", "10"))

    def test_two_lists_that_differ_are_not_given(self) -> None:
        self.assertEqual(read("가. 유치업종\n식료품 제조업(C10)", "가. 유치업종\n식료품 제조업(C10), 가구 제조업(C32)"), ("disagree", ""))

    def test_the_plan_adds_to_the_list_and_may_not_contradict_it(self) -> None:
        listed = "가. 주요 유치업종\n식료품 제조업(C10), 가구 제조업(C32)\n"
        self.assertEqual(read(listed + "나. 업종별 배치계획\n식료품 제조업(C10) 100.0"), ("read", "10 32"))
        self.assertEqual(read(listed + "나. 업종별 배치계획\n식료품 제조업(C10)\n가구 제조업(C32)\n음료 제조업(C11)"), ("read", "10 32 11"))
        self.assertEqual(read(listed + "나. 업종별 배치계획\n음료 제조업(C11)"), ("disagree", ""))

    def test_a_list_without_codes_and_none_at_all_differ(self) -> None:
        self.assertEqual(read("가. 유치업종\n식료품 제조업, 가구 제조업"), ("without_codes", ""))
        self.assertEqual(read("가. 유치업종 : 변경 없음"), ("not_stated", ""))
        self.assertEqual(read("입주기업 현황\n식료품 제조업(C10)"), ("not_stated", ""))


if __name__ == "__main__":
    unittest.main()
