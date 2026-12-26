"""Which pages tell who a person is, and which only look like it."""

from __future__ import annotations

import unittest

from document_text import person


class PersonTest(unittest.TestCase):
    def test_a_masked_or_whole_number_and_a_birth_date_are_a_persons(self) -> None:
        for text in (
            "소유자 합성인 990101-*******\n합성시 합성로 9",
            "990101-1******",
            "990101 – 2●●●●●●",
            "990101-1234568",
            "합성인(1999. 1. 1.생)",
            "생년월일: 990101",
        ):
            self.assertTrue(person.named(text), text)

    def test_a_companys_number_an_account_and_a_place_are_not(self) -> None:
        for text in (
            "법인등록번호 110111-0999999",
            "합성주식회사 110111-1234569",
            "합성신탁 110111-1******",
            "계좌 990-990101-12-345",
            "문서번호 999999-9999999",
            "1999.01.01 생합성동 99-9",
            "생년월일을 적습니다",
        ):
            self.assertFalse(person.named(text), text)


if __name__ == "__main__":
    unittest.main()
