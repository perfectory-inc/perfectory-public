"""Which pages are cut out for a reader, and which never are."""

from __future__ import annotations

import unittest
from pathlib import Path

from document_text import excerpt

HOMES = "연번 성명 주소\n1 홍길동 합성시 합성로 12\n2 임꺽정 합성시 합성로 34"
BORN = "합성인 990101-1******"


class Said:
    """A file whose pages say `texts` and show `scans`, a blank page unless told."""

    def __init__(self, texts: list[str], scans: tuple[str, ...] = ()) -> None:
        self.texts = lambda: texts
        self.scan = lambda page: scans[page - 1] if scans else ""
        self.people = lambda text: [(name, 0.99) for name in ("홍길동", "임꺽정") if name in text]
        self.cut = lambda pages, _folder: {"sha256": str(pages), "size_bytes": 1}


class ExcerptTest(unittest.TestCase):
    def test_a_page_is_withheld_for_what_is_drawn_on_it_and_not_in_its_text(self) -> None:
        drawn = ("제조업", HOMES, "합성인 990101-1******", "중로 10 도로 37\n" * 3)
        self.assertEqual(list(excerpt.kept(Said(["제조업"] * 4, drawn), [1, 2, 3, 4])), [(1, True), (2, False), (3, False), (4, True)])

    def test_a_page_the_second_reader_finds_a_life_on_is_withheld(self) -> None:
        self.assertEqual(list(excerpt.kept(Said(["제조업", HOMES]), [1, 2])), [(1, True), (2, False)])

    def test_a_birth_date_withholds_a_page_and_a_name_or_a_lot_does_not(self) -> None:
        for text in ("주민등록번호 990101-1******", "합성인 2099.**.** 남 합성시", "한국명 생년월일 성별"):
            self.assertTrue(excerpt.tells(text, lambda _: []), text)
        for text in (
            "연번 지번 지목 면적 소유자\n1 999-1 전 1,234 합성인\n2 산 99-2 임 567 합성인",
            "구분 면적 비율\n도로 1,234.0 10.0\n하천 567.0 5.0",
            "성명 : (주)합성 대표이사 합성인\n개발기간 : 1995. 6. 16. ~ 1999. 9. 30.\n주소 : 합성로 57-1, 3층",
        ):
            self.assertFalse(excerpt.tells(text, lambda _: []), text)
            self.assertFalse(excerpt.tells(text, lambda _: [], is_drawn=True), text)

    def test_a_table_takes_the_next_page_only_when_its_last_row_is_there(self) -> None:
        self.assertEqual(excerpt.of_table(["합계 1,000", "공공시설용지 400.0"], 1, 400.0), 2)
        self.assertEqual(excerpt.of_table(["합계 1,000\n공공시설용지 400", "400"], 1, 400.0), 1)
        self.assertEqual(excerpt.of_table(["글자가 달리 적힌 표", "다른 쪽"], 1, 400.0), 1)

    def test_the_pages_end_before_the_first_one_withheld(self) -> None:
        reading = Said(["제조업", "제조업", BORN])
        self.assertEqual(excerpt.excerpt(reading, 1, 3, Path()), {"sha256": "[1, 2]", "first_page": 1, "last_page": 2})
        self.assertIsNone(excerpt.excerpt(Said([BORN]), 1, 1, Path()))
        # Pages that stand apart are shown without the ones withheld among them.
        apart = excerpt.excerpt_of(Said(["제조업", BORN, "제조업"]), [1, 2, 3], Path())
        self.assertEqual(apart, {"sha256": "[1, 3]", "first_page": 1, "last_page": 3, "pages": [1, 3]})
        self.assertIsNone(excerpt.excerpt_of(Said([BORN]), [1], Path()))
        self.assertIsNone(excerpt.excerpt_of(reading, [], Path()))
        # None that does not come out as it was.
        reading.cut = lambda _pages, _folder: None
        self.assertIsNone(excerpt.excerpt(reading, 1, 1, Path()))


if __name__ == "__main__":
    unittest.main()
