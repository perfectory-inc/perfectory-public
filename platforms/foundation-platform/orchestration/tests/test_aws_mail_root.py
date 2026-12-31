"""The SES SMTP user's key and the stack that keeps it (contract identity.smtp, W130c).

SES's SMTP interface takes an IAM user's key, which only an SSO apply may make (the ceiling refuses users and keys to
every CI role). Its secret and SMTP password are in the state of infra/aws-mail-root, which every CI role could read
from the state bucket, so that state is encrypted with a key only the account's people may use (infra/aws-ci-root mail-state.tf).
What the stack asks AWS for (who may send and as whom, who reads the password) is its own test's: infra/aws-mail-root/tests;
who uses that key and that no CI role writes that state is the fixed layer's: infra/aws-ci-root/tests.
"""

from __future__ import annotations

import unittest

import aws_stack
from test_aws_ci_identity import PLATFORM, contract


class TheMailStack(unittest.TestCase):
    def test_the_smtp_user_s_key_lives_in_a_state_only_people_decrypt(self) -> None:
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
        version = made["resource"]["aws_secretsmanager_secret_version"]["smtp"]
        self.assertIn("ses_smtp_password_v4", version["secret_string_wo"])


if __name__ == "__main__":
    unittest.main()
