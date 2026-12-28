"""The verdict on a paper, over texts made up for this: every number is synthetic."""

import json
import tempfile
import unittest
from pathlib import Path
from unittest import mock

from document_text import paper_check

PERSON = "공매 물건의 등기사항증명서에 적힌 소유자 홍길동 990101-*******"
PLAIN = "공매 공고 물건의 표시와 입찰 방법을 알립니다. 입찰은 전자입찰로 합니다."
REGISTER = "순위번호 등기목적 접수 등기원인 권리자 및 기타사항"
PDF = Path("paper.pdf")


def checked(texts, scans=None, appraisal=False):
    """`check` over a PDF of `texts`, whose pages Tesseract reads as `scans`, or as they are; the verdict and how many it read."""
    read = mock.Mock(side_effect=list(texts if scans is None else scans))
    with (
        mock.patch.object(paper_check, "pdf_page_words", return_value=list(texts)),
        mock.patch.object(paper_check, "drawn", side_effect=lambda _, pages, to: iter([to] * len(pages))),
        mock.patch.object(paper_check, "read_scan", read),
    ):
        return paper_check.check(PDF, "pdf", appraisal, Path()), read.call_count


class PaperCheckTest(unittest.TestCase):
    def test_a_paper_that_names_no_one_is_shown(self):
        self.assertEqual(checked([PLAIN, PLAIN]), ({"outcome": "shown", "page_count": 2, "scan_count": 0}, 2))
        self.assertEqual(checked([PLAIN, "- 2 -"], [PLAIN, PLAIN]), ({"outcome": "shown", "page_count": 2, "scan_count": 1}, 2))

    def test_a_page_that_names_a_person_ends_the_reading(self):
        self.assertEqual(checked([PLAIN, "", PERSON]), ({"outcome": "withheld", "page_count": 3, "scan_count": 1}, 0))
        self.assertEqual(checked(["", "", ""], [PLAIN, PERSON]), ({"outcome": "withheld", "page_count": 3, "scan_count": 3}, 2))
        # Drawn as lines, beside a text that does not say it.
        self.assertEqual(checked([PLAIN, PLAIN], [PLAIN, PLAIN + PERSON]), ({"outcome": "withheld", "page_count": 2, "scan_count": 0}, 2))

    def test_a_persons_own_telephone_is_withheld_and_a_forms_blank_is_not(self):
        self.assertEqual(checked([PLAIN + " 관리소장 010-9999-9999"])[0]["outcome"], "withheld")
        self.assertEqual(checked([PLAIN], [PLAIN + " HP. 010-9999-9999"])[0]["outcome"], "withheld")
        self.assertEqual(checked([PLAIN + " 임차인 연락처 010-0000-0000, 문의 02-999-9999"])[0]["outcome"], "shown")

    def test_a_register_that_tells_a_persons_home_is_withheld(self):
        self.assertEqual(checked([PLAIN + "\n권리자 및 기타사항\n채무자 김합성\n 경기도 합성시 합성동 99"])[0]["outcome"], "withheld")

    def test_a_scanned_register_is_withheld_though_its_numbers_are_misread(self):
        self.assertEqual(checked([""], [REGISTER])[0]["outcome"], "withheld")
        # A text page is read as it is written, so its words alone say nothing of a person.
        self.assertEqual(checked([PLAIN + REGISTER])[0]["outcome"], "shown")

    def test_what_cannot_be_read_is_not_shown(self):
        self.assertEqual(checked([])[0]["outcome"], "unread")
        self.assertEqual(paper_check.check(Path("paper.tif"), "tif", False, Path())["outcome"], "unread")
        with mock.patch.object(paper_check, "download"), mock.patch.object(paper_check, "check", side_effect=ValueError("https://signed.example.test")):
            line = paper_check.check_file({"sha256": "a", "media_format": "pdf", "appraisal": False, "url": "https://signed.example.test"}, Path())
        self.assertEqual((line["outcome"], line["because"]), ("unread", "ValueError"))

    def test_a_picture_is_read_as_a_scan(self):
        with mock.patch.object(paper_check, "read_scan", return_value=PERSON):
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
        self.assertEqual(paper_check.check(Path("paper.png"), "png", True, Path())["outcome"], "withheld")

    def test_a_paper_shown_whole_names_itself(self):
        with (
            mock.patch.object(paper_check, "download", side_effect=lambda _, to: to.write_bytes(b"whole")),
            mock.patch.object(paper_check, "pdf_page_words", return_value=[PLAIN]),
            mock.patch.object(paper_check, "drawn", return_value=iter([Path("page.pgm")])),
            mock.patch.object(paper_check, "read_scan", return_value=PLAIN),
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
