"""The audit chain's AWS parts are made dark and hold only what root ADR-0642 gives them (infra/aws audit.tf, the
contract's audit block, .github/workflows/audit-events.yml).

What failing this prevents (root ADR-0001): a witness key any role of the account could sign with (a forged witness of
a rewritten chain), an import role that reads more of the audit bucket than GitHub's events, and a writer that writes
where the importer does not read. The assets themselves come with the code PR (root ADR-0642, Consequences).
"""

import json
import pathlib
import sys
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
ROOT = PLATFORM.parents[1]
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import aws_stack  # noqa: E402

CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
AUDIT = CONTRACT["audit"]


class TheWitnessKeySignsForTheDigestOnly(unittest.TestCase):
    def test_the_key_is_an_asymmetric_signing_key_of_the_contracts_spec(self):
        key = aws_stack.body("aws_kms_key.audit_witness")
        self.assertEqual(key["key_usage"], "SIGN_VERIFY")
        self.assertEqual(key["customer_master_key_spec"], "${local.contract.audit.witness_key_spec}")
        self.assertEqual(AUDIT["witness_key_spec"], "ECC_NIST_P256")
        self.assertIs(key["enable_key_rotation"], False)  # KMS rotates symmetric encryption keys only
        self.assertTrue(AUDIT["witness_key_alias"].startswith("alias/perfectory-platform-"))

    def test_only_the_digest_role_signs_and_nothing_decrypts(self):
        policy = aws_stack.statements("data.aws_iam_policy_document.audit_witness_key")
        self.assertEqual(set(policy), {"TheAccountAdministersTheKey", "TheDigestSigns"})
        admin = policy["TheAccountAdministersTheKey"]["actions"]
        self.assertFalse([action for action in admin if action in {"kms:Sign", "kms:Decrypt", "kms:Encrypt"}
                          or action in {"kms:*", "kms:Sign*"}])
        signs = policy["TheDigestSigns"]
        self.assertEqual(signs["actions"], ["kms:DescribeKey", "kms:GetPublicKey", "kms:Sign"])
        [who] = signs["condition"]
        self.assertEqual(who["test"], "ArnEquals")
        self.assertEqual(who["values"], ["arn:aws:iam::${local.contract.account.id}:role${local.contract.ecs.run_role_path}"
                                         "${local.project}-${local.contract.audit.digest.role}"])
        role = aws_stack.statements("data.aws_iam_policy_document.audit_digest")
        self.assertEqual(role["SignWithTheWitnessKey"]["resources"], ["${aws_kms_key.audit_witness.arn}"])


class TheImportReadsOnlyGithubsEvents(unittest.TestCase):
    def test_its_role_reads_the_database_role_the_event_history_and_the_github_prefix(self):
        policy = aws_stack.statements("data.aws_iam_policy_document.audit_import")
        self.assertEqual({sid: each["actions"] for sid, each in policy.items()}, {
            "ReadTheDatabaseRole": ["secretsmanager:GetSecretValue"],
            "ReadTheEventHistory": ["cloudtrail:LookupEvents"],
            "ListTheGithubEvents": ["s3:ListBucket"],
            "ReadTheGithubEvents": ["s3:GetObject"],
        })
        self.assertEqual(policy["ReadTheGithubEvents"]["resources"],
                         ["${aws_s3_bucket.audit.arn}/${local.contract.audit.github_prefix}*"])

    def test_both_runs_read_the_audit_writers_secret_and_not_the_runtime_roles(self):
        # audit.append checks session_user; RDS's master cannot SET SESSION AUTHORIZATION (root ADR-0642 §4).
        for document in ("audit_import", "audit_digest"):
            policy = aws_stack.statements(f"data.aws_iam_policy_document.{document}")
            self.assertEqual(policy["ReadTheDatabaseRole"]["resources"],
                             ["${aws_secretsmanager_secret.foundation_audit_importer.arn}"], document)
        foundation = CONTRACT["database"]["foundation"]
        self.assertEqual(foundation["audit_importer_username"], "foundation_audit_importer")
        bootstrap = (PLATFORM / "infra" / "aws" / "foundation-bootstrap.sql").read_text(encoding="utf-8")
        self.assertIn("ALTER ROLE foundation_audit_importer WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE "
                      "PASSWORD :'audit_importer_password';", bootstrap)

    def test_the_apply_role_only_adds_events_and_never_rewrites_or_deletes_one(self):
        # The apply role writes the deploy events of its own runs: create-only (If-None-Match), no delete, no lifecycle.
        apply = aws_stack.statements("data.aws_iam_policy_document.apply_services", PLATFORM / "infra" / "aws-ci")
        write = apply["WriteTheAuditGithubEvents"]
        self.assertEqual(write["actions"], ["s3:PutObject"])
        self.assertEqual(write["condition"], [{"test": "Null", "variable": "s3:if-none-match", "values": ["false"]}])
        granted = [action for statement in apply.values() for action in statement.get("actions", [])
                   if "${local.audit_bucket}" in str(statement.get("resources"))]
        self.assertFalse([action for action in granted if action in {"s3:DeleteObject", "s3:DeleteObjectVersion",
                                                                     "s3:PutLifecycleConfiguration", "s3:PutBucketPolicy"}])

    def test_both_ci_roles_find_the_bucket_so_a_refresh_does_not_read_it_as_gone(self):
        # The provider finds a bucket by HeadBucket, which needs s3:ListBucket on it with no prefix; without it the
        # refresh read the bucket as gone and every apply after the first created it again (409, 2026-12-09).
        read = aws_stack.statements("data.aws_iam_policy_document.plan", PLATFORM / "infra" / "aws-ci")
        self.assertEqual(read["ReadTheStates"]["actions"], ["s3:ListBucket"])
        self.assertIn("${local.audit_bucket}", read["ReadTheStates"]["resources"])
        self.assertNotIn("condition", read["ReadTheStates"])
        roles = (PLATFORM / "infra" / "aws-ci" / "roles.tf").read_text(encoding="utf-8")
        for attachment in ("plan-read", "apply-read"):
            self.assertRegex(roles, attachment + r'\s*=\s*\{ role = local\.ci\.\w+\.role, policy = "read" \}')

    def test_the_writer_writes_where_the_importer_reads(self):
        workflow = (ROOT / ".github" / "workflows" / "audit-events.yml").read_text(encoding="utf-8")
        self.assertIn('audit_github_events.py "${args[@]}"', workflow)
        self.assertIn("role/perfectory-ci/perfectory-ci-apply", workflow)
        self.assertEqual(AUDIT["github_prefix"], "github/")

    def test_the_assets_stay_dark_until_the_audit_tables_are_on_rds(self):
        # W130's staff-plane window brings audit.* to RDS (W127 P3); the switch PR turns this on.
        self.assertIs(AUDIT["enabled"], False)


if __name__ == "__main__":
    unittest.main()
