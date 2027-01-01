"""Which pages tell who a person is, and which only look like it."""

from __future__ import annotations

import json
import unittest
from pathlib import Path

from document_text import person

CASES = Path(__file__).resolve().parents[4] / "foundation-platform" / "config" / "personal-data-cases.json"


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

    def test_a_number_that_shows_all_its_digits_is_told_as_the_auctions_hide_it(self) -> None:
        for said, *shown in json.loads(CASES.read_text(encoding="utf-8"))["whole"]:
            self.assertEqual(person.whole(said), bool(shown), said)

    def test_a_companys_number_read_wrong_off_a_page_is_still_a_companys(self) -> None:
        self.assertTrue(person.whole("110111-1234568"))
        self.assertFalse(person.whole("110111-1234568", seen=True))
        self.assertTrue(person.whole("990909-1234567", seen=True))
        # Seven stars read as digits are one digit or two.
        self.assertFalse(person.whole("990909-5585558", seen=True))
        # One that checks as a person's does, of a child.
        self.assertTrue(person.whole("150211-3999994", seen=True))


if __name__ == "__main__":
    unittest.main()
