"""The verdict on a paper, over texts made up for this: every number is synthetic."""

import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from document_text import paper_check

PDF = Path("paper.pdf")


def checked(texts, pages, part="part"):
    """`check` over a PDF of `texts`, whose `pages` may be shown and come out as `part`."""
    with (
        tempfile.TemporaryDirectory() as folder,
        mock.patch.object(paper_check, "pdf_page_words", return_value=list(texts)),
        mock.patch.object(paper_check, "shown_pages", return_value=pages) as shown,
        mock.patch.object(paper_check, "tells_of_a_life", side_effect=lambda text, _is_told_everyone: "홍길동" in text),
        mock.patch.object(paper_check, "cut_out", return_value=part) as cut_out,
    ):
        (Path(folder) / "part.pdf").write_bytes(b"cut")
        line = paper_check.check(PDF, "pdf", Path(folder))
        if shown.called:
            assert shown.call_args.args == (PDF, list(texts))
        if cut_out.called:
            assert not any("홍길동" in texts[page - 1] for page in cut_out.call_args.args[1])
        return line


class PaperCheckTest(unittest.TestCase):
    def test_a_paper_is_shown_as_the_file_its_pages_that_may_be_are(self):
        page = "공매 공고 물건의 표시와 입찰 방법을 알립니다. 입찰은 전자입찰로 합니다."
        part = {"shown_sha256": "part", "shown_size_bytes": 3}
        self.assertEqual(checked([page, page], [1, 2]), {"outcome": "shown", "page_count": 2, "scan_count": 0, **part})
        self.assertEqual(checked([page, "", page], [1, 3]), {"outcome": "shown", "page_count": 3, "scan_count": 1, **part})
        self.assertEqual(checked(["", ""], []), {"outcome": "withheld", "page_count": 2, "scan_count": 2})
        # None of them comes out as it was.
        self.assertEqual(checked([page], [1], None)["outcome"], "withheld")

    def test_a_page_the_second_reader_finds_a_life_on_is_closed(self):
        page, named = "본건은 북측으로 도로에 접함.", "101호 홍길동 45.20 12,000,000"
        self.assertEqual(checked([page, named], [1, 2])["outcome"], "shown")
        self.assertEqual(checked([named], [1])["outcome"], "withheld")

    def test_what_cannot_be_read_is_not_shown(self):
        self.assertEqual(checked([], [])["outcome"], "unread")
        self.assertEqual(paper_check.check(Path("paper.tif"), "tif", Path())["outcome"], "unread")
        with mock.patch.object(paper_check, "download"), mock.patch.object(paper_check, "check", side_effect=ValueError("https://signed.example.test")):
            line = paper_check.check_file({"sha256": "a", "media_format": "pdf", "url": "https://signed.example.test"}, Path())
        self.assertEqual((line["outcome"], line["because"]), ("unread", "ValueError"))

    def test_a_picture_is_not_shown(self):
        self.assertEqual(paper_check.check(Path("paper.png"), "png", Path()), {"outcome": "withheld", "page_count": 1, "scan_count": 1})

    def test_a_file_that_did_not_come_is_unreachable(self):
        with mock.patch.object(paper_check, "download", side_effect=paper_check.Unreachable("HTTP 404")):
            line = paper_check.check_file({"sha256": "a", "media_format": "pdf", "url": "u"}, Path())
        self.assertEqual(line, {"sha256": "a", "media_format": "pdf", "outcome": "unreachable", "because": "HTTP 404"})

    def test_every_file_of_the_plan_gets_a_line(self):
        with tempfile.TemporaryDirectory() as folder:
            plan, out = Path(folder) / "plan.jsonl", Path(folder) / "out.jsonl"
            plan.write_text("".join(json.dumps({"sha256": name, "media_format": "tif", "url": "file:///nothing"}) + "\n" for name in "ab"), encoding="utf-8")
            self.assertEqual(paper_check.main(["--plan", str(plan), "--out", str(out), "--cut", folder, "--jobs", "2"]), 0)
            lines = [json.loads(line) for line in out.read_text(encoding="utf-8").splitlines()]
        self.assertEqual({line["sha256"] for line in lines}, {"a", "b"})
        self.assertEqual({line["outcome"] for line in lines}, {"unreachable"})


if __name__ == "__main__":
    unittest.main()
