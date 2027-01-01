"""No other stack makes what the production checks' runner is (contract ci.check.runner). What it is and who may touch it
is the fixed layer's own test's (infra/aws-ci-root/tests), its budget infra/aws-base's."""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

PLATFORM = Path(__file__).resolve().parents[2]
ROOT_STACK = PLATFORM / "infra" / "aws-ci-root"
CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))


class TheRunner(unittest.TestCase):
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
