"""The run's order and its stop: newest notice first, and never the plan a newer notice replaced."""

from __future__ import annotations

import json
import tempfile
import unittest
import unittest.mock
from pathlib import Path

from document_text import area_run

TABLE = [["구분", "면적"], ["합계", "1,000"], ["산업시설용지", "600"], ["공공시설용지", "400"]]
MISPRINTED = [*TABLE[:3], ["공공시설용지", "40"]]
PART = [["구분", "면적"], ["합계", "400"], ["산업시설용지", "300"], ["공공시설용지", "100"]]
ENLARGED = [["구분", "기정", "변경"], ["합계", "1,000", "1,100"], ["산업시설용지", "600", "700"], ["공공시설용지", "400", "400"]]


class AreaRunTest(unittest.TestCase):
    def said(self, *grids, notices=(9, 8, 7, 6)) -> dict:
        """What a complex of 1,000 m2 becomes when its notices, newest first, hold these grids."""
        plan = {
            "official_complex_code": "999990",
            "official_area_m2": 1000.0,
            "attachments": [{"sha256": str(n), "media_format": "pdf", "notice_sequence": notices[n], "url": "x"} for n in range(len(grids))],
        }
        with tempfile.TemporaryDirectory() as folder:
            source = Path(folder) / "source"
            source.write_bytes(b"")
            pages = [([[(1, [grid] if grid else [])]], 1, 0) for grid in grids]
            with (
                unittest.mock.patch.object(area_run, "page_tables", side_effect=pages),
                unittest.mock.patch.object(area_run.urllib.request, "urlopen", side_effect=lambda *_, **__: source.open("rb")),
                unittest.mock.patch.object(area_run, "signal"),
            ):
                return json.loads(json.dumps(area_run.read_complex(plan)))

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

    def test_the_other_attachments_of_that_notice_are_still_read(self) -> None:
        self.assertEqual(self.said(MISPRINTED, TABLE, TABLE, notices=[9, 9, 8])["sha256"], "1")

    def test_a_notice_that_does_not_download_says_nothing_of_the_complex(self) -> None:
        plan = {"official_complex_code": "999990", "official_area_m2": 1.0,
                "attachments": [{"sha256": "a", "media_format": "pdf", "notice_sequence": 1, "url": "x"}]}
        with (
            unittest.mock.patch.object(area_run.urllib.request, "urlopen", side_effect=OSError("address")) as asked,
            unittest.mock.patch.object(area_run.time, "sleep"),
            unittest.mock.patch.object(area_run, "signal"),
        ):
            line = area_run.read_complex(plan)
        self.assertEqual((line["outcome"], asked.call_count), ("unreachable", 3))
        self.assertNotIn("address", json.dumps(line))


if __name__ == "__main__":
    unittest.main()
