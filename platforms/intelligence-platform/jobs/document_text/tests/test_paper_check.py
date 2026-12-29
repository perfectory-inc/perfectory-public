"""The verdict on a paper, over texts made up for this: every number is synthetic."""

import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from document_text import paper_check

PERSON = "공매 물건의 등기사항증명서에 적힌 소유자 홍길동 990101-*******"
PLAIN = "공매 공고 물건의 표시와 입찰 방법을 알립니다. 입찰은 전자입찰로 합니다."
PDF = Path("paper.pdf")


def checked(texts, known=None):
    """`check` over a PDF of `texts`, whose letters are all known on the pages `known`, or on every one of them."""
    pages = list(range(1, len(texts) + 1)) if known is None else known
    with (
        tempfile.TemporaryDirectory() as folder,
        mock.patch.object(paper_check, "pdf_page_words", return_value=list(texts)),
        mock.patch.object(paper_check, "shown_pages", return_value=pages) as shown,
        mock.patch.object(paper_check, "cut_out", side_effect=lambda _pdf, pages, folder, some: (folder / "part.pdf").write_bytes(bytes(pages)) and "part"),
    ):
        line = paper_check.check(PDF, "pdf", False, Path(folder))
        if shown.called:
            assert shown.call_args.args == (PDF, paper_check.named)
        return line


class PaperCheckTest(unittest.TestCase):
    def test_a_paper_whose_every_letter_is_known_and_names_no_one_is_shown_whole(self):
        self.assertEqual(checked([PLAIN, PLAIN]), {"outcome": "shown", "page_count": 2, "scan_count": 0})

    def test_a_page_that_cannot_be_answered_for_is_left_out(self):
        self.assertEqual(checked([PLAIN, "", PLAIN], [1, 3]), {"outcome": "shown", "page_count": 3, "scan_count": 1, "shown_sha256": "part", "shown_size_bytes": 2})
        self.assertEqual(checked(["", ""], []), {"outcome": "withheld", "page_count": 2, "scan_count": 2})

    def test_a_page_that_names_a_person_holds_the_paper_back(self):
        self.assertEqual(checked([PLAIN, "", PERSON], [1]), {"outcome": "withheld", "page_count": 3, "scan_count": 1})

    def test_a_persons_own_telephone_is_withheld_and_a_forms_blank_is_not(self):
        self.assertEqual(checked([PLAIN + " 관리소장 010-9999-9999"])["outcome"], "withheld")
        self.assertEqual(checked([PLAIN + " 임차인 연락처 010-0000-0000, 문의 02-999-9999"])["outcome"], "shown")

    def test_what_cannot_be_read_is_not_shown(self):
        self.assertEqual(checked([])["outcome"], "unread")
        self.assertEqual(paper_check.check(Path("paper.tif"), "tif", False, Path())["outcome"], "unread")
        with mock.patch.object(paper_check, "download"), mock.patch.object(paper_check, "check", side_effect=ValueError("https://signed.example.test")):
            line = paper_check.check_file({"sha256": "a", "media_format": "pdf", "appraisal": False, "url": "https://signed.example.test"}, Path())
        self.assertEqual((line["outcome"], line["because"]), ("unread", "ValueError"))

    def test_a_picture_is_not_shown(self):
        self.assertEqual(paper_check.check(Path("paper.png"), "png", False, Path()), {"outcome": "withheld", "page_count": 1, "scan_count": 1})

    def test_of_an_appraisal_the_pages_that_may_be_are_shown_as_a_file_of_their_own(self):
        table = "감 정 평 가 표\n소유자 또는 대상업체명"
        with tempfile.TemporaryDirectory() as folder:
            cut = Path(folder)
            (cut / "part.pdf").write_bytes(b"cut")
            plan = {"sha256": "whole", "media_format": "pdf", "url": "u"}
            for appraisal, texts, pages, part, outcome in (
                (True, [PLAIN], [1], "part", "shown"),
                # A sale that calls it something else.
                (False, [PLAIN, table], [1], "part", "shown"),
                (True, [PLAIN], [], "part", "withheld"),
                (True, [PLAIN], [1], None, "withheld"),
            ):
                with (
                    mock.patch.object(paper_check, "download"),
                    mock.patch.object(paper_check, "pdf_page_words", return_value=texts),
                    mock.patch.object(paper_check, "shown_pages", return_value=pages),
                    mock.patch.object(paper_check, "cut_out", return_value=part),
                ):
                    line = paper_check.check_file({**plan, "appraisal": appraisal}, cut)
                self.assertEqual(line["outcome"], outcome)
                named = (line.get("shown_sha256"), line.get("shown_size_bytes"))
                self.assertEqual(named, ("part", 3) if outcome == "shown" else (None, None))

    def test_a_paper_shown_whole_names_itself(self):
        with (
            mock.patch.object(paper_check, "download", side_effect=lambda _, to: to.write_bytes(b"whole")),
            mock.patch.object(paper_check, "pdf_page_words", return_value=[PLAIN]),
            mock.patch.object(paper_check, "shown_pages", return_value=[1]),
        ):
            line = paper_check.check_file({"sha256": "a", "media_format": "pdf", "appraisal": False, "url": "u"}, Path())
        self.assertEqual((line["outcome"], line["shown_sha256"], line["shown_size_bytes"]), ("shown", "a", 5))

    def test_a_file_that_did_not_come_is_unreachable(self):
        with mock.patch.object(paper_check, "download", side_effect=paper_check.Unreachable("HTTP 404")):
            line = paper_check.check_file({"sha256": "a", "media_format": "pdf", "appraisal": False, "url": "u"}, Path())
        self.assertEqual(line, {"sha256": "a", "media_format": "pdf", "outcome": "unreachable", "because": "HTTP 404"})

    def test_every_file_of_the_plan_gets_a_line(self):
        with tempfile.TemporaryDirectory() as folder:
            plan, out = Path(folder) / "plan.jsonl", Path(folder) / "out.jsonl"
            plan.write_text("".join(json.dumps({"sha256": name, "media_format": "tif", "appraisal": False, "url": "file:///nothing"}) + "\n" for name in "ab"), encoding="utf-8")
            self.assertEqual(paper_check.main(["--plan", str(plan), "--out", str(out), "--cut", folder, "--jobs", "2"]), 0)
            lines = [json.loads(line) for line in out.read_text(encoding="utf-8").splitlines()]
        self.assertEqual({line["sha256"] for line in lines}, {"a", "b"})
        self.assertEqual({line["outcome"] for line in lines}, {"unreachable"})


if __name__ == "__main__":
    unittest.main()
