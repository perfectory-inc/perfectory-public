"""Customers' mail (contract member_api.inquiry): no stack file but the receiver's and the member task's names its bucket,
and nothing receives until the address and its zone are there. What each may do there is infra/aws/tests'.
"""

from __future__ import annotations

import json
import unittest
from pathlib import Path

from aws_stack import body

PLATFORM = Path(__file__).resolve().parents[2]
AWS = PLATFORM / "infra" / "aws"
EDGE = PLATFORM / "infra" / "identity-edge"


class CustomersMail(unittest.TestCase):
    def test_only_the_member_task_and_the_receiver_name_the_bucket(self) -> None:
        # What each may do there is infra/aws/tests'.
        naming = {path.name for path in AWS.glob("*.tf") if "aws_s3_bucket.inquiries" in path.read_text(encoding="utf-8")}
        self.assertEqual(naming, {"inquiries.tf", "member-api.tf"})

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
