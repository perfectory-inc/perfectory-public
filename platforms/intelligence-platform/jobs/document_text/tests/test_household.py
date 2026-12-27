"""Who a page of a household register names, over rows made up for this."""

import unittest

from document_text import paper_check
from document_text.household import names_a_resident

HEAD = "전입세대확인서 세대순번 세대주 성명 전입일자 등록구분 동거인\n"
NO_ONE = "해당주소의 세대주가 존재하지 않음."


class HouseholdTest(unittest.TestCase):
    def test_a_row_of_a_name_and_the_day_they_moved_in_tells_who_lives_there(self):
        for row in (
            "1 세대주 홍길동 2099-01-02 거주자",
            "1 홍길동 2099.01.02 거주자 -",
            "가 홍 길 동 세대주 2099-01-02 말소",
            "가 홍길동 소유자 2099-01-02 미상 101호",
            f"나 {NO_ONE} 101\n1 홍길동 2099.01.02 거주자",
        ):
            with self.subTest(row):
                self.assertTrue(names_a_resident(HEAD + row))

    def test_a_sentence_says_it_too(self):
        self.assertTrue(names_a_resident("주민등록 전입세대는 1세대(세대주: 홍길\n동, 전입일자: 2099.01.02, 등록구분: 거주자)인 것으로 조사되었음."))
        self.assertTrue(names_a_resident("전입세대는 1세대[세대주:홍길동(거주불명자), 전입일자:2099.01.02.]"))

    def test_a_hidden_name_or_no_household_tells_no_one(self):
        for row in ("1 세대주 홍** 2099-01-02 거주자", "1 홍 ** 2099-01-02 거주자", "1 홍 길* 2099-01-02 거주자", "1 ○○○ 2099.01.02 거주자", NO_ONE):
            with self.subTest(row):
                self.assertFalse(names_a_resident(HEAD + row))

    def test_a_register_read_in_no_known_order_is_taken_to_name_someone(self):
        self.assertTrue(names_a_resident(HEAD + "2099-01-02\n1\n홍길동"))

    def test_another_page_is_not_a_register(self):
        self.assertFalse(names_a_resident("소유자 홍길동 2099.01.02 거주자"))
        self.assertFalse(names_a_resident("임차인은 전입세대확인서를 발급받아 확인하시기 바랍니다."))

    def test_a_sale_s_paper_with_one_is_withheld(self):
        row = HEAD + "1 세대주 홍길동 2099-01-02 거주자"
        self.assertTrue(paper_check.named(row))
        self.assertTrue(paper_check.scan_named(row))


if __name__ == "__main__":
    unittest.main()
