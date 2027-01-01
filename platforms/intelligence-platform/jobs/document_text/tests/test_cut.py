"""A few pages of a PDF as a file of their own: as they were, or none."""

from __future__ import annotations

import subprocess
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from document_text import cut


class CutTest(unittest.TestCase):
    def test_the_way_the_pages_come_out_by_is_taken_and_none_that_loses_one(self) -> None:
        same = unittest.mock.Mock()
        with (
            tempfile.TemporaryDirectory() as folder,
            unittest.mock.patch.object(cut, "cut", lambda _pdf, pages, to, *way, **_: to.write_text(f"{pages}{way}")),
            unittest.mock.patch.object(cut, "come_out", same),
        ):
            same.side_effect = [[], [1]]
            outlined = cut.cut_out(Path("x"), [1], Path(folder))
            self.assertEqual((Path(folder) / f"{outlined}.pdf").read_text(), "[1]('-dNoOutputFonts',)")
            same.side_effect = [[], []]
            self.assertIsNone(cut.cut_out(Path("x"), [1], Path(folder)))
            self.assertEqual(len(list(Path(folder).iterdir())), 1)
            # The pages that come out, where some are enough.
            same.side_effect = [[1], [1, 3], [1, 3]]
            some = cut.cut_out(Path("x"), [1, 2, 3], Path(folder), some=True)
            self.assertEqual((Path(folder) / f"{some}.pdf").read_text(), "[1, 3]()")
            same.side_effect = [[], []]
            self.assertIsNone(cut.cut_out(Path("x"), [1, 2], Path(folder), some=True))

    def test_the_pictures_of_a_page_are_drawn_coarsely_where_asked(self) -> None:
        with unittest.mock.patch.object(cut.subprocess, "run") as run:
            cut.cut(Path("x"), [2, 5, 9], Path("to"), coarse={5, 7})
            told = run.call_args.args[0]
            self.assertIn("/is_coarse <<1 true>> 3 -1 roll known def", told[told.index("-c") + 1])
            self.assertEqual(told[-2:], ["-f", "x"])
            # A file without one is cut as it always was, to the same bytes.
            cut.cut(Path("x"), [2, 9], Path("to"), coarse={5})
            self.assertNotIn("-c", run.call_args.args[0])

    def test_a_picture_left_fine_is_seen(self) -> None:
        def drawn(*pictures: tuple[tuple[int, int, int, int], tuple[int, int]]) -> list[unittest.mock.Mock]:
            return [unittest.mock.Mock(**{"get_bounds.return_value": at, "get_px_size.return_value": size}) for at, size in pictures]

        self.assertTrue(cut.is_coarse(drawn()))
        self.assertTrue(cut.is_coarse(drawn(((0, 0, 248, 331), (331, 248)))))
        self.assertFalse(cut.is_coarse(drawn(((0, 0, 248, 331), (248, 331)), ((0, 0, 248, 331), (1200, 1600)))))

    def test_a_crash_on_one_file_is_that_files_and_a_refusal_is_told(self) -> None:
        for code, told in ((-11, None), (1, subprocess.CalledProcessError)):
            crash = unittest.mock.Mock(side_effect=subprocess.CalledProcessError(code, "gs"))
            with tempfile.TemporaryDirectory() as folder, unittest.mock.patch.object(cut, "cut", crash):
                if told:
                    self.assertRaises(told, cut.cut_out, Path("x"), [1], Path(folder))
                else:
                    self.assertIsNone(cut.cut_out(Path("x"), [1], Path(folder)))
                    self.assertEqual(crash.call_count, len(cut.WAYS))


if __name__ == "__main__":
    unittest.main()
