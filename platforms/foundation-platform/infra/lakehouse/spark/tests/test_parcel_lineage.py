import sys
import unittest
from pathlib import Path


JOBS_DIR = Path(__file__).resolve().parents[1] / "jobs"
sys.path.insert(0, str(JOBS_DIR))

import parcel_lineage as pl  # noqa: E402


def pnu(dong, main, sub=0, mountain=False):
    return f"{dong}{'2' if mountain else '1'}{main:04d}{sub:04d}"


class EffectiveLinkTest(unittest.TestCase):
    def test_the_strongest_grade_wins_and_a_disagreeing_identity_claim_is_reported(self):
        a, b, n = pnu("9999910100", 1), pnu("9999910100", 2), pnu("9999920200", 803)
        links = [
            pl.Link(b, n, "jurisdiction_transfer", "evidence_strong", "area+category+ownership"),
            pl.Link(a, n, "jurisdiction_transfer", "code_derived", "building_register_key"),
        ]
        best, conflicts = pl.effective_links(links)
        self.assertEqual(best[n].predecessor_pnu, a)
        self.assertEqual(len(conflicts), 1)

    def test_a_merge_with_two_predecessors_is_not_a_conflict(self):
        a, b, n = pnu("9999910300", 1), pnu("9999910300", 2), pnu("9999910300", 3)
        links = [pl.Link(a, n, "merge", "official", "history_text"), pl.Link(b, n, "merge", "official", "history_text")]
        _, conflicts = pl.effective_links(links)
        self.assertEqual(conflicts, [])

    def test_polygon_only_evidence_does_not_exist_as_a_grade(self):
        self.assertNotIn("geometry", " ".join(pl.GRADES))
        self.assertEqual(pl.GRADES[-1], "pending")


class SharedShapeTest(unittest.TestCase):
    def test_a_pnu_is_nineteen_digits_and_its_lot_follows_the_legal_dong(self):
        self.assertTrue(pl.PNU_PATTERN.fullmatch(pnu("9999910300", 1)))
        self.assertIsNone(pl.PNU_PATTERN.fullmatch("99999103001 0010000"))
        self.assertEqual(pl.lot(pnu("9999910300", 12, 3)), "100120003")


if __name__ == "__main__":
    unittest.main()
