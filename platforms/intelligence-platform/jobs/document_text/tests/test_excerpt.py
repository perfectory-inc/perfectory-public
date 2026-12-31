"""Which pages are cut out for a reader, and which never are."""

from __future__ import annotations

import subprocess
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from document_text import excerpt

# What is drawn on a page is what a test says of it, and what the second reader finds on one: none, unless it does.
AS_DRAWN = {"drawn": lambda _pdf, pages, _to: iter(pages), "read_scan": lambda _page: "", "tells_of_a_life": lambda _text, _is_told_everyone: False}
HOMES = "연번 성명 주소\n1 홍길동 합성시 합성로 12\n2 임꺽정 합성시 합성로 34"
BORN = "합성인 990101-1******"


class ExcerptTest(unittest.TestCase):
    def setUp(self) -> None:
        drawn = unittest.mock.patch.multiple(excerpt, **AS_DRAWN)
        drawn.start()
        self.addCleanup(drawn.stop)

    def test_a_page_is_withheld_for_what_is_drawn_on_it_and_not_in_its_text(self) -> None:
        said = {1: "제조업", 2: HOMES, 3: "합성인 990101-1******", 4: "중로 10 도로 37\n" * 3}
        with unittest.mock.patch.object(excerpt, "read_scan", said.get):
            self.assertEqual(list(excerpt.kept(Path("x"), ["제조업"] * 4, [1, 2, 3, 4])), [(1, True), (2, False), (3, False), (4, True)])

    def test_a_page_the_second_reader_finds_a_life_on_is_withheld(self) -> None:
        with unittest.mock.patch.object(excerpt, "tells_of_a_life", lambda text, is_told_everyone: is_told_everyone and text == HOMES):
            self.assertEqual(list(excerpt.kept(Path("x"), ["제조업", HOMES], [1, 2])), [(1, True), (2, False)])

    def test_who_develops_a_complex_is_left_out_where_it_is_an_office_or_a_company(self) -> None:
        rest = "4. 토지이용계획\n합성동 9-9 전 1,234"
        for item in (
            "3. 사업시행자의 주소 및 성명(변경없음)\n가. 성 명 : 합성군수 홍길동\n나. 주 소 : 합성도 합성시 합성로 12\n",
            "3. 사업시행자의 성명 및 주소\n- 성 명 : ㈜합성개발 대표 홍길동\n- 주 소 : 합성시 합성구 합성로 34, 3층\n",
            "3. 사업시행자 성명, 주소\n합성주택공사 합성시 합성구 합성로 12 사장 홍길동\n",
        ):
            self.assertEqual(excerpt.without_its_developer(item + rest), rest)
            self.assertEqual(excerpt.without_its_developer("고시\n" + item), "고시")
            self.assertFalse(excerpt.tells(item + "4. 입주 업체\n" + HOMES.replace("성명", "업체"), is_drawn=True))
            self.assertTrue(excerpt.tells(item + "4. 토지 소유자\n" + HOMES, is_drawn=True))
            # A list of people right under it, without a head of its own.
            self.assertTrue(excerpt.tells(item + HOMES, is_drawn=True))
        head = "3. 사업시행자의 성명 및 주소\n"
        for item in (
            # A person who develops it, and one among companies.
            head + "- 홍길동(합성시 합성구 합성로 12)\n",
            head + "- ㈜합성개발(합성시 합성구 합성로 34)\n- 홍길동(합성시 합성구 합성로 12)\n",
            head + "가. 성 명 : ㈜합성개발\n나. 주 소 : 합성시 합성로 34\n다. 성 명 : 홍길동\n라. 주 소 : 합성시 합성로 12\n",
            head + "- 합성상사 대표 홍길동\n- 주소 : 합성시 합성로 12, 101동 1001호\n",
            # A list of land under it without a head, and one that does not end.
            head + "- ㈜합성개발\n소유자 지번 지목\n홍길동 9-9 전\n",
            head + "- ㈜합성개발\n" + "합성인 1,234\n" * 12,
        ):
            self.assertEqual(excerpt.without_its_developer(item + rest), item + rest)

    def test_a_birth_date_withholds_a_page_and_a_name_or_a_lot_does_not(self) -> None:
        for text in ("주민등록번호 990101-1******", "합성인 2099.**.** 남 합성시", "한국명 생년월일 성별"):
            self.assertTrue(excerpt.tells(text), text)
        for text in (
            "연번 지번 지목 면적 소유자\n1 999-1 전 1,234 합성인\n2 산 99-2 임 567 합성인",
            "구분 면적 비율\n도로 1,234.0 10.0\n하천 567.0 5.0",
            "성명 : (주)합성 대표이사 합성인\n개발기간 : 1995. 6. 16. ~ 1999. 9. 30.\n주소 : 합성로 57-1, 3층",
        ):
            self.assertFalse(excerpt.tells(text), text)
            self.assertFalse(excerpt.tells(text, is_drawn=True), text)

    def test_a_table_takes_the_next_page_only_when_its_last_row_is_there(self) -> None:
        self.assertEqual(excerpt.of_table(["합계 1,000", "공공시설용지 400.0"], 1, 400.0), 2)
        self.assertEqual(excerpt.of_table(["합계 1,000\n공공시설용지 400", "400"], 1, 400.0), 1)
        self.assertEqual(excerpt.of_table(["글자가 달리 적힌 표", "다른 쪽"], 1, 400.0), 1)

    def test_the_pages_end_before_the_first_one_withheld(self) -> None:
        def whole(_pdf: Path, pages: list[int], _cut: Path, _coarse: object = ()) -> list[int]:
            return pages

        same = unittest.mock.Mock(side_effect=whole)
        with (
            tempfile.TemporaryDirectory() as folder,
            unittest.mock.patch.object(excerpt, "cut", lambda _pdf, pages, to, *way, **_: to.write_text(f"{pages}{way}")),
            unittest.mock.patch.object(excerpt, "come_out", same),
        ):
            kept = excerpt.excerpt(Path("x"), ["제조업", "제조업", BORN], 1, 3, Path(folder))
            self.assertEqual((kept["first_page"], kept["last_page"]), (1, 2))
            self.assertEqual([file.name for file in Path(folder).iterdir()], [f"{kept['sha256']}.pdf"])
            self.assertIsNone(excerpt.excerpt(Path("x"), [BORN], 1, 1, Path(folder)))
            same.side_effect = [[], [1]]
            outlined = excerpt.excerpt(Path("x"), ["제조업"], 1, 1, Path(folder))
            self.assertEqual((Path(folder) / f"{outlined['sha256']}.pdf").read_text(), "[1]('-dNoOutputFonts',)")
            same.side_effect = [[], []]
            self.assertIsNone(excerpt.excerpt(Path("x"), ["제조업"], 1, 1, Path(folder)))
            self.assertEqual(len(list(Path(folder).iterdir())), 2)
            # Pages that stand apart are shown without the ones withheld among them.
            same.side_effect = whole
            apart = excerpt.excerpt_of(Path("x"), ["제조업", BORN, "제조업"], [1, 2, 3], Path(folder))
            self.assertEqual((apart["first_page"], apart["last_page"]), (1, 3))
            self.assertEqual((apart["pages"], (Path(folder) / f"{apart['sha256']}.pdf").read_text()), ([1, 3], "[1, 3]()"))
            self.assertIsNone(excerpt.excerpt_of(Path("x"), [BORN], [1], Path(folder)))
            self.assertIsNone(excerpt.excerpt_of(Path("x"), ["제조업"], [], Path(folder)))
            # The pages that come out, where some are enough.
            same.side_effect = [[1], [1, 3], [1, 3]]
            some = excerpt.cut_out(Path("x"), [1, 2, 3], Path(folder), some=True)
            self.assertEqual((Path(folder) / f"{some}.pdf").read_text(), "[1, 3]()")
            same.side_effect = [[], []]
            self.assertIsNone(excerpt.cut_out(Path("x"), [1, 2], Path(folder), some=True))

    def test_the_pictures_of_a_page_are_drawn_coarsely_where_asked(self) -> None:
        with unittest.mock.patch.object(excerpt.subprocess, "run") as run:
            excerpt.cut(Path("x"), [2, 5, 9], Path("to"), coarse={5, 7})
            told = run.call_args.args[0]
            self.assertIn("/is_coarse <<1 true>> 3 -1 roll known def", told[told.index("-c") + 1])
            self.assertEqual(told[-2:], ["-f", "x"])
            # A file without one is cut as it always was, to the same bytes.
            excerpt.cut(Path("x"), [2, 9], Path("to"), coarse={5})
            self.assertNotIn("-c", run.call_args.args[0])

    def test_a_picture_left_fine_is_seen(self) -> None:
        def drawn(*pictures: tuple[tuple[int, int, int, int], tuple[int, int]]) -> list[unittest.mock.Mock]:
            return [unittest.mock.Mock(**{"get_bounds.return_value": at, "get_px_size.return_value": size}) for at, size in pictures]

        self.assertTrue(excerpt.is_coarse(drawn()))
        self.assertTrue(excerpt.is_coarse(drawn(((0, 0, 248, 331), (331, 248)))))
        self.assertFalse(excerpt.is_coarse(drawn(((0, 0, 248, 331), (248, 331)), ((0, 0, 248, 331), (1200, 1600)))))

    def test_a_crash_on_one_file_is_that_files_and_a_refusal_is_told(self) -> None:
        for code, told in ((-11, None), (1, subprocess.CalledProcessError)):
            crash = unittest.mock.Mock(side_effect=subprocess.CalledProcessError(code, "gs"))
            with tempfile.TemporaryDirectory() as folder, unittest.mock.patch.object(excerpt, "cut", crash):
                if told:
                    self.assertRaises(told, excerpt.cut_out, Path("x"), [1], Path(folder))
                else:
                    self.assertIsNone(excerpt.cut_out(Path("x"), [1], Path(folder)))
                    self.assertEqual(crash.call_count, len(excerpt.WAYS))


if __name__ == "__main__":
    unittest.main()
