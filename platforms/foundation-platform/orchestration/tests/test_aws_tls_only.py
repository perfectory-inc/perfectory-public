"""No bucket of the platform is left without the policy that refuses a request without TLS. What those policies say is the
fixed layer's own test's (infra/aws-ci-root/tests, tls-only.tf); the state bucket's is infra/aws-base's."""

from __future__ import annotations

import re
import unittest
from pathlib import Path

import aws_stack
from aws_stack import BASE, STACK, contract, statements

ROOT_STACK = Path(STACK).parent / "aws-ci-root"
# The buckets whose own policy says it.
OWN_POLICY = {contract()["state"]["bucket"], contract()["trail"]["bucket"], contract()["member_api"]["contact_keys"]["bucket"],
              contract()["gongzzang_app"]["kept_static"]["bucket"]}


def value(expression: str, directory: Path):
    """The contract value `local.x.y.z` names, through the locals that name another (`local.inquiry.bucket`)."""
    _, name, *keys = expression.removeprefix("${").removesuffix("}").split(".")
    node = contract() if name == "contract" else value(aws_stack.stack(directory)["locals"][name], directory)
    for key in keys:
        node = node[key]
    return node


class TlsOnly(unittest.TestCase):
    def test_no_bucket_is_left_out(self) -> None:
        made = {value(bucket["bucket"], directory) for directory in (BASE, STACK, ROOT_STACK)
                for bucket in aws_stack.stack(directory)["resource"].get("aws_s3_bucket", {}).values()}
        listed = re.findall(r"local\.[\w.]+", aws_stack.stack(ROOT_STACK)["locals"]["tls_only_buckets"])
        self.assertEqual(made, {value(name, ROOT_STACK) for name in listed} | OWN_POLICY)

    def test_the_state_bucket_denies_every_call_without_tls(self) -> None:
        [statement] = [each for each in statements("data.aws_iam_policy_document.state", BASE).values()
                       if {"test": "Bool", "variable": "aws:SecureTransport", "values": ["false"]} in each.get("condition", [])]
        self.assertEqual((statement["effect"], statement["actions"], len(statement["resources"])), ("Deny", ["s3:*"], 2))
        self.assertEqual(statement["principals"], [{"type": "*", "identifiers": ["*"]}])


if __name__ == "__main__":
    unittest.main()
