"""The page a reader is sent to: where the industries are printed, not where they are mentioned."""

from __future__ import annotations

import unittest

from document_text.industry_page import industry_page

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


if __name__ == "__main__":
    unittest.main()
