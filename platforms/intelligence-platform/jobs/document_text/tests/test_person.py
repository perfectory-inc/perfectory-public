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
            # Where birth dates are spoken of anywhere, any day may be one.
            "주민등록번호\n\n\n\n\n\n합성인 200101",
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
