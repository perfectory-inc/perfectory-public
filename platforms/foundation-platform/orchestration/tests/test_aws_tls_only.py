"""No bucket of the platform is left without the policy that refuses a request without TLS. What those policies say is the
fixed layer's own test's (infra/aws-ci-root/tests, tls-only.tf); the state bucket's is infra/aws-base's.
And one that keeps old versions says for how long."""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

import aws_stack
from aws_stack import BASE, STACK, body, contract, statements

ROOT_STACK = Path(STACK).parent / "aws-ci-root"
LEDGER = json.loads((Path(STACK).parents[1] / "config" / "privacy-retention.contract.json").read_text(encoding="utf-8"))["ledger"]
# The buckets whose own policy says it.
OWN_POLICY = {contract()["state"]["bucket"], contract()["trail"]["bucket"], contract()["member_api"]["contact_keys"]["bucket"],
              contract()["gongzzang_app"]["kept_static"]["bucket"], contract()["says"]["bucket"]}


def value(expression: str, directory: Path):
    """The contract value `local.x.y.z` names, through the locals that name another (`local.inquiry.bucket`)."""
    _, name, *keys = expression.removeprefix("${").removesuffix("}").split(".")
    if name == "contract":
        node = contract()
    else:
        held = aws_stack.stack(directory)["locals"][name]
        node = aws_stack.of_a_contract(held, directory) or value(held, directory)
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

    def test_a_bucket_that_keeps_old_versions_ends_them(self) -> None:
        # Without a deadline a deleted file stays, unseen and paid for.
        versioned = {(name, directory) for directory in (BASE, STACK, ROOT_STACK)
                     for name in aws_stack.stack(directory)["resource"].get("aws_s3_bucket_versioning", {})}
        self.assertTrue(versioned)
        for name, directory in versioned:
            bucket = value(body(f"aws_s3_bucket.{name}", directory)["bucket"], directory)
            if LEDGER["days"] is None and bucket == value(f"local.contract.{LEDGER['bucket_from']}", directory):
                continue  # Kept for good: test_privacy_retention refuses it any rule.
            with self.subTest(bucket=name):
                rules = aws_stack.stack(directory)["resource"]["aws_s3_bucket_lifecycle_configuration"][name]["rule"]
                whole = [rule for rule in rules if rule["status"] == "Enabled" and rule["filter"] == [{}]]
                self.assertTrue(any("noncurrent_version_expiration" in rule for rule in whole))
                self.assertTrue(any("abort_incomplete_multipart_upload" in rule for rule in whole))
                # The states' few keys are written again and again, so a delete's mark is soon an old version itself.
                # The photo copy's rule is a person's to change (infra/aws-ci-root keep.tf): a deploy that did was refused.
                self.assertTrue(name in ("state", "customer_photos") or any("expiration" in rule for rule in whole))


if __name__ == "__main__":
    unittest.main()
