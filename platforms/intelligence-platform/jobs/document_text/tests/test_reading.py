"""A file is read once: what a rule asks again is what was kept. Every text is made up."""

from __future__ import annotations

import contextlib
import io
import json
import shutil
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from document_text import appraisal, area_run, cut, drawn, extract, model, paper_check, reading

OPINION = "감정평가액의 산출근거 및 결정 의견\n본건은 공장용지로 이용 중임."
PLAN = "지 적 도\n축척"
PHOTO = "사 진 용 지\n본건 전경"
LET = OPINION + "\n101호 홍길동 월세 500,000"
NAME = "홍길동"


class ReadingTest(unittest.TestCase):
    def setUp(self) -> None:
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.kept, self.cut = Path(folder.name) / "words", Path(folder.name) / "cut"
        self.cut.mkdir()
        self.texts = [OPINION, PLAN, PHOTO, LET]
        self.tools = {
            "fetch": mock.Mock(),
            "texts": mock.Mock(side_effect=lambda _: self.texts),
            "pictures": mock.Mock(return_value=0.0),
            "painted": mock.Mock(side_effect=lambda *_: (mock.Mock(), False)),
            "read": mock.Mock(return_value="2099\n"),
            "turned": mock.Mock(return_value=[("가상상사", 91.0), ("간", 20.5)]),
            "drawing": mock.Mock(return_value="301 302"),
            "people": mock.Mock(side_effect=lambda text: [(NAME, 0.99)] if NAME in text else []),
            "cut": mock.Mock(side_effect=self.cut_out),
        }
        for of, name, tool in (
            (paper_check, "download", "fetch"),
            (extract, "pdf_page_words", "texts"),
            (drawn, "picture_share", "pictures"),
            (drawn, "painted", "painted"),
            (drawn, "read_words", "read"),
            (drawn, "turned", "turned"),
            (drawn, "words_of_a_drawing", "drawing"),
            (model, "people", "people"),
            (cut, "cut_out", "cut"),
        ):
            self.patch(of, name, self.tools[tool])
        # A page is a file's: to draw one is to have fetched it.
        self.patch(reading.Reading, "_document", property(lambda of: of._pdf and [mock.Mock()] * len(self.texts)))

    def patch(self, of: object, name: str, to: object) -> None:
        patched = mock.patch.object(of, name, to)
        patched.start()
        self.addCleanup(patched.stop)

    def cut_out(self, _pdf: Path, pages: list[int], folder: Path, _some: bool, coarse: list[int]) -> str:
        name = f"{pages}{coarse}".replace(" ", "")
        (folder / f"{name}.pdf").write_text(name)
        return name

    def check(self) -> dict:
        for tool in self.tools.values():
            tool.reset_mock()
        return paper_check.check_file({"sha256": "a", "media_format": "pdf", "url": "u"}, self.cut, self.kept)

    def keep(self) -> None:
        """As the lane does between two runs."""
        shutil.copytree(self.kept / "new", self.kept / "known", dirs_exist_ok=True)
        for known in (self.kept / "known").iterdir():
            (known / "standing").write_text("\n".join(file.stem for file in self.cut.iterdir()), encoding="utf-8")
        shutil.rmtree(self.kept / "new")

    def used(self) -> set[str]:
        return {name for name, tool in self.tools.items() if tool.called}

    def test_the_same_answer_comes_of_what_was_kept_without_the_file(self) -> None:
        first = self.check()
        self.assertEqual((first["outcome"], first["shown_sha256"], self.used()), ("shown", "[1,2,3][]", set(self.tools)))
        self.keep()
        self.assertEqual((self.check(), self.used()), (first, set()))
        self.assertFalse((self.kept / "new").exists(), "nothing was read, so nothing is kept")

    def test_a_changed_rule_tells_of_what_was_kept_as_of_the_file_itself(self) -> None:
        self.check()
        self.keep()
        # Its photographs are of papers now: the pages are others, so they are cut out anew, and nothing is read.
        with mock.patch.object(appraisal, "WORDS_OF_A_PAPER", 1):
            told = self.check()
            self.assertEqual((told["shown_sha256"], self.used()), ("[1,2][]", {"fetch", "cut"}))
            shutil.rmtree(self.kept)
            self.assertEqual(self.check(), told)

    def test_a_question_no_one_asked_before_is_read_and_kept_beside_the_others(self) -> None:
        with mock.patch.object(appraisal, "WORDS_OF_A_PAPER", 1):
            self.check()
        self.assertEqual(self.tools["turned"].call_count, 1)
        self.keep()
        self.check()
        self.assertEqual((self.used(), self.tools["turned"].call_count), ({"fetch", "painted", "turned", "cut"}, 2))
        self.keep()
        self.assertEqual(len(list((self.kept / "known" / "a").glob("*.json"))), 2)
        self.check()
        self.assertEqual(self.used(), set())

    def test_pages_whose_file_is_not_where_it_was_are_cut_out_and_not_read_again(self) -> None:
        first = self.check()
        self.keep()
        (self.kept / "known" / "a" / "standing").write_text("another", encoding="utf-8")
        self.assertEqual((self.check(), self.used()), (first, {"fetch", "cut"}))

    def test_what_was_kept_of_no_other_file_or_tools_is_taken(self) -> None:
        # The lane keeps what each version of the tools read apart, and brings none of another's.
        first = self.check()
        shutil.rmtree(self.kept)
        self.assertEqual((self.check(), self.used()), (first, set(self.tools)))

    def test_what_was_read_before_a_file_failed_is_kept(self) -> None:
        self.tools["cut"].side_effect = ValueError
        self.assertEqual(self.check()["outcome"], "unread")
        self.keep()
        self.tools["cut"].side_effect = self.cut_out
        self.assertEqual((self.check()["outcome"], self.used()), ("shown", {"fetch", "cut"}))

    def test_nothing_that_was_read_is_in_what_is_said_of_it(self) -> None:
        said, name = io.StringIO(), f"{NAME} 990101-1234568"
        self.texts = [OPINION, name]
        lines = [self.check()]
        plan = {"official_complex_code": "999990", "name": "합성산업단지", "official_area_m2": 1000.0,
                "attachments": [{"sha256": "b", "media_format": "pdf", "notice_sequence": 1, "url": "u", "others": []}]}
        with contextlib.redirect_stdout(said), contextlib.redirect_stderr(said), mock.patch.object(area_run, "signal", mock.Mock(**{"alarm.return_value": 0})):
            for tool in ("texts", "pictures", "painted", "read", "people", "cut"):
                shutil.rmtree(self.kept, ignore_errors=True)
                with mock.patch.object(self.tools[tool], "side_effect", ValueError(name)):
                    lines.append(self.check())
                    lines.append(area_run.read_complex(plan, self.cut, self.kept))
        self.assertIn("unread", {line["outcome"] for line in lines})
        for part in name.split():
            self.assertNotIn(part, said.getvalue() + json.dumps(lines, ensure_ascii=False))

    def test_a_notices_tables_are_read_once_too(self) -> None:
        grid = [["구분", "면적"], ["합계", "1,000"], ["산업시설용지", "600"], ["공공시설용지", "400"]]
        self.texts = ["토지이용계획\n합계 1,000 산업시설용지 600 공공시설용지 400\n" + "고시 제2099-99호 2099. 9. 9. " * 4]
        page = mock.Mock(objects={}, rects=[], curves=[], **{"extract_text.return_value": self.texts[0]})
        self.patch(reading.Reading, "_plumbed", property(lambda of: of._pdf and mock.Mock(pages=[page])))
        tables = mock.Mock(return_value=[[(grid, ["토지이용계획"])]] * 3)
        self.patch(reading, "ruled_tables", tables)
        self.patch(area_run, "download", self.tools["fetch"])
        self.patch(area_run, "signal", mock.Mock(**{"alarm.return_value": 0}))
        self.patch(extract, "draw_page", mock.Mock())
        self.patch(extract, "read_scan", mock.Mock(return_value=""))
        plan = {"official_complex_code": "999990", "name": "합성산업단지", "official_area_m2": 1000.0,
                "attachments": [{"sha256": "b", "media_format": "pdf", "notice_sequence": 1, "url": "u", "others": []}]}
        first = area_run.read_complex(plan, self.cut, self.kept)
        self.assertEqual((first["outcome"], first["excerpt"]["sha256"], tables.call_count), ("read", "[1][]", 1))
        self.keep()
        self.tools["fetch"].reset_mock()
        self.assertEqual(area_run.read_complex(plan, self.cut, self.kept), first)
        self.assertEqual((self.tools["fetch"].called, tables.call_count), (False, 1))

    def test_half_a_letter_is_kept_as_one_that_can_be_written(self) -> None:
        self.texts = [OPINION + "\ud800"]
        first = self.check()
        self.keep()
        self.assertEqual(self.check(), first)


if __name__ == "__main__":
    unittest.main()
