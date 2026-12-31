"""Every bucket of the platform refuses a request without TLS (infra/aws-ci-root tls-only.tf)."""

from __future__ import annotations

import re
import unittest
from pathlib import Path

import aws_stack
from aws_stack import BASE, STACK, body, contract, statements

ROOT_STACK = Path(STACK).parent / "aws-ci-root"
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

    def test_a_merged_change_never_takes_the_tables_away(self) -> None:
        ci, lanes = (statements(f"data.aws_iam_policy_document.{name}", ROOT_STACK) for name in ("keep", "keep_workloads"))
        guard = ci["TheTablesHomeStaysAsMade"]
        self.assertEqual((guard["effect"], guard["resources"], "condition" in guard), ("Deny", ["${local.keep_tables}*", "arn:aws:glue:${local.region}:${local.account}:database/*", "arn:aws:glue:${local.region}:${local.account}:table/*"], False))
        self.assertEqual(set(guard["actions"]), {"glue:*Delete*", "glue:Update*", "s3:Delete*", "s3:PutBucket*", "s3:PutLifecycleConfiguration"})
        # A lane deletes a file of its tables, and never the version that brings it back nor the database that names them all.
        kept = lanes["KeptVersionsStay"]
        self.assertIn("${local.keep_tables}*", kept["resources"])
        self.assertLessEqual({"glue:DeleteDatabase", "glue:UpdateDatabase", "s3:DeleteObjectVersion"}, set(kept["actions"]))
        self.assertIn("arn:aws:glue:${local.region}:${local.account}:database/*", kept["resources"])
        self.assertFalse({"glue:UpdateTable", "glue:DeleteTable"} & set(kept["actions"]))
        self.assertNotIn("s3:DeleteObject", kept["actions"])
        self.assertIn("glue:PutResourcePolicy", contract()["ci"]["sharing"])
        block = body("aws_s3_bucket_public_access_block.tables", ROOT_STACK)
        self.assertEqual({value for key, value in block.items() if key != "bucket"}, {True})


if __name__ == "__main__":
    unittest.main()
