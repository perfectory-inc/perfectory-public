"""A listing's reviewers are roles of the platform project, by the same keys (root ADR-0658 §5, ADR-0664).

What failing this prevents (root ADR-0001): the listing contract naming a reviewer role the platform Zitadel does not
define (or spells otherwise), so no token ever carries it and nothing is ever published, with every review answered 403.
"""

import json
import pathlib
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]


class AListingsReviewersAreRolesOfThePlatformProject(unittest.TestCase):
    def test_every_reviewer_is_a_platform_project_role(self):
        contract = json.loads(
            (PLATFORM / "config" / "listing.contract.json").read_text(encoding="utf-8")
        )
        applications = json.loads(
            (
                PLATFORM.parent
                / "identity-platform"
                / "config"
                / "member-applications.v1.json"
            ).read_text(encoding="utf-8")
        )
        reviewers = set(contract["x-listing"]["reviewers"])
        self.assertTrue(reviewers)
        self.assertLessEqual(reviewers, {role["key"] for role in applications["roles"]})


if __name__ == "__main__":
    unittest.main()
