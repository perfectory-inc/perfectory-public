"""Which pages tell who a person is, and which only look like it."""

from __future__ import annotations

import unittest

from document_text import person


class PersonTest(unittest.TestCase):
    def test_a_masked_or_whole_number_and_a_birth_date_are_a_persons(self) -> None:
        for text in (
            "소유자 합성인 990101-*******\n합성시 합성로 9",
            "990101-1******",
            "합성인 220725-1******",
            "합성인 110315-1******",
            "위탁자( , 1965 1 2 ) 홍길동 년 월 일생 에게",
            "990101 – 2●●●●●●",
            "990101-1234568",
            # Its last digit checks the others as a company's would, by chance.
            "990101-1234566",
            "990111-1234565",
            # Written against a masked name, or with another mark between.
            "합○○990101-1234568",
            "합**990101-1234568",
            "990101～1234568",
            "합성인(1999. 1. 1.생)",
            "생년월일: 990101",
            # Where birth dates are spoken of anywhere, any day may be one.
            "주민등록번호\n\n\n\n\n\n합성인 200101",
        ):
            self.assertTrue(person.named(text), text)

    def test_a_companys_number_an_account_and_a_place_are_not(self) -> None:
        for text in (
            "법인등록번호 110111-0999999",
            "합성주식회사 110111-1234569",
            "합성중공업주식회사 230111-0123453",
            "합성신탁 110111-1******",
            "합성○○110111-1234569*",
            "계좌 990-990101-12-345",
            "문서번호 999999-9999999",
            "1999.01.01 생합성동 99-9",
            "생년월일을 적습니다",
        ):
            self.assertFalse(person.named(text), text)

    def test_a_persons_home_in_a_register_is_told_and_a_companys_place_is_not(self) -> None:
        column = "순위번호 등 기 목 적 접 수 등 기 원 인 권리자 및 기타사항\n"
        for text in (
            "9 근저당권설정 채무자 김합성\n 서울특별시 합성구 합성로99길 9, 999호",
            # The columns before it run into the home's line.
            "전부및 제99호 설정계약 채무자 김합성\n김가명지분전부 경상남도 합성시 합성구 합성읍\n 99, 999동 999호",
            "공유자\n 김합성\n 광주 합성구 합성동 99-9 합성아파트\n 999-9999",
            "소유자 김합성 경기도 합성시 합성동 99",
            "김합성\n 합성군 합성읍 합성로 99",
            "근저당권설정 채무자 김합성\n",
        ):
            self.assertTrue(person.at_home(column + text), text)
            self.assertFalse(person.at_home(text), "not in a register")
        for text in (
            "수탁자 합성자산신탁주식회사 110111-0999999\n 서울특별시 합성구 합성로 999, 99층",
            "근저당권자 합성은행\n 서울특별시 합성구 합성로 99",
            "채권자 합성보증 주식회사\n 서울 합성구 합성로 99",
            "합성신탁주식회사 110111-0999999 단독소유 서울특별시 합성구 합성로 99",
            "합성지원의 가압류\n 경상남도 합성군 합성면 합성로 99",
            "권리자 합성시 9999\n[토지] 경기도 합성시 합성동 99-9 임야",
            "채무자 김합성\n채권최고액 금99,999,999원",
            "압류 권리자 합성시\n",
        ):
            self.assertFalse(person.at_home(column + text), text)

    def test_a_list_of_whose_the_land_is_tells_their_homes(self) -> None:
        for text in (
            "토지 소유자 비고\n주소 성 명 지분\n9 합성동 999-9 대 99 99 합성아파트",
            "[붙임] 토지등의 세목과 그 소유자 및 관계인의 성명·주소",
            "9 합성동 999-9 답 99 서울특별시 합성구 합성로99길, 103동 404호(합성동, 합성아파트) 김합성 -",
            "경기도 합성시 합성로 99 김합성 1/2\n경기도 합성시 합성로 88 이합성 1/2",
        ):
            self.assertTrue(person.at_home(text), text)
        for text in (
            "매수인의 성명(상호), 주소 및 연락처 등이 변경된 때에는",
            "사업시행자의 명칭 및 주소와 대표자의 성명",
            "경기도 합성시 합성로 99 주차장\n경기도 합성시 합성로 88 주차장",
            "소재지 경기도 합성시 합성동 99-9 101동 404호 소유자 김합성",
        ):
            self.assertFalse(person.at_home(text), text)

    def test_a_days_shape_near_a_name_is_a_birth_date_whatever_it_is_called(self) -> None:
        for text in (
            "성명 합성인\n1959. 1. 1\n합성시",
            "소유자\n합성인\n59.01.01",
            "임차인 590101",
        ):
            self.assertTrue(person.beside_a_name(text), text)
        for text in (
            "공고일 1999. 1. 1.\n입찰 방법",
            # Under a name alone, a day of the last years is a sale's or a register's.
            "소유자 합성인\n2024. 1. 1",
            "소유자 합성인\n관리번호 9959-010199-001",
        ):
            self.assertFalse(person.beside_a_name(text), text)


if __name__ == "__main__":
    unittest.main()
