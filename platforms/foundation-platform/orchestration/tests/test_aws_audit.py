"""The audit chain's writer writes where its importer reads, and the importer logs in as the chain's own writer. Who signs,
reads and writes is the stacks' own tests' (infra/aws-base/tests, infra/aws-ci/tests)."""

import importlib.util
import json
import pathlib
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
ROOT = PLATFORM.parents[1]

CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
AUDIT = CONTRACT["audit"]


class TheImportReadsWhatTheWriterWrote(unittest.TestCase):
    def test_the_importer_logs_in_as_the_chains_own_writer(self):
        # audit.append checks session_user; RDS's master cannot SET SESSION AUTHORIZATION.
        self.assertEqual(CONTRACT["database"]["foundation"]["audit_importer_username"], "foundation_audit_importer")
        bootstrap = (PLATFORM / "infra" / "aws-base" / "foundation-bootstrap.sql").read_text(encoding="utf-8")
        self.assertIn("ALTER ROLE foundation_audit_importer WITH LOGIN NOINHERIT NOCREATEDB NOCREATEROLE;\n"
                      "SELECT pg_temp.set_password('foundation_audit_importer', $1) \\bind :audit_importer_password \\g",
                      bootstrap)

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
