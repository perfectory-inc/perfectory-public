"""The erasure run's role as infra/aws makes it is the one the members' data keys bucket excepts, which the fixed layer names
without making it (infra/aws-ci-root member-keys-guard.tf, whose own test holds the policy)."""

from __future__ import annotations

import json
import unittest
from pathlib import Path

from aws_stack import body

PLATFORM = Path(__file__).resolve().parents[2]
STACK = PLATFORM / "infra" / "aws"


class TheGuard(unittest.TestCase):
    def test_the_one_exception_is_the_erasure_runs_role_as_the_platform_names_it(self) -> None:
        role = body("aws_iam_role.privacy_erase", STACK)
        # The platform's role is "${local.project}-${privacy.erase.role}" under the run role path; project is tags.project.
        self.assertEqual((role["name"], role["path"]),
                         ("${local.project}-${local.contract.privacy.erase.role}", "${local.contract.ecs.run_role_path}"))
        self.assertIn('project     = local.contract.tags.project', (STACK / "collect.tf").read_text(encoding="utf-8"))
        contract = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
        made = f"{contract['ecs']['run_role_path']}{contract['tags']['project']}-{contract['privacy']['erase']['role']}"
        excepted = (PLATFORM / "infra" / "aws-ci-root" / "tests" / "fixed_layer.tftest.hcl").read_text(encoding="utf-8")
        self.assertIn(f":role{made}\"", excepted)


if __name__ == "__main__":
    unittest.main()
