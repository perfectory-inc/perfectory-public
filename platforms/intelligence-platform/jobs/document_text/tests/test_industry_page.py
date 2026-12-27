"""The page a reader is sent to: where the industries are printed, not where they are mentioned."""

from __future__ import annotations

import unittest

from document_text.industry_page import industry_page, silent_of_industries

LISTED = "5. 주요 유치업종(변경없음)\n식료품 제조업(C10)\n기타 기계 및 장비 제조업(C29)\n6. 사업시행자"


class IndustryPageTest(unittest.TestCase):
    def test_the_page_that_lists_them_under_its_heading(self) -> None:
        self.assertEqual(industry_page(["표지", LISTED]), 2)
        self.assertEqual(industry_page(["가. 입주 대상업종 : 전기장비 제조업(C28)"]), 1)
        self.assertEqual(industry_page(["1) 입주대상업종", "구분 업종\nC28 전기장비"]), 2)
        self.assertEqual(industry_page(["○ 입주대상 업종\n- 한국표준산업분류상 전 제조업"]), 1)

    def test_a_mention_or_a_contents_page_is_not_it(self) -> None:
        self.assertIsNone(industry_page(["유치업종별 특성을 고려하여 제조업을 배치", "입주업종 4개 추가(C22, C25)"]))
        self.assertEqual(industry_page(["5. 주요 유치업종 ··· 2\n6. 사업시행자", *["토지조서\n" * 40] * 2, LISTED]), 4)

    def test_the_list_goes_before_the_plan_of_its_lots(self) -> None:
        self.assertEqual(industry_page(["다. 업종별 배치계획(변경)\n전기장비 제조업 1,000.0", LISTED]), 2)
        self.assertEqual(industry_page(["다. 업종별 배치계획(변경)\n전기장비 제조업 1,000.0"]), 1)

    def test_the_industries_are_looked_for_down_to_the_next_title(self) -> None:
        rows = "\n".join(f"{number},000.0" for number in range(1, 45))
        self.assertEqual(industry_page([f"나. 유치업종 배치계획(변경)\n{rows}", "C28 전기장비\n6. 토지이용계획"]), 2)
        self.assertIsNone(industry_page(["나. 유치업종 배치계획(변경없음)\n6. 토지이용계획", "C28 전기장비"]))

    def test_the_names_a_heading_and_an_industry_go_by(self) -> None:
        for heading in ("주요업종 계획", "○ 업종유치계획(변경)", "가. 업종특화계획", "다업종별배치계획", "유업종 배치계획", "1) 입주대상업종 변경있음"):
            for industry in ("석유화학제품 1,000.0", "연구개발 및 전문서비스업(59,60)", "금속가공제품 제조업"):
                with self.subTest(heading=heading, industry=industry):
                    self.assertEqual(industry_page(["표지", f"{heading}\n{industry}"]), 2)
        for told in ("- 입주대상업종 및 입주기업체의 자격 현행화", "- 유치업종 변경"):  # a line of the plan's history
            self.assertIsNone(industry_page([f"{told}\n식료품 제조업"]))

    def test_a_section_that_sends_the_reader_elsewhere_gives_way_to_the_list(self) -> None:
        sent = "2. 입주대상업종 및 입주자격\n○ 입주대상업종 (별표1과 같음)\n금속 제조업 우대\n가구 제조업 우대\n식품 제조업 우대"
        listed = "입주대상업종\n식료품 제조업(C10)\n가구 제조업(C32)"
        self.assertEqual(industry_page([sent, listed]), 2)
        self.assertEqual(industry_page([sent]), 1)

    def test_a_notice_is_silent_only_when_every_mention_is_known_to_say_nothing(self) -> None:
        for said in (
            "도로를 넓힌다",
            "5. 주요 유치업종 및 배치계획(변경없음): 게재생략",
            "동종업종 공장에서 생산된 제품에 한함",
            "사업종류 및 명칭",
            "유치업종 배치계획에 부합하는 공장",
            "첨단업종 유치를 통한 지역 발전",
            "입주업종 첨단화·고부가가치화 방안을 추가한다",
            "유치업종 배치계획(확장단지)(변경없음)",
            "관리기본계획에 부합하는 업종 불허용도 변경없음",
        ):
            with self.subTest(said=said):
                self.assertTrue(silent_of_industries([said]))
        for said in ("업종 현황표", "유\n치\n업\n종\n표", "유치업종을 다음과 같이 변경한다", "유치업종(연구개발업→교육서비스업)이 변경됨", "주요 유치업종(변경)"):
            with self.subTest(said=said):
                self.assertFalse(silent_of_industries([said]))


if __name__ == "__main__":
    unittest.main()
