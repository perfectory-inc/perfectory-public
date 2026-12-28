"""The pages a reader is sent to: the whole section the industries are printed in, not where they are mentioned."""

from __future__ import annotations

import unittest

from document_text.industry_page import industry_pages, own_pages, sections, silent_of_industries

LISTED = "5. 주요 유치업종(변경없음)\n식료품 제조업(C10)\n기타 기계 및 장비 제조업(C29)\n6. 사업시행자"
TABLE = "식료품 제조업(C10)\n가구 제조업(C32)\n전기장비 제조업(C28)"


def pages(texts: list[str]) -> list[int]:
    return industry_pages(texts, sections(texts), set(range(1, len(texts) + 1)))


def held(name: str, area: float, *, kin: bool = False) -> dict:
    return {"name": name, "official_area_m2": area, "kin": kin}


class IndustryPageTest(unittest.TestCase):
    def test_the_pages_that_list_them_under_their_heading(self) -> None:
        self.assertEqual(pages(["표지", LISTED]), [2])
        self.assertEqual(pages(["가. 입주 대상업종 : 전기장비 제조업(C28)"]), [1])
        self.assertEqual(pages(["1) 입주대상업종", "구분 업종\nC28 전기장비"]), [1, 2])
        self.assertEqual(pages(["○ 입주대상 업종\n- 한국표준산업분류상 전 제조업"]), [1])

    def test_a_mention_or_a_contents_page_is_none(self) -> None:
        self.assertEqual(pages(["유치업종별 특성을 고려하여 제조업을 배치", "입주업종 4개 추가(C22, C25)"]), [])
        self.assertEqual(pages(["5. 주요 유치업종 ··· 2\n6. 사업시행자", *["토지조서\n" * 40] * 2, LISTED]), [4])

    def test_every_section_of_them_is_shown_and_nothing_between(self) -> None:
        plan = "다. 업종별 배치계획(변경)\n전기장비 제조업 1,000.0\n라. 토지이용계획"
        self.assertEqual(pages([LISTED, "6. 사업시행자", plan, "토지조서", f"별표 1. 입주대상업종\n{TABLE}"]), [1, 3, 5])

    def test_the_industries_are_looked_for_down_to_the_next_title(self) -> None:
        rows = "\n".join(f"{number},000.0" for number in range(1, 45))
        self.assertEqual(pages([f"나. 유치업종 배치계획(변경)\n{rows}", "C28 전기장비\n6. 토지이용계획"]), [1, 2])
        self.assertEqual(pages(["나. 유치업종 배치계획(변경없음)\n6. 토지이용계획", "C28 전기장비"]), [])

    def test_the_names_a_heading_and_an_industry_go_by(self) -> None:
        headings = ("주요업종 계획", "○ 업종유치계획(변경)", "가. 업종특화계획", "다업종별배치계획", "유업종 배치계획", "1) 입주대상업종 변경있음", "【별첨 1】 유치업종", "#붙임2. 입주대상 세부업종")
        for heading in headings:
            for industry in ("석유화학제품 1,000.0", "연구개발 및 전문서비스업(59,60)", "금속가공제품 제조업", "582. 소프트웨어 개발 및 공급업", "영상·오디오 기록물 제작업[59]"):
                with self.subTest(heading=heading, industry=industry):
                    self.assertEqual(pages(["표지", f"{heading}\n{industry}"]), [2])
        for told in ("- 입주대상업종 및 입주기업체의 자격 현행화", "- 유치업종 변경"):  # a line of the plan's history
            self.assertEqual(pages([f"{told}\n식료품 제조업"]), [])

    def test_a_section_that_is_not_the_list_is_none(self) -> None:
        sent = "2. 입주대상업종 및 입주자격\n○ 입주대상업종 (별표1과 같음)\n금속 제조업 우대\n가구 제조업 우대\n3. 토지이용계획"
        beside = "※ 유치업종 : 전자부품 제조업\n1) 지원시설용지"
        for other in (sent, beside):
            self.assertEqual(pages([other]), [])
            self.assertEqual(pages([other, f"입주대상업종\n{TABLE}"]), [2])

    def test_a_section_goes_from_its_title_to_the_next_one(self) -> None:
        head = "합성시보\n제1호\n- 1 -\n"
        becomes = f"{head}(변경)\n{TABLE}"
        for title in ("6. 토지이용계획", "나. 입주자격"):
            with self.subTest(title=title):
                before = f"가. 입주대상업종(변경)\n(기정)\n{TABLE}"
                self.assertEqual(pages([before, becomes, f"{head}{title}\n가구 제조업"]), [1, 2])
                self.assertEqual(pages([before, becomes, f"{head}1) 도매업\n2) 소매업\n{title}"]), [1, 2, 3])
        # The list as it becomes may be numbered, and so may the industries, up to the title's next number.
        self.assertEqual(pages(["1) 입주대상업종\n기정\n식료품 제조업", f"2) 변경\n{TABLE}\n3) 입주자격"]), [1, 2])
        listed = "2. 유치업종\n" + "\n".join(f"{number}. 합성{number}" for number in range(1, 5))
        self.assertEqual(pages([listed, f"5. 가구 제조업\n{TABLE}\n6. 자금계획"]), [1, 2])
        self.assertEqual(pages([f"입주대상업종\n{TABLE}\n26. 의료, 정밀, 광학기기", "27. 의료, 정밀, 광학기기 제조업"]), [1, 2])
        # Where no title ends it, it goes to the last line that names one.
        self.assertEqual(pages([f"유치업종\n{TABLE}", "그 밖의 내용이 스무 자가 넘게 이어지는 다른 쪽의 글자이다."]), [1])

    def test_a_table_that_comes_after_the_other_titles_of_its_page_is_found(self) -> None:
        page = "6. 주요 유치업종 배치계획{}\n7. 토지이용계획\n가구 제조업 100.0"
        self.assertEqual(pages(["표지", page.format("")]), [2])
        self.assertEqual(pages([page.format("(변경없음)")]), [])

    def test_of_a_file_of_several_complexes_its_own_part_is_by_its_name_and_area(self) -> None:
        file = ["표지\n합성농공단지, 견본제2농공단지", "합성농공단지 9,999.0㎡", TABLE, "견본제2농공단지 8,888.4㎡\n합성농공단지 옆", TABLE]
        one, two = held("합성농공단지", 9999.0), held("가상견본제2농공단지", 8888.0)
        self.assertEqual(own_pages(file, one, [two]), {2, 3})
        self.assertEqual(own_pages(file, two, [one]), {4, 5})
        # Its name alone, or its area alone, is not enough; a file of its own needs neither.
        for other in (held("합성농공단지", 5555.0), held("다른농공단지", 9999.0)):
            self.assertEqual(own_pages(file, other, [two]), set())
            self.assertEqual(own_pages(file, other, []), {1, 2, 3, 4, 5})
        # One plan of both.
        both = ["합성1농공단지 9,999.0㎡\n합성2농공단지 8,888.0㎡", TABLE]
        for own, other in ((one, two), (two, one)):
            self.assertEqual(own_pages(both, {**own, "name": "합성농공단지"}, [{**other, "name": "합성농공단지"}]), {1, 2})

    def test_a_notice_of_a_part_alone_is_not_the_whole_complexs(self) -> None:
        part, whole = held("합성(외국인)", 9999.0, kin=True), held("합성산업단지", 99999.0, kin=True)
        self.assertEqual(own_pages(["합성 외국인투자지역 9,999.0㎡"], whole, [part]), set())
        self.assertEqual(own_pages(["합성 외국인투자지역 9,999.0㎡"], part, [whole]), {1})
        self.assertEqual(own_pages(["합성 외국인투자지역 9,999.0㎡\n합성산업단지 100,001.0㎡"], whole, [part]), {1})

    def test_a_notice_titled_with_a_part_is_not_the_whole_complexs(self) -> None:
        title = "합성일반산업단지(제1공구)\n관리기본계획 변경\n911,639.0㎡"
        whole = held("합성일반산업단지", 999999.0)
        for told in (title, title.replace("1", "")):
            self.assertEqual(own_pages([told], whole, []), set())
        self.assertEqual(own_pages([title], held("합성(1공구)", 999999.0), []), {1})
        self.assertEqual(own_pages([title, "총면적 999,999.0㎡"], whole, []), {1, 2})

    def test_a_page_with_a_list_is_shown_whatever_its_title(self) -> None:
        for page in (f"가. 업종재배치계획(변경없음)\n{TABLE}", f"2) 지원시설구역\n한국표준산업분류(중분류)\n{TABLE}", f"3. 입주대상업종 및 입주기업체의 자격에 관한 사항 (변경없음) 가. 입주대상업종 (변경없음) ○ 한국표준산업분류상 제조업으로 하되 환경오염이 우려되는 업체는 제외함\n{TABLE}"):
            with self.subTest(page=page):
                self.assertEqual(pages([page, "토지조서", LISTED]), [1, 3])
        # Two lines of them, or a list nothing calls so, are none; nor is a list alone, which names no newest notice.
        self.assertEqual(pages(["업종\n식료품 제조업\n가구 제조업", TABLE, LISTED]), [3])
        self.assertEqual(pages([f"업종\n{TABLE}"]), [])

    def test_what_may_not_come_in_is_shown_beside_the_list(self) -> None:
        listed = f"1) 입주대상업종\n{TABLE}\n2) 입주자격"
        rules = "\n".join(["○ 하루 폐수가 합성시 기준을 넘는 사업장"] * 4)
        for title in ("5) 입주제한", "나. 입주제한 업종 (변경없음)", "(3) 입주 제한업종"):
            with self.subTest(title=title):
                self.assertEqual(pages([listed, "3) 입주절차", f"{title}\n{rules}\n라. 환경관리계획"]), [1, 3])
        # It runs on to the title after it, whose page has only its head before that.
        head = "합성시보\n제1호\n- 3 -\n"
        self.assertEqual(pages([listed, f"3) 입주제한\n{rules}", rules, f"{head}4) 입주절차"]), [1, 2, 3])
        # The last of its level ends where the level above goes on, and a list of its own that starts over ends nothing.
        self.assertEqual(pages([f"마. 관리기준\n{listed}", f"3) 입주제한\n{rules}", f"바. 사후관리\n{rules}\n4) 안전관리"]), [1, 2])
        own = "\n".join(f"{at}. 합성 배출시설" for at in range(1, 6))
        self.assertEqual(pages([listed, f"4. 관리\n3) 입주제한\n{rules}", f"{own}\n4) 입주절차"]), [1, 2, 3])
        # A list whose first numbers were lost in other lines is of a level two above at most in looks.
        lost = f"2. 관리\n가. 기준\n1) 입주자격\n2) 입주제한\n{rules}\n3. 합성 제조업"
        self.assertEqual(pages([listed, lost, f"{rules}\n3) 입주절차"]), [1, 2, 3])
        # At the foot of a page a title runs on, or is only the name of what did not change.
        self.assertEqual(pages([listed, "5. 입주제한업종 : 합성법 및 같은 항에", rules, "6. 도면"]), [1, 2, 3])
        self.assertEqual(pages([listed, "5. 입주제한업종(변경없음)", rules, "6. 도면"]), [1])
        # Where it ends is not known, or nothing is under it, or no list is there to stand beside.
        self.assertEqual(pages([listed, f"3) 입주제한\n{rules}", rules, rules]), [1, 2])
        self.assertEqual(pages([listed, "3) 입주제한 : 변경없음\n4) 입주절차"]), [1])
        self.assertEqual(pages([f"3) 입주제한\n{rules}\n4) 입주절차"]), [])
        self.assertEqual(pages([listed, f"다른 업종은 입주제한\n{rules}"]), [1])

    def test_a_section_that_runs_on_into_anothers_part_shows_nothing(self) -> None:
        texts = [f"유치업종\n{TABLE}", f"업종\n{TABLE}\n6. 토지이용계획"]
        self.assertEqual(industry_pages(texts, sections(texts), {1, 2}), [1, 2])
        self.assertEqual(industry_pages(texts, sections(texts), {1}), [])

    def test_a_line_that_only_ends_like_an_industry_is_none(self) -> None:
        for line in ("제36조에 의한 사업", "12개 업종", "21. 농공업"):
            self.assertEqual(pages([f"1) 입주대상업종\n{line}\n2) 입주자격"]), [])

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
        for said in ("업종 현황표", "유\n치\n업\n종\n표", "유치업종을 다음과 같이 변경한다", "유치업종(연구개발업→교육서비스업)이 변경됨", "주요 유치업종(변경)", f"기업 유치계획\n{TABLE}"):
            with self.subTest(said=said):
                self.assertFalse(silent_of_industries([said]))


if __name__ == "__main__":
    unittest.main()
