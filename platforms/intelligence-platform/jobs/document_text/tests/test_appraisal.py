"""Which pages of an appraisal are its own, over texts made up for this: every name and number is synthetic."""

import unittest

from document_text.appraisal import (
    is_a_letter_read,
    owners,
    pages_to_show,
    people,
    says_more,
)

COVER = "감 정 평 가 서\n건명 산업단지 안의 공장\n의뢰인 한국자산관리공사"
TABLE = "(토지) 감정평가표\n의 뢰 인 한국자산관리공사 제 출 처 한국자산관리공사\n소 유 자 홍길동\n(대상업체명) (2099-99999-A01)"
OPINION = (
    "감정평가액의 산출근거 및 결정 의견\n1. 대상물건 개요\n본건은 공장용지로 이용 중임."
)
MAP = "위 치 도\n본건"
PHOTO = "사 진 용 지\n본건 전경"


class PeopleTest(unittest.TestCase):
    def test_a_person_is_told_from_a_company(self):
        self.assertEqual(people("홍길동\n(2099-99999-A01) "), {"홍길동"})
        self.assertEqual(people("홍 길 동\n(가상세무서 2099-99999)"), {"홍길동"})
        self.assertEqual(people("홍길동, 임꺽정"), {"홍길동", "임꺽정"})
        self.assertEqual(people("홍길동(망)\n[2099-99999-A01]"), {"홍길동"})
        self.assertEqual(people("무궁화신탁(홍길동)"), {"홍길동"})
        self.assertEqual(people("(주)가나다\n(2099-99999-A01)"), set())
        self.assertEqual(people("주식회사 가나다\n(수탁자:라마신탁주식회사)"), set())
        self.assertEqual(people(" - "), set())

    def test_what_is_neither_is_not_guessed(self):
        self.assertIsNone(people("홍길동 외 2인"))
        self.assertIsNone(people("홍길동체납자및공유자"))
        self.assertIsNone(owners(["-", ")"]))
        self.assertIsNone(owners(["홍길동", "홍길동 외 2인"]))
        self.assertEqual(
            owners(["-", "홍길동\n[가상세무서2099-99999-A01]"]), {"홍길동"}
        )


