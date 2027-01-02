"""The verdict on a paper, over texts made up for this: every number is synthetic."""

import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from document_text import paper_check

WORDS = "공매 공고 물건의 표시와 입찰 방법을 알립니다. 입찰은 전자입찰로 하고 공매보증금은 입찰서를 내기 전에 정한 계좌로 냅니다. 합성주식회사 110111-1234569"
WHOLE = "소유자 합성인 990909-1999996"


def checked(texts, seen=(), pictured=(), media_format="pdf"):
    """`check` over a file whose pages hold `texts`, those drawn read as `seen` in turn."""
    with (
        mock.patch.object(paper_check, "pdf_page_words", return_value=list(texts)),
        mock.patch.object(paper_check, "pictured", return_value=list(pictured)),
        mock.patch.object(paper_check, "picture_drawn"),
        mock.patch.object(paper_check, "convert_to_pdf") as converted,
        mock.patch.object(paper_check, "drawn", side_effect=lambda pdf, pages, to: iter(pages)),
        mock.patch.object(paper_check, "read_scan", side_effect=list(seen)),
    ):
        line = paper_check.check(Path("paper"), media_format, Path("scratch"))
        assert converted.called == (media_format in ("hwp", "hwpx"))
        return line["outcome"], line["page_count"], line["scan_count"], line["unread_count"]


class PaperCheckTest(unittest.TestCase):
    def test_a_paper_is_withheld_only_for_a_resident_number_it_shows_whole(self):
        self.assertEqual(checked([WORDS, WORDS]), ("shown", 2, 0, 0))
        self.assertEqual(checked([WORDS, WORDS + WHOLE]), ("withheld", 2, 0, 0))
        # A masked number, a birth date, a telephone and a home stay as they were published.
        self.assertEqual(checked([WORDS + "합성인 990909-1******, 1999. 9. 9.생, 010-9999-9999, 합성시 합성로 99"]), ("shown", 1, 0, 0))

    def test_a_page_of_little_text_or_under_a_picture_is_read_as_it_is_drawn(self):
        self.assertEqual(checked(["", WORDS], ["합성"]), ("shown", 2, 1, 0))
        self.assertEqual(checked(["", WORDS], ["합성", WHOLE], [2]), ("withheld", 2, 2, 0))
        self.assertEqual(checked([WORDS], [WHOLE], [1], "hwp"), ("withheld", 1, 1, 0))
        self.assertEqual(checked([], [WHOLE], media_format="png"), ("withheld", 1, 1, 0))
        self.assertEqual(checked([], ["합성"], media_format="jpg"), ("shown", 1, 1, 0))
        # A company's number with one digit read wrong.
        self.assertEqual(checked([""], ["합성신탁주식회사 110111-1234568"]), ("shown", 1, 1, 0))

    def test_what_cannot_be_read_is_shown_and_counted(self):
        self.assertEqual(checked(["", ""], [TimeoutError(), "합성"]), ("shown", 2, 2, 1))
        self.assertEqual(checked(["", ""], [TimeoutError(), WHOLE]), ("withheld", 2, 2, 1))
        with mock.patch.object(paper_check, "download"), mock.patch.object(paper_check, "check", side_effect=ValueError("https://signed.example.test")):
            line = paper_check.check_file({"sha256": "a", "media_format": "pdf", "url": "https://signed.example.test"})
        self.assertEqual((line["outcome"], line["unread_count"], line["because"]), ("shown", 1, "ValueError"))

    def test_a_reader_without_its_programs_ends_the_run(self):
        with self.assertRaises(FileNotFoundError):
            checked([""], [FileNotFoundError("tesseract")])
        with mock.patch.object(paper_check, "download"), mock.patch.object(paper_check, "check", side_effect=FileNotFoundError("soffice")):
            self.assertRaises(FileNotFoundError, paper_check.check_file, {"sha256": "a", "media_format": "hwp", "url": "u"})

    def test_a_file_that_did_not_come_is_unreachable(self):
        with mock.patch.object(paper_check, "download", side_effect=paper_check.Unreachable("HTTP 404")):
            line = paper_check.check_file({"sha256": "a", "media_format": "pdf", "url": "u"})
        self.assertEqual(line, {"sha256": "a", "media_format": "pdf", "outcome": "unreachable", "because": "HTTP 404"})

    def test_every_file_of_the_plan_gets_a_line(self):
        with tempfile.TemporaryDirectory() as folder:
            plan, out = Path(folder) / "plan.jsonl", Path(folder) / "out.jsonl"
            plan.write_text("".join(json.dumps({"sha256": name, "media_format": "pdf", "url": "file:///nothing"}) + "\n" for name in "ab"), encoding="utf-8")
            self.assertEqual(paper_check.main(["--plan", str(plan), "--out", str(out), "--jobs", "2"]), 0)
            lines = [json.loads(line) for line in out.read_text(encoding="utf-8").splitlines()]
        self.assertEqual({line["sha256"] for line in lines}, {"a", "b"})
        self.assertEqual({line["outcome"] for line in lines}, {"unreachable"})


if __name__ == "__main__":
    unittest.main()
