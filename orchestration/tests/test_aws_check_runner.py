"""The production checks' runner beside its layer: its budget, and that no other stack makes one (contract ci.check.runner).
What it is and who may touch it is the fixed layer's own test's (infra/aws-ci-root/tests)."""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

from aws_stack import body, statements

PLATFORM = Path(__file__).resolve().parents[2]
ROOT_STACK = PLATFORM / "infra" / "aws-ci-root"
BASE = PLATFORM / "infra" / "aws-base"
CI_STACK = PLATFORM / "infra" / "aws-ci"
CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
RUNNER = CONTRACT["ci"]["check"]["runner"]


class TheRunner(unittest.TestCase):
    def test_its_budget_alarms_at_the_owners_ten_dollars_and_it_is_removable(self) -> None:
        budget = RUNNER["budget"]
        self.assertEqual((budget["limit_usd"], budget["service"]), ("10", "CodeBuild"))
        self.assertTrue(RUNNER["removable"])
        made = body("aws_budgets_budget.check_runner", BASE)
        self.assertEqual((made["name"], made["time_unit"], made["budget_type"]),
                         ("${local.contract.ci.check.runner.budget.name}", "MONTHLY", "COST"))
        self.assertEqual(made["cost_filter"], [{"name": "Service", "values": ["${local.contract.ci.check.runner.budget.service}"]}])
        self.assertEqual({n["type"] for n in budget["notifications"]}, {"ACTUAL", "FORECASTED"})
        # The apply role keeps it, by name, beside the account's.
        grant = statements("data.aws_iam_policy_document.apply_watch", CI_STACK)["ManageTheBudget"]
        self.assertIn("local.contract.ci.check.runner.budget.name", json.dumps(grant["resources"]))

    def test_what_a_check_runs_is_under_the_managed_names(self) -> None:
        # The only ones the apply role may make.
        check = CONTRACT["ci"]["check"]
        for name in (check["launcher"], check["task"]["role"], check["task"]["execution_role"]):
            self.assertTrue(any(name.startswith(f"{prefix}-") for prefix in CONTRACT["ci"]["managed_names"]), name)

    def test_no_stack_ci_applies_makes_a_codebuild_project_or_a_connection(self) -> None:
        for stack_dir in sorted((PLATFORM / "infra").glob("aws*")):
            if stack_dir == ROOT_STACK or not stack_dir.is_dir():
                continue
            text = "".join(path.read_text(encoding="utf-8") for path in stack_dir.glob("*.tf"))
            self.assertIsNone(re.search(r'resource "aws_(codebuild|codeconnections|codestarconnections)_', text), stack_dir.name)


if __name__ == "__main__":
    unittest.main()
