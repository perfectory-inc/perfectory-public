"""Every collected endpoint declares its provider's release cadence (root ADR-0443).

The cadence is the provider's word and its evidence (`release`, `basis_ko`): what a definition's expected outcome
(`changes_within_hours`, a Dagster FreshnessPolicy, root ADR-0480) is derived from and cites. Until 2026-12-18 the
catalog also held its own age and run bounds for foundation-api's /metrics; on AWS nothing read them, and the
definitions are the one place a source's freshness is declared (ADR-0443 addendum).
"""

import json
import pathlib
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
CATALOG = json.loads((PLATFORM / "docs/catalog/public-source-endpoint-catalog.v1.json").read_text(encoding="utf-8"))
FILE_DATA = json.loads((PLATFORM / "datasets/sources/data-go-kr-file-data/data-go-kr-file-data.contract.json").read_text(encoding="utf-8"))
RELEASES = {"continuous", "daily", "monthly", "bimonthly", "quarterly", "yearly", "irregular"}


def collected():
    return [e for e in CATALOG["endpoints"] if not e.get("collection_decision")]


class ExpectedCadenceTest(unittest.TestCase):
    def test_every_collected_endpoint_declares_a_cadence_and_no_other_does(self):
        self.assertIn("collected_endpoint_declares_expected_cadence", CATALOG["rules"])
        for endpoint in CATALOG["endpoints"]:
            with self.subTest(endpoint=endpoint["endpoint_slug"]):
                cadence = endpoint.get("expected_cadence")
                if endpoint.get("collection_decision"):
                    self.assertIsNone(cadence, "an endpoint that is not collected has no cadence to watch")
                    continue
                self.assertIsNotNone(cadence)
                self.assertEqual(set(cadence), {"release", "basis_ko"}, "freshness bounds live in the definitions")
                self.assertIn(cadence["release"], RELEASES)
                self.assertTrue(cadence["basis_ko"].strip(), "a cadence names the evidence it came from")

    def test_the_file_data_cadence_is_the_contracts_published_word(self):
        for endpoint in collected():
            if endpoint["group"] != "data_go_kr_file_data":
                continue
            with self.subTest(endpoint=endpoint["endpoint_slug"]):
                word = FILE_DATA["files"][endpoint["dataset_slug"]]["published"]
                self.assertEqual(endpoint["expected_cadence"]["release"], "irregular" if word == "irregularly" else word)


if __name__ == "__main__":
    unittest.main()
