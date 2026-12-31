"""The run's order and its stop: newest notice first, and never the plan a newer notice replaced."""

from __future__ import annotations

import hashlib
import json
import tempfile
import unittest
import unittest.mock
import urllib.error
from email.message import Message
from pathlib import Path

from document_text import area_run, excerpt

TABLE = [["구분", "면적"], ["합계", "1,000"], ["산업시설용지", "600"], ["공공시설용지", "400"]]
MISPRINTED = [*TABLE[:3], ["공공시설용지", "40"]]
PART = [["구분", "면적"], ["합계", "400"], ["산업시설용지", "300"], ["공공시설용지", "100"]]
INDUSTRIES = "주요 유치업종\n전기장비 제조업(C28)"
ENLARGED = [["구분", "기정", "변경"], ["합계", "1,000", "1,100"], ["산업시설용지", "600", "700"], ["공공시설용지", "400", "400"]]


class AreaRunTest(unittest.TestCase):
    def said(self, *grids, notices=(9, 8, 7, 6), texts=(), zones=(), others=()) -> dict:
        """What a complex of 1,000 m2 becomes when its notices, newest first, hold these grids
        and these page texts (an error for one that cannot be read); `zones` are the grids of the pages that speak of
        the 관리기본계획, and `others` hold the newest one's file too."""
        plan = {
            "official_complex_code": "999990",
            "name": "합성산업단지",
            "official_area_m2": 1000.0,
            "attachments": [{"sha256": str(n), "media_format": "pdf", "notice_sequence": notices[n], "url": "x", "others": [] if n else [*others]} for n in range(len(grids))],
        }
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder) / "source"
            source.write_bytes(b"")
            left = {area_run.LAND_USE: list(grids), area_run.ZONES: [*zones, *[None] * (len(grids) - len(zones))]}
            opened: list[int] = []

            def pages(_pdf, _texts, rows=area_run.LAND_USE):
                if rows is area_run.LAND_USE:
                    opened.append(len(opened))
                grid = left[rows][opened[-1]]
                if isinstance(grid, Exception):
                    raise grid
                return [[(1, [grid] if grid else [])]]

            words = [*texts, *["고시문의 글자는 스무 자가 넘는다. 그림으로 된 쪽이 아니다."] * (len(grids) - len(texts))]
            with (
                unittest.mock.patch.object(area_run, "page_tables", pages),
                unittest.mock.patch.object(area_run, "pdf_page_texts", lambda _pdf, _only: [""]),
                unittest.mock.patch.object(area_run, "pdf_page_words", side_effect=[text if isinstance(text, Exception) else [text] for text in words]),
                unittest.mock.patch.object(area_run.urllib.request, "urlopen", side_effect=lambda *_, **__: source.open("rb")),
                unittest.mock.patch.object(area_run, "signal"),
                unittest.mock.patch.object(excerpt, "cut", lambda _pdf, pages, to, *way, **_: to.write_text(f"{pages}{way}")),
                unittest.mock.patch.object(excerpt, "come_out", lambda _pdf, pages, *_: pages),
                unittest.mock.patch.multiple(excerpt, drawn=lambda _pdf, pages, _to: iter(pages), read_scan=lambda _page: "", tells_of_a_life=lambda _text, _is_told_everyone: False),
            ):
                return json.loads(json.dumps(area_run.read_complex(plan, Path(folder))))

    def test_the_newest_proven_table_is_read_and_the_search_stops(self) -> None:
        line = self.said(None, PART, TABLE, TABLE)
        self.assertEqual((line["outcome"], line["sha256"], line["total_m2"]), ("read", "2", 1000.0))
        self.assertEqual([note["outcome"] for note in line["before"]], ["no_table", "other_area"])

    def test_a_newer_plan_that_cannot_be_read_ends_the_search(self) -> None:
        line = self.said(MISPRINTED, TABLE)
        self.assertEqual((line["outcome"], len(line["before"])), ("unread", 1))

    def test_a_newer_plan_of_another_area_ends_the_search_and_is_kept(self) -> None:
        line = self.said(ENLARGED, TABLE)
        self.assertEqual((line["outcome"], len(line["before"])), ("unread", 1))
        self.assertEqual((line["before"][0]["outcome"], line["before"][0]["total_m2"]), ("newer_plan_other_area", 1100.0))
        self.assertEqual(line["before"][0]["replaced_m2"], [1000.0])

    def test_a_table_nearer_another_complexs_area_is_not_its_newer_plan(self) -> None:
        neighbours = [["구분", "면적"], ["합계", "1,100"], ["산업시설용지", "700"], ["공공시설용지", "400"]]
        others = [{"name": "이웃산업단지", "official_area_m2": 1102.0, "kin": False}]
        line = self.said(neighbours, TABLE, others=others)
        self.assertEqual((line["outcome"], line["sha256"], line["newer_unread"]), ("read", "1", [{"notice_sequence": 9, "because": "other_area"}]))
        # Nearer its own than theirs, or said to replace its own area, it is its newer plan.
        for grid, area in ((neighbours, 1300.0), (ENLARGED, 1102.0)):
            line = self.said(grid, TABLE, others=[{**others[0], "official_area_m2": area}])
            self.assertEqual((line["outcome"], line["before"][0]["outcome"]), ("unread", "newer_plan_other_area"))

    def test_the_zones_are_a_table_of_their_own_beside_the_plan(self) -> None:
        zones = [["구분", "면적"], ["합계", "1,000"], ["산업시설구역", "700"], ["공공시설구역", "300"]]
        line = self.said(None, PART, zones=[None, zones])
        self.assertEqual((line["outcome"], line["zones"]["plan"], line["zones"]["sha256"]), ("unread", "management_plan", "1"))
        self.assertEqual([row["label"] for row in line["zones"]["rows"]], ["산업시설구역", "공공시설구역"])
        self.assertNotIn("outcome", line["zones"])
        line = self.said(None, TABLE, zones=[zones])
        self.assertEqual((line["plan"], line["sha256"]), ("land_use_plan", "1"))
        self.assertEqual((line["zones"]["sha256"], line["zones"]["notice_sequence"], line["zones"]["excerpt"]["first_page"]), ("0", 9, 1))
        line = self.said(None, MISPRINTED, zones=[zones])
        self.assertEqual((line["outcome"], line["zones"]["sha256"]), ("unread", "0"))
        self.assertNotIn("zones", self.said(TABLE, None, zones=[None, zones]))

    def test_a_table_of_the_management_plan_never_stands_for_the_land_use_plan(self) -> None:
        titled = "관리할 산업단지의 면적\n구분 면적\n합계 1,000\n산업시설용지 600"
        line = self.said(TABLE, TABLE, texts=[titled])
        self.assertEqual((line["sha256"], line["plan"]), ("1", "land_use_plan"))
        self.assertEqual((line["zones"]["sha256"], line["zones"]["plan"]), ("0", "management_plan"))

    def test_zones_a_newer_notice_changed_are_not_read(self) -> None:
        old = [["구분", "면적"], ["합계", "1,000"], ["산업시설구역", "700"], ["공공시설구역", "300"]]
        new = [["구분", "면적"], ["합계", "1,100"], ["산업시설구역", "800"], ["공공시설구역", "300"]]
        misprinted = [*old[:3], ["공공시설구역", "30"]]
        for newer in (new, misprinted):
            self.assertNotIn("zones", self.said(None, None, zones=[newer, old]))

    def test_a_table_is_of_the_plan_its_header_or_its_title_names(self) -> None:
        def plan(over: str, *title: str) -> str:
            line = self.said([["구분", over], *TABLE[1:]], texts=["\n".join([*title, f"구분 {over}", "합계 1,000", "산업시설용지 600"])])
            return line.get("zones", line)["plan"]

        self.assertEqual(plan("면적", "1. 토지이용계획", "2. 관리할 산업단지의 면적"), "management_plan")
        self.assertEqual(plan("면적", "용도별 구획면적", "토지이용계획(변경)"), "land_use_plan")
        self.assertEqual(plan("용도별 구역면적", "토지이용계획에 관한 결정조서"), "land_use_plan")
        self.assertEqual(plan("토지이용계획 면적", "별표 용도별 구역면적표"), "land_use_plan")

    def test_the_other_attachments_of_that_notice_are_still_read(self) -> None:
        self.assertEqual(self.said(MISPRINTED, TABLE, TABLE, notices=[9, 9, 8])["sha256"], "1")

    def test_the_industries_page_is_the_newest_documents_that_prints_them(self) -> None:
        old = "주요 유치업종\n가구 제조업(C32)"
        line = self.said(None, None, TABLE, TABLE, texts=["고시문의 글자는 스무 자가 넘는다. 그림이 아니다.", INDUSTRIES, old])
        self.assertEqual((line["outcome"], line["sha256"]), ("read", "2"))
        cut = {"sha256": hashlib.sha256(b"[1]()").hexdigest(), "first_page": 1, "last_page": 1}
        self.assertEqual(line["industry_page"], {"sha256": "1", "media_format": "pdf", "notice_sequence": 8, "excerpt": {**cut, "pages": [1]}})
        self.assertEqual(line["excerpt"], cut)

    def test_older_documents_are_opened_for_the_industries_and_change_nothing_said_of_the_area(self) -> None:
        old = "주요 유치업종\n가구 제조업(C32)"
        for grids, notices in (((TABLE, None), (9, 8, 7)), ((ENLARGED, None), (9, 8, 7)), ((None, TABLE), (9, 8, 7, 6))):
            with self.subTest(grids=grids):
                alone = self.said(*grids, notices=notices)
                self.assertIsNone(alone.pop("industry_page"))
                line = self.said(*grids, PART, TABLE, notices=(*notices[: len(grids)], 3, 2), texts=[*["고시문의 글자는 스무 자가 넘는다. 그림이 아니다."] * len(grids), INDUSTRIES, old])
                page = line.pop("industry_page")
                self.assertEqual((page["sha256"], page["notice_sequence"]), (str(len(grids)), 3))
                self.assertNotIn("newer_unread", page)
                self.assertEqual(line, alone)

    def test_a_word_of_the_industries_gives_way_to_an_older_list_and_is_told_beside_it(self) -> None:
        word = "용지별 허용용도\n※ 유치업종 : 가구 제조업, 나머지는 허용하지 않는다."
        line = self.said(None, None, texts=[word, INDUSTRIES])["industry_page"]
        self.assertEqual((line["notice_sequence"], line["newer_unread"]), (8, [{"notice_sequence": 9, "because": "unread"}]))
        alone = self.said(None, None, texts=[word, "고시문의 글자는 스무 자가 넘는다. 그림이 아니다."])["industry_page"]
        self.assertEqual((alone["notice_sequence"], alone["excerpt"]), (9, None))

    def test_a_list_not_known_to_be_the_complexs_own_is_named_without_a_page(self) -> None:
        others = [{"name": "견본산업단지", "official_area_m2": 2000.0, "kin": False}]
        alone = self.said(None, texts=[INDUSTRIES], others=others)["industry_page"]
        self.assertEqual((alone["notice_sequence"], alone["excerpt"]), (9, None))
        older = self.said(None, None, texts=[INDUSTRIES, INDUSTRIES], others=others)["industry_page"]
        self.assertEqual((older["notice_sequence"], older["newer_unread"]), (8, [{"notice_sequence": 9, "because": "unread"}]))

    def test_a_newer_notice_without_words_is_named_beside_the_industries(self) -> None:
        words = "고시문의 글자는 스무 자가 넘는다. 그림으로 된 쪽이 아니다."
        for lost in ("", area_run.TooSlow(), ValueError()):
            self.assertEqual(self.said(None, None, None, TABLE, texts=[words, lost, lost, INDUSTRIES])["industry_page"]["newer_unread"], [{"notice_sequence": n, "because": "unread"} for n in (7, 8)])
        # Letters that come out as others are no words, and words that speak of the industries on no page found are not silent.
        for said in ("\x04\x05\x06" * 40, "유치업종 코드를 새 분류로 변경하는 고시이다. 나머지는 그대로 둔다.", "입 주 업 종 현 황 은 아 래 와 같 다. 자세한 것은 군청에서 본다."):
            self.assertEqual(self.said(None, None, texts=[said, INDUSTRIES])["industry_page"]["newer_unread"], [{"notice_sequence": 9, "because": "unread"}])
        # Of the page's own notice, of an older one, and of one another file of which was read.
        self.assertNotIn("newer_unread", self.said(None, None, None, notices=(9, 8, 8), texts=[words, "", INDUSTRIES])["industry_page"])
        self.assertNotIn("newer_unread", self.said(None, None, texts=[INDUSTRIES, ""])["industry_page"])
        self.assertNotIn("newer_unread", self.said(None, None, None, notices=(9, 9, 8), texts=[words, "", INDUSTRIES])["industry_page"])

    def test_a_newer_notice_that_may_change_the_table_is_named_beside_it_and_why(self) -> None:
        words = "고시문의 글자는 스무 자가 넘는다. 그림으로 된 쪽이 아니다."
        for newer, text, because in ((None, "", "unread"), (PART, words, "other_area"), (None, words, None)):
            for table in (TABLE, ENLARGED):
                with self.subTest(because=because, table=table):
                    line = self.said(newer, table, notices=(9, 8), texts=[text, words])
                    self.assertEqual(line.get("newer_unread"), because and [{"notice_sequence": 9, "because": because}])
        # Of another file of the table's own notice, or of a complex without a table.
        self.assertNotIn("newer_unread", self.said(PART, TABLE, notices=(9, 9), texts=[words, words]))
        self.assertNotIn("newer_unread", self.said(None, PART, notices=(9, 8), texts=["", words]))

    def test_a_table_that_fails_leaves_the_industries_page(self) -> None:
        for lost in (ValueError(), area_run.TooSlow()):
            line = self.said(lost, texts=[INDUSTRIES])
            self.assertEqual((line["outcome"], line["industry_page"]["excerpt"]["pages"]), ("unread", [1]))

    def test_the_seconds_a_download_took_are_told_apart_and_stay_out_of_the_line(self) -> None:
        plan = {"official_complex_code": "999990", "official_area_m2": 1.0,
                "attachments": [{"sha256": "a", "media_format": "pdf", "notice_sequence": 1, "url": "x"}]}
        for _ in range(2):  # the second complex of a process counts its own
            clock = iter([0.0, 1.0, 8.0, 10.0])
            with (
                unittest.mock.patch.object(area_run, "download", side_effect=area_run.Unreachable("HTTP 404")),
                unittest.mock.patch.object(area_run.time, "monotonic", lambda clock=clock: next(clock)),
                unittest.mock.patch.object(area_run, "signal"),
            ):
                line, seconds = area_run.read_clocked(plan, Path())
            self.assertEqual(seconds, {"complex": 10.0, "download": 7.0})
            self.assertEqual(line["outcome"], "unreachable")
            self.assertNotIn("seconds", line)

    def unreachable(self, error: OSError) -> tuple[dict, int]:
        """The line of a complex whose notice's download ends with `error`, and how often it was asked."""
        plan = {"official_complex_code": "999990", "official_area_m2": 1.0,
                "attachments": [{"sha256": "a", "media_format": "pdf", "notice_sequence": 1, "url": "x"}]}
        with (
            unittest.mock.patch.object(area_run.urllib.request, "urlopen", side_effect=error) as asked,
            unittest.mock.patch.object(area_run.time, "sleep"),
            unittest.mock.patch.object(area_run, "signal"),
        ):
            line = area_run.read_complex(plan, Path())
        self.assertEqual(line["outcome"], "unreachable")
        self.assertNotIn("address", json.dumps(line))
        return line, asked.call_count

    def test_a_notice_that_does_not_download_says_why_and_nothing_of_the_complex(self) -> None:
        def status(code: int) -> urllib.error.HTTPError:
            return urllib.error.HTTPError("address", code, "address", Message(), None)

        for error, because, asked in (
            (OSError("address"), "OSError", 3),
            (urllib.error.URLError(TimeoutError("address")), "TimeoutError", 3),
            (status(503), "HTTP 503", 3),
            (status(429), "HTTP 429", 3),
            # A store that refuses the address, or holds no such file, answers the same again.
            (status(403), "HTTP 403", 1),
            (status(404), "HTTP 404", 1),
        ):
            with self.subTest(because=because):
                line, count = self.unreachable(error)
                self.assertEqual((line["because"], count), (because, asked))


if __name__ == "__main__":
    unittest.main()
