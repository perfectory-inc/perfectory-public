"""The SES SMTP user's key and the stack that keeps it (contract identity.smtp, W130c).

SES's SMTP interface takes an IAM user's key, which only an SSO apply may make (the ceiling refuses users and keys to
every CI role). Its secret and SMTP password are in the state of infra/aws-mail-root, which every CI role could read
from the state bucket, so that state is encrypted with a key no machine role may use (infra/aws-ci-root mail-state.tf).
"""

from __future__ import annotations

import fnmatch
import unittest

import aws_stack
from aws_stack import body
from test_aws_ci_identity import PLATFORM, ROOT_STACK, ceiling, ci, contract


class TheMailStack(unittest.TestCase):
    def test_the_smtp_user_sends_only_as_the_sender_and_its_key_lives_in_a_state_no_machine_role_decrypts(self) -> None:
        # W130c: SES's SMTP needs an IAM user's key, which only an SSO apply may make, and whose secret is in the
        # state: the mail stack's state is encrypted with a key no machine role may use (every CI role reads the
        # state bucket's objects).
        mail = PLATFORM / contract()["identity"]["smtp"]["dir"]
        made = aws_stack.stack(mail)
        self.assertEqual(set(made["resource"]["aws_iam_access_key"]), {"smtp"})
        main = (mail / "main.tf").read_text(encoding="utf-8")
        self.assertIn('key_provider "aws_kms" "mail"', main)
        self.assertIn("kms_key_id = local.contract.identity.smtp.state_key_alias", main)
        self.assertEqual(main.count("enforced = true"), 2)
        key = {each["sid"]: each for each in body("data.aws_iam_policy_document.mail_state_key", ROOT_STACK)["statement"]}
        # The account root keeps the key's administration (KMS's lockout prevention); no machine role uses it, and the
        # person applying (OrganizationAccountAccessRole, an SSO role) is no machine role.
        self.assertEqual(key["TheAccountsIamUsesTheKey"]["principals"], [{"type": "AWS", "identifiers": ["arn:aws:iam::${local.account}:root"]}])
        only = key["NoMachineRoleUsesTheKey"]
        self.assertEqual(only["effect"], "Deny")
        self.assertIn("kms:Decrypt", only["actions"])
        self.assertEqual(only["condition"], [{"test": "ArnLike", "variable": "aws:PrincipalArn", "values": "${local.machine_roles}"}])
        account = contract()["account"]["id"]
        machine = [f"arn:aws:iam::{account}:role{ci()['path']}*", f"arn:aws:iam::{account}:role{ci()['root']['path']}*",
                   *[f"arn:aws:iam::{account}:role/{name}{tail}" for name in ci()["managed_names"] for tail in ("-*", "/*")]]
        for person in (f"arn:aws:iam::{account}:role/OrganizationAccountAccessRole",
                       f"arn:aws:iam::{account}:role/aws-reserved/sso.amazonaws.com/ap-northeast-2/AWSReservedSSO_Admin_9999"):
            self.assertFalse(any(fnmatch.fnmatchcase(person, pattern) for pattern in machine), person)
        for role in (f"arn:aws:iam::{account}:role{ci()['path']}{ci()['cloudflare']['role']}", "arn:aws:iam::" + account + ":role/perfectory-platform-identity-config-execution"):
            self.assertTrue(any(fnmatch.fnmatchcase(role, pattern) for pattern in machine), role)
        # The ceiling refuses every CI role a write to the mail state.
        self.assertIn("${local.state_bucket}/${dirname(local.contract.identity.smtp.state_key)}/*", ceiling()["NeverTheRoot"]["resources"])
        policies = {name: block for name, block in made["data"]["aws_iam_policy_document"].items()}
        send = {each["sid"]: each for each in policies["smtp"]["statement"]}["SendAsTheSenderOnly"]
        self.assertEqual((send["actions"], send["resources"]), (["ses:SendRawEmail"], ["${local.smtp_identity}"]))
        self.assertEqual(send["condition"], [{"test": "StringEquals", "variable": "ses:FromAddress", "values": ["${local.smtp.sender_address}"]}])
        reads = {each["sid"]: each for each in policies["smtp_secret"]["statement"]}["OnlyTheIdentityConfigReads"]
        self.assertEqual((reads["effect"], reads["actions"]), ("Deny", ["secretsmanager:GetSecretValue"]))
        self.assertEqual(reads["condition"], [{"test": "ArnLike", "variable": "aws:PrincipalArn", "values": "${local.machine_roles}"},
                                              {"test": "ArnNotEquals", "variable": "aws:PrincipalArn", "values": ["${local.smtp_config_reader}"]}])
        version = made["resource"]["aws_secretsmanager_secret_version"]["smtp"]
        self.assertIn("ses_smtp_password_v4", version["secret_string_wo"])
        self.assertNotIn("secret_string", version)


if __name__ == "__main__":
    unittest.main()