class PagesTest(unittest.TestCase):
    def shown(self, *texts, names=frozenset({"홍길동"}), picture=0.0):
        return pages_to_show(
            list(texts), [picture] * len(texts), None if names is None else set(names)
        )

    def test_the_appraisers_own_pages_are_shown_and_the_table_is_not(self):
        self.assertEqual(self.shown(COVER, TABLE, OPINION, MAP, PHOTO), [3, 4])

    def test_a_cover_is_never_shown_whatever_else_heads_it(self):
        self.assertEqual(
            self.shown(COVER, OPINION + "\n" + COVER, OPINION, names=set()), [3]
        )

    def test_a_table_with_a_column_for_owners_is_not_shown(self):
        table = OPINION + "\n기호 소재지 지목 용도지역 소유자 비고"
        self.assertEqual(self.shown(table, OPINION, names=set()), [2])

    def test_a_page_that_says_the_owners_name_is_left_out(self):
        self.assertEqual(self.shown(OPINION + "\n홍 길 동 의 토지", OPINION), [2])
        self.assertEqual(
            self.shown(
                OPINION + "\n소유자 임꺽정, 건물은 타인 소유임",
                OPINION + "\n소유자 미상의 건물",
            ),
            [2],
        )

    def test_a_day_near_a_name_costs_its_page_though_no_birth_is_spoken_of(self):
        # The word before the name is none that costs a page by itself.
        self.assertEqual(
            self.shown(OPINION + "\n성명 합성인\n1959. 1. 1", OPINION), [2]
        )

    def test_nothing_is_shown_of_one_whose_owner_was_not_read(self):
        self.assertEqual(self.shown(COVER, OPINION, names=None), [])

    def test_a_page_not_known_is_not_shown(self):
        self.assertEqual(
            self.shown("", "- 12 -", "공장 내부 모습입니다. 다른 설명은 없습니다."), []
        )

    def test_no_photograph_is_shown_and_a_map_is(self):
        self.assertEqual(self.shown(PHOTO, MAP, OPINION, picture=0.7), [2])
        self.assertEqual(self.shown(PHOTO, OPINION, picture=0.02), [2])

    def test_a_word_shaped_like_a_name_costs_its_page_whatever_it_is_said_of(self):
        for said in (
            "본건은 홍길순 외 3인 공유지분임",
            "이해관계인 홍 길 순 의 부재",
            "평가서번호 : 홍길순 담보물",
            "가상지사 홍길순",
            "담당 홍길동",
            "홍필갑 2분의 1",
        ):
            self.assertEqual(self.shown(OPINION + "\n" + said, names=set()), [], said)
        for said in (
            "이해관계인의 부재 및 폐문",
            "사 정 가 격과 표 준 지",
            "가상시 신정동 99 및 신정리 산 9",
            "가상구 신정동",
        ):
            self.assertEqual(self.shown(OPINION + "\n" + said, names=set()), [1], said)

    def test_who_lives_there_or_rents_it_is_not_shown(self):
        for said in (
            "조카가 살고 있음",
            "타인이 거주하고 있음",
            "그에 따라 임차료가 지급 중임",
            "각 호는 임대 중인 것으로 조사됨",
            "무상으로 본건을 사용 중임",
            "일부는 타인 점유 중으로 추정됨",
            "권 리 내 역 근저당권",
            "방매사례 전용 22㎡ (보증금 300만원/월세 35만원)",
            "방매사례 전용 ㎡ 원(보증금 만원/월세 )만원 300 35",
            "제시목록상 소유자가 임꺽*으로 등재되어 있음",
            "1,041 30,000 31,230,000 임꺽* \n지분",
            "1/2 2,800 36,715,000 '임**'氏",
            "17,160,000.- '임**'虀지분",
            "전체 평가액의 4분의1 (임**)을 가액으로",
            "473,404,692 임꺽* 22952 11,476",
            "탐문조사상 소유자 중 일인이 가끔 들러서 주택을 이용하는\n것으로 조사됨",
        ):
            self.assertEqual(self.shown(OPINION + "\n" + said), [], said)
        self.assertEqual(self.shown(OPINION + "\n임대관계 미상임"), [1])

    def test_the_sheet_that_names_who_signed_is_not_shown(self):
        self.assertEqual(
            self.shown(
                "감정평가서\n평가자 가상감정평가사사무소 / 성춘향\n서명해쉬", OPINION
            ),
            [2],
        )

    def test_a_scan_is_not_known_by_the_text_laid_over_it(self):
        self.assertEqual(self.shown(OPINION, MAP, picture=0.95), [])
        self.assertEqual(self.shown(OPINION, MAP, picture=0.7), [2])
        self.assertEqual(self.shown(OPINION + "\n전경 위치도", picture=0.1), [])

    def test_a_plan_that_is_a_picture_is_not_shown(self):
        self.assertEqual(self.shown("지 적 도\n축척", "호별배치도"), [1, 2])
        self.assertEqual(self.shown("지 적 도\n축척", "호별배치도", picture=0.1), [])

    def test_a_word_drawn_and_not_said_is_more(self):
        self.assertTrue(says_more("2099-0001_\n홍길|동"))
        self.assertTrue(says_more("임 꺽 정"))
        # The firm's mark, the title in outlines, the lines of a table.
        self.assertFalse(
            says_more("(주)가상감정평가법인\n내 부 구 조 도\n게네 이이\n12")
        )

    def test_a_letter_of_another_script_was_not_read(self):
        self.assertTrue(all(map(is_a_letter_read, "가ㄱA1.㎡ ※一(")))
        self.assertFalse(any(map(is_a_letter_read, "\u0a7f\u0891хԱ")))

    def test_the_papers_bound_in_with_it_are_not_shown(self):
        for page in (
            "공매대상 재산 현황조사서\n감정평가서 붙임",
            "등기사항전부증명서\n위치도",
            "부동산 임대차계약서\n사진용지",
            OPINION + "\n전입세대 열람 결과: 1세대",
            OPINION + "\n세대주 임꺽정",
            OPINION + "\n임꺽정 990101-*******",
        ):
            self.assertEqual(self.shown(page), [], page)
        # A kind of house has the word in it.
        self.assertEqual(self.shown(OPINION + "\n다세대주택 밀집지역임"), [1])


if __name__ == "__main__":
    unittest.main()
