"""A grant of infra/aws-ci that the fixed layer (infra/aws-ci-root) refuses outright: two stacks, so no plan of either
shows it. What the layer decides, request by request, is its own test's (infra/aws-ci-root/tests/fixed_layer.tftest.hcl)."""

from __future__ import annotations

import fnmatch
import re
import unittest

from aws_stack import stack, statements
from test_aws_ci_identity import CI_STACK, ROOT_STACK, ci


def _matches(action: str, patterns: list[str]) -> bool:
    return any(fnmatch.fnmatchcase(action.lower(), pattern.lower()) for pattern in patterns)


def _actions(value: object) -> list[str]:
    """A statement's calls: a literal list, a local that is one, or the contract's sharing calls and a list."""
    if isinstance(value, list):
        return value
    named, joined = re.fullmatch(r"\$\{local\.([a-z_]+)\}", value), re.fullmatch(r"\$\{concat\(local\.ci\.sharing, \[(.*)\]\)\}", value, re.DOTALL)
    return stack(ROOT_STACK)["locals"][named.group(1)] if named else [*ci()["sharing"], *re.findall(r'"([^"]+)"', joined.group(1))]


def cancelled(grants: dict[str, dict], denies: dict[str, dict]) -> list[str]:
    """The granted actions a Deny refuses on every resource and with no condition: an explicit deny wins, so a grant
    of one never works."""
    whole = [action for deny in denies.values() if deny.get("effect") == "Deny" and deny.get("resources") == ["*"]
             and not deny.get("condition") and "actions" in deny for action in _actions(deny["actions"])]
    return [f"{sid}: {action}" for sid, grant in grants.items() if grant.get("effect", "Allow") == "Allow"
            for action in grant.get("actions", []) if _matches(action, whole)]


class TheGrantsUnderTheFixedLayer(unittest.TestCase):
    def test_no_ci_role_is_granted_a_call_the_fixed_layer_refuses_outright(self) -> None:
        # Such a grant plans green on every branch and fails first on main's apply: 2026-12-22, the edge role's
        # ssm:GetParametersByPath, under the guard every CI role carries.
        denies = {**statements("data.aws_iam_policy_document.ceiling", ROOT_STACK), **statements("data.aws_iam_policy_document.ai_node_guard", ROOT_STACK)}
        documents = stack(CI_STACK)["data"]["aws_iam_policy_document"]
        self.assertIn("cloudflare", documents)
        for name in documents:
            grants = statements(f"data.aws_iam_policy_document.{name}", CI_STACK)
            self.assertEqual(cancelled(grants, denies), [], name)
        self.assertEqual(cancelled({"Read": {"actions": ["ssm:GetParametersByPath", "ssm:GetParameter"]}}, denies),
                         ["Read: ssm:GetParametersByPath"])


if __name__ == "__main__":
    unittest.main()
