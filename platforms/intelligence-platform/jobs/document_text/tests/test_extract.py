"""A document's pages. The tools themselves run in the image; nothing here imports them."""

from __future__ import annotations

import tempfile
import unittest
from pathlib import Path
from unittest import mock

from document_text import extract as extract_module
from document_text.extract import pages_needing_ocr


class ExtractTest(unittest.TestCase):
    def test_thin_pages_are_the_ones_sent_to_ocr(self) -> None:
        self.assertEqual(pages_needing_ocr(["가" * 30, "  \n ", "나" * 5], 20), [2, 3])

    def test_each_conversion_keeps_its_files_to_itself(self) -> None:
        with tempfile.TemporaryDirectory() as folder, mock.patch.object(extract_module.subprocess, "run") as run:
            (Path(folder) / "x.pdf").touch()
            extract_module.convert_to_pdf(Path("x.hwp"), Path(folder), 1)
        own = run.call_args.kwargs["env"]
        self.assertTrue(Path(own["XDG_CACHE_HOME"]).is_relative_to(folder))
        self.assertIn("PATH", own)


if __name__ == "__main__":
    unittest.main()
