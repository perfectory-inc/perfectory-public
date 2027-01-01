"""Which pages of an appraisal may be shown, over texts made up for this: every name and number is synthetic."""

import unittest

from document_text.appraisal import (
    pages_of_doors,
    pages_to_show,
    says_more,
    tells_of_a_lease,
    may_tell_of_a_person,
    tells_of_a_person,
)
from document_text.drawn import is_a_letter_read

COVER = "감 정 평 가 서\n건명 산업단지 안의 공장\n의뢰인 한국자산관리공사"
TABLE = "(토지) 감정평가표\n의 뢰 인 한국자산관리공사 제 출 처 한국자산관리공사\n소 유 자 홍길동\n(대상업체명) (2099-99999-A01)"
OPINION = (
    "감정평가액의 산출근거 및 결정 의견\n1. 대상물건 개요\n본건은 공장용지로 이용 중임."
)
MAP = "위 치 도\n본건"
PLAN = "지 적 도\n축척"
PHOTO = "사 진 용 지\n본건 전경"


class PagesTest(unittest.TestCase):
    def shown(self, *texts, picture=0.0):
        return pages_to_show(list(texts), [picture] * len(texts))

    def test_a_page_not_known_is_left_out_whatever_it_says(self):
        self.assertEqual(self.shown(OPINION, "본건 토지의 형상은 대체로 평탄함."), [1])

    def test_an_owners_name_alone_holds_no_page_back(self):
        self.assertEqual(
            self.shown(COVER, TABLE, OPINION, MAP, PHOTO), [1, 2, 3, 4, 5]
        )
        for said in ("소유자 홍길동", "제시목록상 소유자가 임꺽*으로 등재되어 있음"):
            self.assertEqual(self.shown(OPINION + "\n" + said), [1], said)

    def test_what_is_drawn_of_who_lives_there_is_not_known_named_or_not(self):
        for said in (
            "세대주 임꺽정 전입일 2099. 1. 2",
            "전 입 세 대 : 없음",
            "전입세대확인서상 세대주는 임꺽정으로 등록되어 있음",
            "본건에 거주 중인 임꺽정",
            "공유자 임꺽정이 점유하고 있음",
            "임차인 임꺽정이 점유 중임",
            "공유자(임꺽정)측이 토지 전체를 점유·사용하여 온 것으로 탐문 조사됨",
            "임차권자 임꺽정",
            "홍** 2099-01-02 동거인",
            "권리자 및 기타사항\n채무자 김합성\n 경기도 합성시 합성동 99, 999동 999호",
        ):
            self.assertTrue(may_tell_of_a_person(said), said)

    def test_a_neighbourhood_and_a_thing_are_not_who_lives_there(self):
        for said in (
            "거주환경, 주거환경 조성상태",
            "감정평가에 관한 규칙에 의거 주된 방법으로",
            "점유 및 사용부분",
            "점유·사용 중인 부분",
            "다세대주택",
            "구조물의 하중",
        ):
            self.assertEqual(self.shown(OPINION + "\n" + said), [1], said)

    def test_only_a_notice_says_where_its_money_goes(self):
        terms = "입찰보증금은 온비드 지정계좌에 입금하여야 합니다."
        self.assertEqual(self.shown("공매공고\n" + terms), [1])
        self.assertEqual(self.shown(OPINION + "\n" + terms), [])

    def test_a_number_that_is_a_persons_holds_its_page_back(self):
        for said in (
            "임꺽정 990101-*******",
            "임꺽정 990101-1******",
            "생년월일 1959. 1. 1",
            "성명 합성인\n1959. 1. 1",
            "주 민 등 록 번 호",
            "연락처 010-9999-0000",
            "HP 010 9999 0000",
            "계좌번호",
            "예금주 홍길동",
            "국민은행 : 000-000-000000",
            "송 금 처 가상은행(합성인) 000-0000-0000-00",
            "HP ０１０－９９９９－０００１",
            "Phone010.9999.0001",
        ):
            self.assertTrue(tells_of_a_person(said), said)
            self.assertEqual(self.shown(OPINION + "\n" + said, OPINION), [2], said)

    def test_a_long_number_no_one_knows_holds_its_page_back_unless_it_is_the_papers_own(self):
        said, other = OPINION + "\n99-9999-9-99999", OPINION + "\n(99)9999-99999-9"
        self.assertEqual(self.shown(said, OPINION), [2])
        # An appraiser prints the number of their paper on each page.
        self.assertEqual(self.shown(said, said, OPINION), [1, 2, 3])
        self.assertEqual(self.shown(said, said, other), [1, 2])
        # One a page calls a person's, or that may be a mobile telephone, is not the paper's however often it is printed.
        self.assertEqual(self.shown(said, said, OPINION + "\n계좌번호 99-9999-9-99999", OPINION), [4])
        said = OPINION + "\nPhone010-9999-9999"
        self.assertEqual(self.shown(said, said, OPINION), [3])

    def test_an_offices_telephone_and_a_papers_number_are_not_a_persons(self):
        for said in (
            "TEL 02-0000-0000",
            "평가서번호 : 가상209901-01-001",
            "법인등록번호 110111-0999999",
            "연락처 010-0000-0000",
            "기준시점 2099. 1. 1",
        ):
            self.assertEqual(self.shown(OPINION + "\n" + said), [1], said)

    def test_a_page_whose_text_says_no_word_is_not_known(self):
        self.assertEqual(self.shown("", "- 12 -", "!# $%& 12"), [])

    def test_a_scan_is_not_known_by_the_text_laid_over_it(self):
        self.assertEqual(self.shown(OPINION, MAP, PLAN, PHOTO, picture=0.95), [])
        self.assertEqual(self.shown(OPINION, MAP, PLAN, PHOTO, picture=0.7), [2, 3, 4])
        self.assertEqual(self.shown(OPINION + "\n전경 위치도", picture=0.1), [])

    def test_a_word_drawn_and_not_said_is_more(self):
        self.assertTrue(says_more("2099-0001_\n홍길|동"))
        self.assertTrue(says_more("임 꺽 정"))
        # The firm's mark, the title in outlines, the lines of a table.
        self.assertFalse(
            says_more("(주)가상감정평가법인\n내 부 구 조 도\n게네 이이\n12")
        )

    def test_a_plan_with_a_table_of_its_tenants_is_known_by_what_is_drawn(self):
        self.assertTrue(tells_of_a_lease("호별배치도\n302\n임 대 내 역\n구분 보증금"))
        self.assertFalse(tells_of_a_lease("호별배치도\n301 302\n본건"))

    def test_a_letter_of_another_script_was_not_read(self):
        self.assertTrue(all(map(is_a_letter_read, "가ㄱA1.㎡ ※一(")))
        self.assertFalse(any(map(is_a_letter_read, "\u0a7f\u0891хԱ")))

    def test_a_font_that_says_other_syllables_leaves_its_page_out(self):
        self.assertEqual(self.shown(OPINION + "\n임눀가계 위입쀸눀", OPINION), [2])

    def test_a_photograph_of_a_door_is_known_by_its_caption_and_one_of_a_paper_is_left_out(self):
        for caption in ("본건 현관문", "402호 출입문 전경", "공동 출입구", "3층 복도", "제 1 7 층 제1701호"):
            sheet = f"사 진 용 지\n{caption}"
            self.assertEqual(self.shown(sheet, picture=0.3), [1], caption)
            self.assertEqual(pages_of_doors([OPINION, sheet]), {2}, caption)
        self.assertEqual(self.shown("사 진 용 지\n전기공급 제한 예정 알림", picture=0.3), [])
        for caption in ("본건 전경", "주위 환경", "소 재 지  가상시 가상동 1 제601호", "가상시 가상구 가상동 12-3 가상타워 6층 601호", "본건 내부"):
            sheet = f"사 진 용 지\n{caption}"
            self.assertEqual(self.shown(sheet, picture=0.3), [1], caption)
            self.assertEqual(pages_of_doors([sheet]), set(), caption)
        # An opinion that only speaks of the sheet.
        self.assertEqual(self.shown(OPINION + "\n별첨 사진용지와 같이 현관문이 있음."), [1])


if __name__ == "__main__":
    unittest.main()
