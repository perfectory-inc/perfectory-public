"""The audit chain's AWS parts are made dark and hold only what root ADR-0642 gives them (infra/aws audit.tf, the
contract's audit block, .github/workflows/audit-events.yml).

What failing this prevents (root ADR-0001): a witness key any role of the account could sign with (a forged witness of
a rewritten chain), an import role that reads more of the audit bucket than GitHub's events, and a writer that writes
where the importer does not read. The assets themselves come with the code PR (root ADR-0642, Consequences).
"""

import fnmatch
import importlib.util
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

    def test_the_writer_is_its_own_role_and_only_adds_events(self):
        # Root ADR-0642's 2026-12-09 addendum: the GitHub events are written by perfectory-ci-audit, which only its own
        # environment on main assumes; create-only (If-None-Match), no delete, no lifecycle, no bucket setting.
        ci_stack = PLATFORM / "infra" / "aws-ci"
        writer = aws_stack.statements("data.aws_iam_policy_document.audit", ci_stack)
        self.assertEqual({sid: each["actions"] for sid, each in writer.items()},
                         {"ListTheGithubEvents": ["s3:ListBucket"], "AddTheGithubEvents": ["s3:PutObject"]})
        self.assertEqual(writer["AddTheGithubEvents"]["condition"],
                         [{"test": "Null", "variable": "s3:if-none-match", "values": ["false"]}])
        self.assertEqual(writer["AddTheGithubEvents"]["resources"],
                         ["${local.audit_bucket}/${local.contract.audit.github_prefix}*"])
        self.assertEqual(aws_stack.body("aws_iam_role_policy.audit", ci_stack)["role"], "${local.ci.audit.role}")
        role = aws_stack.body("aws_iam_role.audit", PLATFORM / "infra" / "aws-ci-root")
        self.assertEqual(role["assume_role_policy"],
                         "${data.aws_iam_policy_document.environment_trust[local.ci.audit.environment].json}")
        self.assertEqual(role["permissions_boundary"], "${aws_iam_policy.ceiling.arn}")
        self.assertNotEqual(CONTRACT["ci"]["audit"]["environment"], CONTRACT["ci"]["environment"])

    def test_the_audited_apply_role_writes_no_audit_input_and_cannot_take_the_writers_role(self):
        apply = aws_stack.statements("data.aws_iam_policy_document.apply_services", PLATFORM / "infra" / "aws-ci")
        objects = [sid for sid, statement in apply.items() if "${local.audit_bucket}/" in str(statement.get("resources"))]
        self.assertEqual(objects, [], "the apply role touches no object of the audit bucket")
        guards = aws_stack.statements("data.aws_iam_policy_document.apply_guards", PLATFORM / "infra" / "aws-ci")
        self.assertEqual(guards["NeverATrustOrAnAssume"]["effect"], "Deny")
        self.assertIn("sts:AssumeRoleWithWebIdentity", guards["NeverATrustOrAnAssume"]["actions"])

    def test_both_ci_roles_find_the_bucket_so_a_refresh_does_not_read_it_as_gone(self):
        # The provider finds a bucket by HeadBucket, which needs s3:ListBucket on it with no prefix; without it the
        # refresh read the bucket as gone and every apply after the first created it again (409, 2026-12-09).
        # Both roles read through AWS's ReadOnlyAccess (s3:List*), attached by the fixed layer, whose floor refuses no
        # bucket listing (root ADR-0627 덧붙임 2026-12-09: infra/aws-ci-root reads.tf).
        root = PLATFORM / "infra" / "aws-ci-root"
        self.assertEqual(aws_stack.body("local.read_roles", root),
                         {"plan": "${aws_iam_role.plan.name}", "apply": "${aws_iam_role.apply.name}"})
        read_only = CONTRACT["ci"]["read_only"]
        self.assertEqual(read_only["policy"], "arn:aws:iam::aws:policy/ReadOnlyAccess")
        floor = aws_stack.statements("data.aws_iam_policy_document.reads", root)
        # Its denies are the contract's three lists, whole.
        self.assertEqual([statement["actions"] for statement in floor.values() if statement.get("effect") == "Deny"],
                         ["${local.read_only.data_reads}", "${local.read_only.objects}", "${local.read_only.parameters}"])
        named = read_only["data_reads"] + read_only["objects"] + read_only["parameters"]
        self.assertFalse([action for action in named if fnmatch.fnmatchcase("s3:ListBucket", action)])

    def test_the_writer_writes_where_the_importer_reads(self):
        workflow = (ROOT / ".github" / "workflows" / "audit-events.yml").read_text(encoding="utf-8")
        self.assertIn('audit_github_events.py "${args[@]}"', workflow)
        # The role is named from the contract by scripts/ci/aws-role.py (SSOT item 8), the job reading its output.
        self.assertIn("run: python3 scripts/ci/aws-role.py audit", workflow)
        self.assertIn("role-to-assume: ${{ steps.aws.outputs.audit }}", workflow)
        spec = importlib.util.spec_from_file_location("aws_role", ROOT / "scripts" / "ci" / "aws-role.py")
        aws_role = importlib.util.module_from_spec(spec)
        spec.loader.exec_module(aws_role)
        named = dict(line.split("=", 1) for line in aws_role.outputs(CONTRACT, ["audit"]))
        self.assertTrue(named["audit"].endswith(f"role/perfectory-ci/{CONTRACT['ci']['audit']['role']}"), named)
        self.assertIn(f"environment: {CONTRACT['ci']['audit']['environment']}", workflow)
        self.assertNotIn("perfectory-ci-apply", workflow)
        self.assertEqual(AUDIT["github_prefix"], "github/")

    def test_the_assets_run_only_where_the_host_s_chain_writer_has_stopped(self):
        # One writer of the chain at a time (root ADR-0642): while the AWS assets are on, the host's audit_import and
        # audit_digest are off (W130's staff-plane window moved audit.* to RDS, W127 P3; the switch, W136 2026-12-11).
        host = json.loads((PLATFORM / "definitions" / "audit.definition.json").read_text(encoding="utf-8"))
        writing = {job["id"] for job in host["jobs"] if job.get("enabled", True)}
        if AUDIT["enabled"]:
            self.assertFalse(writing & {"audit_import", "audit_digest"}, "the host still writes the chain")


if __name__ == "__main__":
    unittest.main()
