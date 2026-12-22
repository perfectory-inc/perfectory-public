"""A listing's reviewers, and the member API's office verifier, are roles of the platform project, by the same keys.

What failing this prevents: a contract naming a staff role the platform Zitadel does not define (or spells otherwise),
so no token ever carries it and every review or office placement is answered 403.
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
        self.assertLessEqual(
            set(contract["x-listing"]["probe_reviewers"]),
            {role["key"] for role in applications["roles"]} - reviewers,
        )
        member = json.loads(
            (PLATFORM / "config" / "member.contract.json").read_text(encoding="utf-8")
        )
        self.assertLessEqual(
            set(member["x-member"]["office_staff"]),
            {role["key"] for role in applications["roles"]},
        )


if __name__ == "__main__":
    unittest.main()
