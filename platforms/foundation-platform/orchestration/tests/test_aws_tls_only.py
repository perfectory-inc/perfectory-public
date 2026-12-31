"""Every bucket of the platform refuses a request without TLS (infra/aws-ci-root tls-only.tf), and one that keeps old
versions says for how long."""

from __future__ import annotations

import json
import re
import unittest
from pathlib import Path

import aws_stack
from aws_stack import BASE, STACK, body, contract, statements

ROOT_STACK = Path(STACK).parent / "aws-ci-root"
LEDGER = json.loads((Path(STACK).parents[1] / "config" / "privacy-retention.contract.json").read_text(encoding="utf-8"))["ledger"]
# The buckets whose own policy says it, and that policy's document.
OWN_POLICY = {
    contract()["state"]["bucket"]: ("data.aws_iam_policy_document.state", BASE),
    contract()["trail"]["bucket"]: ("data.aws_iam_policy_document.trail_bucket", ROOT_STACK),
    contract()["member_api"]["contact_keys"]["bucket"]: ("data.aws_iam_policy_document.member_keys_guard", ROOT_STACK),
    contract()["gongzzang_app"]["kept_static"]["bucket"]: ("data.aws_iam_policy_document.kept_static", ROOT_STACK),
}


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
        self.assertEqual(made, {value(name, ROOT_STACK) for name in listed} | set(OWN_POLICY))

    def test_each_policy_denies_every_call_without_tls(self) -> None:
        self.assertEqual(body("aws_s3_bucket_policy.tls_only", ROOT_STACK)["for_each"], "${local.tls_only_buckets}")
        for document, directory in [("data.aws_iam_policy_document.tls_only", ROOT_STACK), *OWN_POLICY.values()]:
            [statement] = [each for each in statements(document, directory).values()
                           if {"test": "Bool", "variable": "aws:SecureTransport", "values": ["false"]} in each.get("condition", [])]
            self.assertEqual((statement["effect"], statement["actions"], len(statement["resources"])), ("Deny", ["s3:*"], 2), document)
            self.assertEqual(statement["principals"], [{"type": "*", "identifiers": ["*"]}], document)

    def test_the_web_s_static_files_are_read_by_this_account_s_front_alone(self) -> None:
        policy = statements("data.aws_iam_policy_document.kept_static", ROOT_STACK)
        self.assertEqual(set(policy), {"TheFrontReadsTheFiles", "TlsOnly"})
        read = policy["TheFrontReadsTheFiles"]
        self.assertEqual((read["actions"], read["principals"]), (["s3:GetObject"], [{"type": "Service", "identifiers": ["cloudfront.amazonaws.com"]}]))
        self.assertEqual(read["condition"], [{"test": "ArnLike", "variable": "aws:SourceArn", "values": ["arn:aws:cloudfront::${local.account}:distribution/*"]}])
        block = body("aws_s3_bucket_public_access_block.kept_static", ROOT_STACK)
        self.assertEqual({value for key, value in block.items() if key != "bucket"}, {True})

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
                self.assertTrue(name == "state" or any("expiration" in rule for rule in whole))


if __name__ == "__main__":
    unittest.main()
