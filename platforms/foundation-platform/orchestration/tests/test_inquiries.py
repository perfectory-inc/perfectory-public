"""Customers' mail (contract member_api.inquiry): SES writes it to a private bucket the member task alone reads and no one
deletes from by hand, and nothing receives until the address and its zone are there."""

from __future__ import annotations

import json
import unittest
from pathlib import Path

from aws_stack import body, statements

PLATFORM = Path(__file__).resolve().parents[2]
AWS = PLATFORM / "infra" / "aws"
EDGE = PLATFORM / "infra" / "identity-edge"


class CustomersMail(unittest.TestCase):
    def test_the_member_task_only_reads_and_only_ses_writes(self) -> None:
        read = statements("data.aws_iam_policy_document.member_api_inquiries", AWS)
        self.assertEqual({action for statement in read.values() for action in statement["actions"]}, {"s3:GetObject", "s3:ListBucket"})
        write = statements("data.aws_iam_policy_document.inquiry_receiver", AWS)
        self.assertEqual([statement["actions"] for statement in write.values()], [["s3:PutObject"]])
        [assume] = body("data.aws_iam_policy_document.inquiry_receiver_assume", AWS)["statement"]
        self.assertEqual(assume["principals"][0]["identifiers"], ["ses.amazonaws.com"])
        self.assertEqual({condition["variable"] for condition in assume["condition"]}, {"aws:SourceAccount", "aws:SourceArn"})
        naming = {path.name for path in AWS.glob("*.tf") if "aws_s3_bucket.inquiries" in path.read_text(encoding="utf-8")}
        self.assertEqual(naming, {"inquiries.tf", "member-api.tf"})
        self.assertTrue(all(body("aws_s3_bucket_public_access_block.inquiries", AWS)[key] is True
                            for key in ("block_public_acls", "block_public_policy", "ignore_public_acls", "restrict_public_buckets")))

    def test_nothing_receives_until_the_address_and_its_zone_are_there(self) -> None:
        for name in ("aws_iam_role.inquiry_receiver", "aws_ses_receipt_rule_set.inquiries", "aws_ses_active_receipt_rule_set.inquiries",
                     "aws_ses_receipt_rule.inquiries"):
            self.assertEqual(body(name, AWS)["count"], "${local.inquiry_receiving ? 1 : 0}", name)
        self.assertIs(body("aws_ses_receipt_rule.inquiries", AWS)["scan_enabled"], True)
        for name in ("aws_sesv2_email_identity.inquiries", "cloudflare_dns_record.inquiries_dkim", "cloudflare_dns_record.inquiries_mx"):
            self.assertIn('local.inquiry_zone != ""', body(name, EDGE)["count"], name)
        contract = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
        address = contract["member_api"]["inquiry"]["address"]
        self.assertEqual(address.count("@"), 1)
        # An address of a zone we do not hold would show people an inbox that receives nothing.
        self.assertIn(address.split("@")[1], contract["ci"]["cloudflare"]["zones"])

    def test_the_inquiry_domain_sends_no_mail(self) -> None:
        record = json.dumps(body("cloudflare_dns_record.inquiries_sends_no_mail", EDGE))
        for value in ('v=spf1 -all', 'v=DMARC1; p=reject', '_dmarc.'):
            self.assertIn(value, record)
        contract = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
        receiving = contract["member_api"]["inquiry"]["address"].split("@")[1]
        self.assertNotEqual(contract["identity"]["smtp"]["sender_address"].split("@")[1], receiving)


if __name__ == "__main__":
    unittest.main()
