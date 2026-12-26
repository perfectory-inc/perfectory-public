"""Which pages are cut out for a reader, and which never are."""

from __future__ import annotations

import tempfile
import unittest
import unittest.mock
from pathlib import Path

from document_text import excerpt

LEDGER = "연번 지번 지목 면적 소유자\n1 999-1 전 1,234 합성인\n2 산 99-2 임 567 합성인"


class ExcerptTest(unittest.TestCase):
    def test_a_page_of_lots_a_home_or_a_person_is_withheld(self) -> None:
        for text in (LEDGER, "합성시 합성로 9 합성아파트 999동 9999호", "주민등록번호 999999-1******", "999999–●●●●●●●", "청문통지서 공시송달 공고", "◦ 성 명 : 합성인\n◦ 주 소 : 합성시"):
            self.assertTrue(excerpt.withheld(text), text)
        for text in (
            "구분 면적 비율\n도로 1,234.0 10.0\n하천 567.0 5.0",
            "수용할 토지의 소재지, 지번, 지목, 면적, 소유자의 성명, 주소: 게재 생략",
            "서류의 공시송달방법: 해당없음\n법인등록번호 999999-0999999",
            "성명 : 합성시장\n성명 : 합성군\n성명 : 합성인(합성군수)\n성명 : (주)합성 대표이사 합성인",
        ):
            self.assertFalse(excerpt.withheld(text), text)

    def test_a_list_is_followed_to_the_page_it_ends_on(self) -> None:
        listed = ["유치업종\n식료품 제조업", "음료 제조업\n가구 제조업", "4. 사업시행자\n합성시장", "제조업"]
        self.assertEqual(excerpt.of_industries(listed, 1), 2)
        self.assertEqual(excerpt.of_industries(listed, 4), 4)

    def test_a_table_takes_the_next_page_only_when_its_last_row_is_there(self) -> None:
        self.assertEqual(excerpt.of_table(["합계 1,000", "공공시설용지 400.0"], 1, 400.0), 2)
        self.assertEqual(excerpt.of_table(["합계 1,000\n공공시설용지 400", "400"], 1, 400.0), 1)
        self.assertEqual(excerpt.of_table(["글자가 달리 적힌 표", "다른 쪽"], 1, 400.0), 1)

    def test_the_pages_end_before_the_first_one_withheld(self) -> None:
        same = unittest.mock.Mock(return_value=True)
        with (
            tempfile.TemporaryDirectory() as folder,
            unittest.mock.patch.object(excerpt, "cut", lambda _pdf, first, last, to, *way: to.write_text(f"{first}-{last}{way}")),
            unittest.mock.patch.object(excerpt, "shows_the_same", same),
        ):
            kept = excerpt.excerpt(Path("x"), ["제조업", "제조업", LEDGER], 1, 3, Path(folder))
            self.assertEqual((kept["first_page"], kept["last_page"]), (1, 2))
            self.assertEqual([file.name for file in Path(folder).iterdir()], [f"{kept['sha256']}.pdf"])
            self.assertIsNone(excerpt.excerpt(Path("x"), [LEDGER], 1, 1, Path(folder)))
            same.side_effect = [False, True]
            outlined = excerpt.excerpt(Path("x"), ["제조업"], 1, 1, Path(folder))
            self.assertEqual((Path(folder) / f"{outlined['sha256']}.pdf").read_text(), "1-1('-dNoOutputFonts',)")
            same.side_effect = [False, False]
            self.assertIsNone(excerpt.excerpt(Path("x"), ["제조업"], 1, 1, Path(folder)))
            self.assertEqual(len(list(Path(folder).iterdir())), 2)


if __name__ == "__main__":
    unittest.main()
