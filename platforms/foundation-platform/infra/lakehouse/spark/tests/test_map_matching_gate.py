import sys
import unittest
from pathlib import Path


JOBS_DIR = Path(__file__).resolve().parents[1] / "jobs"
sys.path.insert(0, str(JOBS_DIR))

import map_matching_gate as gate  # noqa: E402

# Reserved 99999 range; sido 99 exists, 98 was abolished.
OFFICIAL = {
    "9999900000": ("합성시", gate.EXISTS),
    "9999910100": ("합성시 가구 갑동", gate.EXISTS),
    "9999910200": ("합성시 가구 을동", gate.EXISTS),
    "9999910121": ("합성시 가구 을동 일리", gate.EXISTS),
    "9999920100": ("합성시 나구 병동", "폐지"),
}


class AdminGateTest(unittest.TestCase):
    def test_a_clean_layer_passes(self):
        report = gate.check_admin_units([("a", "9999910100"), ("b", "9999910200")], OFFICIAL, {"a": "9999910100"})
        self.assertTrue(report.passed, report.as_dict())

    def test_each_defect_is_named(self):
        report = gate.check_admin_units(
            [("a", "9999910100"), ("a", "9999920100"), ("c", "9999910100")],
            OFFICIAL,
            {"a": "9999910100", "gone": "9999910200"},
        )
        found = set(report.as_dict()["violations"])
        self.assertEqual(
            found,
            {"code not existing in the official list", "id served twice", "code served twice", "id served before is gone"},
        )
        self.assertIn("gone(9999910200)", report.message())

    def test_a_sido_with_no_unit_refuses(self):
        official = dict(OFFICIAL, **{"9800000000": ("다른시", gate.EXISTS)})
        report = gate.check_admin_units([("a", "9999910100")], official)
        self.assertEqual(report.as_dict()["violations"]["existing sido with no unit"]["sample"], ["98"])


if __name__ == "__main__":
    unittest.main()
