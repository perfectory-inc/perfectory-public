"""The audit chain's AWS parts are made dark and hold only what they are given (infra/aws-base audit.tf, the
contract's audit block, .github/workflows/audit-events.yml).

What failing this prevents: a witness key any role of the account could sign with (a forged witness of
a rewritten chain), an import role that reads more of the audit bucket than GitHub's events, and a writer that writes
where the importer does not read. The assets themselves come with the code PR (Consequences).
"""

import fnmatch
import importlib.util
import json
import pathlib
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
ROOT = PLATFORM.parents[1]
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


class TheRecordsCopyIsAddedToAndNeverChanged(unittest.TestCase):
    def test_the_digest_adds_a_locked_object_once_and_reads_none(self):
        self.assertEqual(aws_stack.body("aws_s3_bucket_object_lock_configuration.audit")["object_lock_enabled"], "Enabled")
        self.assertGreaterEqual(AUDIT["copy"]["locked_days"], 3 * 365)
        place = "${aws_s3_bucket.audit.arn}/${local.contract.audit.copy.prefix}*"
        role = aws_stack.statements("data.aws_iam_policy_document.audit_digest")
        self.assertEqual({sid: each["actions"] for sid, each in role.items() if "aws_s3_bucket" in str(each["resources"])},
                         {"ListTheCopy": ["s3:ListBucketVersions"], "AddToTheCopy": ["s3:PutObject"],
                          "LockWhatItAdds": ["s3:PutObjectRetention"]})
        self.assertEqual(role["AddToTheCopy"]["condition"],
                         [{"test": "Null", "variable": "s3:if-none-match", "values": ["false"]}])
        self.assertEqual([role[sid]["resources"] for sid in ("AddToTheCopy", "LockWhatItAdds")], [[place], [place]])

    def test_the_migrate_step_reads_the_copy_where_the_digest_writes_it(self):
        role = aws_stack.statements("data.aws_iam_policy_document.database_migrate")
        self.assertEqual({sid: each["actions"] for sid, each in role.items()},
                         {"FindTheAuditCopy": ["s3:ListBucketVersions"], "ReadTheAuditCopy": ["s3:GetObject"]})
        self.assertEqual(role["ReadTheAuditCopy"]["resources"],
                         ["${aws_s3_bucket.audit.arn}/${local.contract.audit.copy.prefix}*"])
        self.assertEqual(aws_stack.body("local.audit_copy"),
                         "s3://${aws_s3_bucket.audit.id}/${local.contract.audit.copy.prefix}")
        task = aws_stack.body("aws_ecs_task_definition.database_migrate")
        self.assertEqual(task["task_role_arn"], "${aws_iam_role.database_migrate.arn}")
        self.assertIn("FOUNDATION_AUDIT_COPY", str(task["container_definitions"]))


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
        # audit.append checks session_user; RDS's master cannot SET SESSION AUTHORIZATION.
        for document in ("audit_import", "audit_digest"):
            policy = aws_stack.statements(f"data.aws_iam_policy_document.{document}")
            self.assertEqual(policy["ReadTheDatabaseRole"]["resources"],
                             ["${aws_secretsmanager_secret.foundation_audit_importer.arn}"], document)
        foundation = CONTRACT["database"]["foundation"]
        self.assertEqual(foundation["audit_importer_username"], "foundation_audit_importer")
        bootstrap = (PLATFORM / "infra" / "aws-base" / "foundation-bootstrap.sql").read_text(encoding="utf-8")
        self.assertIn("ALTER ROLE foundation_audit_importer WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;\n"
                      "SELECT pg_temp.set_password('foundation_audit_importer', $1) \\bind :audit_importer_password \\g",
                      bootstrap)

    def test_the_writer_is_its_own_role_and_only_adds_events(self):
        # The GitHub events are written by perfectory-ci-audit, which only its own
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
        # Every policy of the apply role (roles.tf ci_policies); the audit bucket itself is kept in serving's.
        policies = aws_stack.body("local.ci_policies", PLATFORM / "infra" / "aws-ci")
        apply = {}
        for policy in policies.values():
            name = policy["document"].removeprefix("${").removesuffix(".json}")
            apply.update(aws_stack.statements(name, PLATFORM / "infra" / "aws-ci"))
        self.assertIn("KeepTheAuditBucket", apply)
        objects = [sid for sid, statement in apply.items() if "${local.audit_bucket}/" in str(statement.get("resources"))]
        self.assertEqual(objects, [], "the apply role touches no object of the audit bucket")
        guards = aws_stack.statements("data.aws_iam_policy_document.apply_guards", PLATFORM / "infra" / "aws-ci")
        self.assertEqual(guards["NeverATrustOrAnAssume"]["effect"], "Deny")
        self.assertIn("sts:AssumeRoleWithWebIdentity", guards["NeverATrustOrAnAssume"]["actions"])

    def test_both_ci_roles_find_the_bucket_so_a_refresh_does_not_read_it_as_gone(self):
        # The provider finds a bucket by HeadBucket, which needs s3:ListBucket on it with no prefix; without it the
        # refresh read the bucket as gone and every apply after the first created it again (409, 2026-12-09).
        # Both roles read through AWS's ReadOnlyAccess (s3:List*), attached by the fixed layer, whose floor refuses no
        # bucket listing (infra/aws-ci-root reads.tf).
        root = PLATFORM / "infra" / "aws-ci-root"
        self.assertLessEqual({"plan": "${aws_iam_role.plan.name}", "apply": "${aws_iam_role.apply.name}", "iam": "${aws_iam_role.iam.name}"}.items(),
                             aws_stack.body("local.read_roles", root).items())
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


if __name__ == "__main__":
    unittest.main()
