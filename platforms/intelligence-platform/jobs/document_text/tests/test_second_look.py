"""What is made of the second reader's answer. Every name is made up; the model itself is asked in the image's own check."""

import unittest

from document_text import model, second_look


def told(text, *names, of_a_notice=False):
    """What is said of a text whose model is sure of `names`."""
    return second_look.tells_of_a_life(text, lambda _: [(name, 0.99) for name in names], of_a_notice)


class SecondLookTest(unittest.TestCase):
    def test_a_name_alone_may_be_shown(self):
        for text in ("소유자 홍길동", "현재 홍길동씨가 101호를 창고로 이용하고 있음.", "101호 관리인 홍길동과 면담함.", "공유자 홍길동 지분 2분의 1"):
            self.assertFalse(told(text, "홍길동"), text)
        for text in (
            "연번 지번 지목 면적 소유자\n1 999-1 전 1,234 홍길동\n2 999-2 답 567 임꺽정",
            "소재지 면적 권리자\n합성시 합성동 99-9 1,234 홍길동\n합성시 합성동 99-8 567 임꺽정",
            "연번 성명 물건 보상액(원)\n1 홍길동 창고 9,000,000\n2 임꺽정 과수 8,000,000",
        ):
            self.assertFalse(told(text, "홍길동", "임꺽정", of_a_notice=True), text)

    def test_what_someone_pays_for_a_place_is_theirs(self):
        for text in ("호수 성명 보 증 금 월세\n101호 홍길동 12,000,000 500,000", "2층 홍길동 월세 500,000원", "이용자 차임\n홍길동 500,000", "상호 대표 임대료\n가상 홍길동 500,000", "임차인 홍길동 전세금 9,000,000"):
            self.assertTrue(told(text, "홍길동"), text)
        self.assertFalse(told("2층 월세 500,000원, 보증금 9,000,000원"), "no name")
        # A table that goes on from the page before has no word for its sums. A notice's are of land.
        rows = "101호 홍길동 45.20 12,000,000 500,000\n102호 가상상사 45.20 12,000,000 500,000"
        self.assertTrue(told(rows, "홍길동"))
        self.assertFalse(told(rows, "홍길동", of_a_notice=True))
        self.assertFalse(told("소유자 홍길동\n대지 45.20 12,000,000 500,000", "홍길동"))
        # A bid's deposit is no rent, and a lease's in a notice is.
        self.assertFalse(told("입찰보증금은 입찰금액의 10% 이상. 담당자 홍길동, 문의 임꺽정", "홍길동", "임꺽정", of_a_notice=True))
        for text in ("임차인 홍길동 임대차보증금 12,000,000원", "임차자 홍길동 9,000,000", "홍길동 전세권 9,000,000"):
            self.assertTrue(told(text, "홍길동", of_a_notice=True), text)

    def test_a_tenant_not_known_to_be_a_company_closes_a_table_of_rents(self):
        head = "구분 임차인 성명 점유부분 보증금(원) 월세\n"
        for text in (
            head + "1 하늬 2층 전부 24,700,000 2,100,000",
            "호수 세입자\n(성명) 보증금 차임\n101호 하늬바람 24,700,000 2,100,000",
            head + "1 ㈜가상 2층 24,700,000 2,100,000\n2 하늬 3층 24,700,000 2,100,000",
        ):
            self.assertTrue(told(text), text)
        for text in (
            head + "1 ㈜가상 2층 전부 24,700,000 2,100,000\n2 공실 3층 -\n합계 24,700,000 2,100,000",
            "구분 층 보증금(원) 월세\n전면 2층 24,700,000 2,100,000",
            "임차인의 보증금은 시세를 참고하였습니다.\n대지 24,700,000 2,100,000",
        ):
            self.assertFalse(told(text), text)

    def test_a_home_is_theirs_and_land_is_not(self):
        for text in (
            "연번 성명 주소\n1 홍길동 합성시 합성로 12",
            "9 합성동 999-9 답 99 홍 길 동 합성시 합성동 12-3",
            "합성시 합성로 12 홍길동",
            "전입세대 홍길동 2099.01.02",
            "홍길동이 거주하고 있음",
            "권리자 및 기타사항\n채무자 김합성\n 경기도 합성시 합성동 99, 999동 999호",
        ):
            self.assertTrue(told(text, "홍길동", "홍 길 동", of_a_notice=True), text)
            self.assertTrue(told(text, "홍길동", "홍 길 동"), text)
        self.assertTrue(told("성 명 주 소\n홍길동 임꺽정", "홍길동", "임꺽정"))
        self.assertTrue(told("성 명 주 소\n홍길동\n가\n나\n다\n라\n합성시 가상구 합성로 12", "홍길동"), "far from the one name")
        for text in (
            "성 명 : 홍길동\n주 소 : 합성시 합성로 12",
            "지번 지목 성명 주소\n경기도 합성시 합성동\n999-1 답 99 홍길동\n12-3",
            "지번 지목 성명 주소\n합성해안로 9-9\n999-1 답 99 홍길동 미등기",
            "홍길동\n합성시 합성로 12",
            # What else the line says is not of them: a bank of their mortgage, a street, an office further on.
            "홍길동 합성시 합성동 12-3 근저당 가상은행",
            "소유자 홍길동 합성시 은행로 12",
            "조합원 홍길동 합성시 합성로 12",
            "대표소유자 홍길동 합성시 합성로 12",
            "홍길동 합성시 합성로 12 담당 가상과",
            "홍길동 합성시 합성동 주차장 12",
        ):
            self.assertTrue(told(text, "홍길동", of_a_notice=True), text)
        for text in ("㈜가상 대표 홍길동 합성시 합성로 12", "담당자 홍길동 합성시 합성로 12", "예금주 홍길동"):
            self.assertFalse(told(text, "홍길동", of_a_notice=True), text)

    def test_a_name_its_office_hid_a_part_of_closes_nothing_and_a_whole_one_beside_it_does(self):
        def told(text, *names, of_a_notice=False):
            # The model finds only what it is given, and may take what is left of a hidden name for one.
            return second_look.tells_of_a_life(text, lambda given: [(name, 0.99) for name in ("홍길", "홍 길", *names) if name in given], of_a_notice)

        head = "지번 지목 성명 주소\n"
        for hidden in ("홍**", "홍*동", "홍길*", "홍 길*", "홍ㅇ동", "홍〇동", "홍●동", "홍＊＊"):
            for text, whole, closes in (
                (f"세대주 {hidden} 전입 2099.9.9. 101호", "세대주 임꺽정 전입 2099.9.9. 102호", (False, True)),
                (f"{hidden} 월세 101호", "임꺽정 월세 102호", (False, True)),
                (f"임차인 보증금 월세\n1층 {hidden} 10,000,000 500,000", "2층 임꺽정 10,000,000 500,000", (False, True)),
                (f"{head}999-1 답 {hidden} 합성시 가상로 12, 3동 45호", "999-2 답 임꺽정 합성시 가상로 13", (False, True)),
                (f"가상면 999-1 답 99 99 {hidden}\n합성시 가상동 12-3\n가상면 999-2 전 99 99", "가상면 999-3 답 99 99 임꺽정\n합성시 가상동 12-4", (True,)),
                (f"권리자 및 기타사항\n채무자 {hidden} 경기도 합성시 합성동 99", "채무자 임꺽정 경기도 합성시 합성동 98", (False, True)),
            ):
                for of_a_notice in (False, True):
                    self.assertFalse(told(text, of_a_notice=of_a_notice), text)
                for of_a_notice in closes:
                    self.assertTrue(told(f"{text}\n{whole}", "임꺽정", of_a_notice=of_a_notice), text)
        self.assertFalse(told("월세 참고\n관리상태 ○ 양호 ○ 다소양호"))
        for whole in ("임 꺽 정*", "임꺽정*", "임꺽정 ○", "○임꺽정", "이 상 주*", "김 이수*", "김  이수*", "김\n이수*", "김 정 주*", "김합 ○"):
            self.assertTrue(told(f"월세 {whole}", whole.strip("*○ ")), whole)

    def test_a_list_of_land_that_goes_on_shows_no_home_near_a_name(self):
        land = "999-1 9-1 도 도 9.9 9.9 국(가상부)\n가상면 999-2 전 9.9 9.9 홍길동"
        for text in (land + " 1/2\n합성로 12", land + "\n서울특별시 합성구 가상동 12-", land + "\n가상동 3동 45호"):
            self.assertTrue(told("경기도 합성시\n" + text, "홍길동", of_a_notice=True), text)
        self.assertFalse(told("경기도 합성시\n가\n나\n다\n라\n" + land, "홍길동", of_a_notice=True))

    def test_a_family_is_theirs(self):
        for text in ("세대주 홍길동", "소유자의 자 홍길동이 무상으로 사용함.", "홍길동의 배우자", "상속인 홍길동"):
            self.assertTrue(told(text, "홍길동"), text)
        for text in ("소유자 홍길동, 다세대주택", "홍길동 운동장 남측", "학교법에 의거 주무관청 홍길동", "문의 처 홍길동"):
            self.assertFalse(told(text, "홍길동"), text)

    def test_who_answers_for_a_page_is_not_of_it(self):
        signed = "보증금 및 월세의 시세를 참고함.\n감정평가사 홍 길 동 (인)"
        self.assertFalse(told(signed, "홍 길 동"))
        self.assertFalse(told("보증금 시세\n감정평가사\n\n홍 길 동 (인)", "홍 길 동"))
        # An office at the end of one line is not of the name that starts the next, nor of the same name elsewhere.
        self.assertTrue(told("보증금\n홍길동 감정평가사\n임꺽정 101호", "홍길동", "임꺽정"))
        self.assertTrue(told(signed + "\n101호 홍길동", "홍길동"))
        # A company's head and an office's clerk, of a notice alone; whoever is listed under them is not theirs.
        heads = "회사명 대 표 자 월세\n가상 홍길동\n모의 임꺽정"
        self.assertFalse(told(heads, "홍길동", "임꺽정", of_a_notice=True))
        self.assertTrue(told(heads, "홍길동", "임꺽정"))
        self.assertTrue(told(heads + "\n연번 성 명 금액\n1 성춘향 1,000", "홍길동", "성춘향", of_a_notice=True))
        for head in ("대표소유자", "공유자 대표 성명", "대표 연락처", "회사 대표전화 02-0000-0000", "상호 대표번호"):
            self.assertTrue(told(head + " 월세\n가상 홍길동", "홍길동", of_a_notice=True), head)

    def test_what_the_model_is_not_sure_of_or_is_no_word_is_no_name(self):
        for word, sure in (("홍길동", 0.4), ("가", 0.99), ("1 -", 0.99), ("가상건설", 0.99), ("버스정류장", 0.9)):
            self.assertFalse(second_look.tells_of_a_life(f"월세 {word}", lambda _, word=word, sure=sure: [(word, sure)]), word)

    def test_a_place_or_a_word_the_model_takes_for_a_name_is_none(self):
        for text, taken in (
            ("성명 주소\n전정리 999-1 9.9*9.9\n전정리 산99 1식", "전정리"),
            ("성명 주소\n합성군 전정면 합성리 9", "전정면"),
            ("전정시 고시 제2099-1호\n전정 일반산업단지 합성시 합성로 12", "전정"),
        ):
            self.assertFalse(told(text, taken, of_a_notice=True), text)
        self.assertTrue(told("전정시 고시 제2099-1호\n소유자 전정 합성시 합성로 12", "전정", of_a_notice=True))
        # A name that ends as a village does stands without a lot somewhere, and a foreigner's starts with no surname.
        self.assertTrue(told("월세 500,000\n101호 홍길동\n홍길동 999-1", "홍길동"))
        self.assertTrue(told("월세 500,000\n홍길동 101호", "홍길동"))
        self.assertTrue(told("월세 500,000\n쯔엉가상 101호", "쯔엉가상"))

    def test_what_places_are_let_for_is_no_ones(self):
        self.assertFalse(told("건물 전체의 임대료 수준. 상가의 전면 홍길동", "홍길동"))
        for text in ("월 임대료 홍길동", "임대료 : 500,000 홍길동", "호 이름 임대료(원)\n1 홍길동 5"):
            self.assertTrue(told(text, "홍길동"), text)

    def test_a_page_that_says_nothing_of_a_life_is_not_asked_of(self):
        for text in (" \n", "본건은 북측으로 도로에 접함. 소유자 홍길동"):
            self.assertFalse(second_look.tells_of_a_life(text, lambda _: self.fail("asked")))

    def test_the_pieces_of_a_name_are_one_word(self):
        text = "101호 홍길동 45.20 임꺽정"
        pieces = [((0, 0), 0.9), ((0, 4), 0.0), ((5, 6), 0.9), ((6, 8), 0.5), ((9, 14), 0.01), ((15, 18), 0.3), ((0, 0), 0.9)]
        self.assertEqual(model.words(text, pieces), [("홍길동", 0.9), ("임꺽정", 0.3)])
        self.assertEqual(model.words("홍길동\n임꺽정", [((0, 3), 0.9), ((4, 7), 0.8)]), [("홍길동", 0.9), ("임꺽정", 0.8)])
        # The end of one stretch and the start of the next are not one.
        self.assertEqual(model.words(text, [((5, 6), 0.9), ((0, 0), 0.0), ((15, 18), 0.9)]), [("홍", 0.9), ("임꺽정", 0.9)])


if __name__ == "__main__":
    unittest.main()
