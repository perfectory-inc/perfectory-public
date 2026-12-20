"""The members' data keys bucket's policy, the fixed layer's (infra/aws-ci-root member-keys-guard.tf): only the erasure run
deletes a key, and nobody deletes a key's version or the bucket."""

from __future__ import annotations

import unittest
from pathlib import Path

from aws_stack import body, statements

PLATFORM = Path(__file__).resolve().parents[2]
ROOT_STACK = PLATFORM / "infra" / "aws-ci-root"
STACK = PLATFORM / "infra" / "aws"


class TheGuard(unittest.TestCase):
    def test_the_one_exception_is_the_erasure_runs_role_as_the_platform_names_it(self) -> None:
        guard = statements("data.aws_iam_policy_document.member_keys_guard", ROOT_STACK)
        delete = guard["OnlyTheErasureRunDeletesAKey"]
        self.assertEqual((delete["effect"], delete["actions"]), ("Deny", ["s3:DeleteObject"]))
        [condition] = delete["condition"]
        self.assertEqual((condition["test"], condition["values"]), ("ArnNotEquals", ["${local.privacy_erase_role}"]))
        role = body("aws_iam_role.privacy_erase", STACK)
        # The platform's role is "${local.project}-${privacy.erase.role}" under the run role path; project is tags.project.
        self.assertEqual((role["name"], role["path"]),
                         ("${local.project}-${local.contract.privacy.erase.role}", "${local.contract.ecs.run_role_path}"))
        self.assertIn('project     = local.contract.tags.project', (STACK / "collect.tf").read_text(encoding="utf-8"))
        self.assertIn("role${local.contract.ecs.run_role_path}${local.contract.tags.project}-${local.contract.privacy.erase.role}",
                      (ROOT_STACK / "member-keys-guard.tf").read_text(encoding="utf-8"))
        versions = guard["NoKeyVersionOrTheBucketGoesByHand"]
        self.assertEqual((versions["effect"], "condition" in versions), ("Deny", False))
        self.assertEqual(sorted(versions["actions"]), ["s3:DeleteBucket", "s3:DeleteObjectVersion"])
        self.assertEqual(body("aws_s3_bucket_policy.member_keys_guard", ROOT_STACK)["bucket"],
                         "${local.contract.member_api.contact_keys.bucket}")

    def test_the_fixed_layers_main_check_can_read_the_guard_it_plans(self) -> None:
        # main's "needs no SSO apply" plan runs as the iam role; without this the bucket policy's refresh is a 403.
        read = statements("data.aws_iam_policy_document.iam", ROOT_STACK)["ReadTheMemberKeyBucketsGuard"]
        self.assertEqual((read["actions"], read["resources"]), (["s3:GetBucketPolicy"], ["${local.member_keys_bucket}"]))


if __name__ == "__main__":
    unittest.main()
