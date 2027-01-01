"""The numbers the contract's rule finds here are those the auction documents and a member's papers hide."""

from __future__ import annotations

import json
import unittest
from pathlib import Path

from document_text import personal

CASES = Path(__file__).resolve().parents[4] / "foundation-platform" / "config" / "personal-data-cases.json"


class PersonalTest(unittest.TestCase):
    def test_a_line_shows_what_it_shows_in_the_other_languages(self) -> None:
        for said, *shown in json.loads(CASES.read_text(encoding="utf-8"))["cases"]:
            letters = list(said)
            for _, at, piece in personal.found(said):
                for place, letter in enumerate(piece, at):
                    if letter in "0123456789":
                        letters[place] = "○"
            # What is found is told in the line's own letters: only what the others fold is written otherwise there.
            self.assertEqual(personal.folded("".join(letters)), (shown or [said])[0], said)


if __name__ == "__main__":
    unittest.main()
