"""The audit chain's move to AWS (W130 P3 with W136, root ADR-0584; config/ledger-dumps.contract.json `audit-ledger`): the
host dumps the chain once in the window, the AWS one-off restores it into an empty chain with the tables' own triggers
off, compares the counts and the events' hash, and closes the host's epoch (audit.record_move). Dark until the window
pins an export."""

import hashlib
import io
import json
import pathlib
import re
import sys
import tempfile
import unittest

from aws_stack import body, references, statements

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster" / "aws"))
import collect_lane  # noqa: E402
import ledger_dump  # noqa: E402

RESTORE_SQL = PLATFORM / "infra" / "aws" / "audit-ledger-restore.sql"
MIGRATIONS = PLATFORM / "migrations"
LEDGER = ledger_dump.ledgers()["audit-ledger"]
NAME = "2026-12-10-audit-ledger"
DUMP = b"PGDMP\x01\x0e"
COUNTS = {"event": 9, "digest": 3, "digest_witness": 3, "import_cursor": 4}
FACTS = {"event_rows_sha256": "ab" * 32}


class Store:
    def __init__(self, objects):
        self.objects = objects

    def get_object(self, Bucket, Key):  # noqa: N803
        return {"Body": io.BytesIO(self.objects[Key])}


class Vendor:
    def invoke(self, FunctionName, InvocationType, Payload):  # noqa: N803
        answer = {"bucket": "lakehouse", "account_id": "a", "reader": {"access_key_id": "rk", "secret_access_key": "rs",
                                                                         "session_token": "rt"}}
        return {"Payload": io.BytesIO(json.dumps(answer).encode())}


def export(counts=COUNTS, facts=FACTS):
    prefix = collect_lane.LEDGER_EXPORTS
    document = {"schema": "foundation-platform.ledger-dump-export.v1", "ledger": "audit-ledger",
                "counted": {"tables": counts, "facts": facts}}
    return {f"{prefix}{NAME}.counts.json": json.dumps(document).encode(), f"{prefix}{NAME}.dump": DUMP}


class TheContract(unittest.TestCase):
    def test_it_exports_in_its_window_and_leaves_the_seeded_sources(self):
        # W130c P3 (2026-12-11): the window is open, the host dumps the chain once.
        self.assertTrue(LEDGER["export"])
        self.assertTrue(LEDGER["export_reason"].strip())
        self.assertEqual(LEDGER["schema"], "audit")
        self.assertIn("source", LEDGER["left_behind"])
        self.assertNotIn("source", LEDGER["tables"])

    def test_its_tables_are_the_migrations_and_the_restore_s(self):
        created = set(re.findall(r"CREATE TABLE audit\.([a-z_]+)", "".join(
            path.read_text(encoding="utf-8") for path in MIGRATIONS.glob("*.sql"))))
        self.assertLessEqual(set(LEDGER["tables"]), created)
        sql = RESTORE_SQL.read_text(encoding="utf-8")
        restore = tuple(re.findall(r"'([a-z_]+)'", re.search(r"ARRAY\[([^\]]*)\]", sql).group(1)))
        self.assertEqual(restore, tuple(LEDGER["tables"]))
        self.assertEqual(tuple(re.findall(r"NOT EXISTS \(SELECT 1 FROM audit\.([a-z_]+)\)", sql)), tuple(LEDGER["tables"]))
        for table in LEDGER["tables"]:
            self.assertIn(f"ALTER TABLE audit.{table} DISABLE TRIGGER USER;", sql)
            self.assertIn(f"ALTER TABLE audit.{table} ENABLE TRIGGER USER;", sql)


class TheFetch(unittest.TestCase):
    def fetch(self, objects):
        with tempfile.TemporaryDirectory() as into:
            counts = ledger_dump.fetch("audit-ledger", NAME, hashlib.sha256(DUMP).hexdigest(), into, Vendor(), "run-1",
                                       store_factory=lambda credentials: Store(objects))
            return counts, {path.name: path.read_bytes() for path in pathlib.Path(into).iterdir()}

    def test_the_export_lands_with_its_counts_and_facts(self):
        counts, files = self.fetch(export())
        self.assertEqual(counts, COUNTS)
        self.assertEqual(files["audit-ledger.dump"], DUMP)
        self.assertEqual(json.loads(files["facts.json"]), FACTS)

    def test_an_export_without_its_facts_or_with_the_sources_fails(self):
        for counts, facts in ((COUNTS, {}), ({**COUNTS, "source": 10}, FACTS)):
            with self.subTest(counts=counts, facts=facts), self.assertRaises(collect_lane.RunFailed):
                self.fetch(export(counts, facts))


class TheRestore(unittest.TestCase):
    def test_it_runs_only_once_the_window_pins_an_export(self):
        # The window (2026-12-11) pinned the host's export by its name and its dump's sha256; null leaves nothing to run.
        self.assertRegex(body("local.audit_ledger_export"), r"^\d{4}-\d{2}-\d{2}-audit-ledger$")
        self.assertRegex(body("local.audit_ledger_sha256"), r"^[0-9a-f]{64}$")
        run = body("terraform_data.audit_ledger")
        self.assertEqual(run["lifecycle"][0]["enabled"], "${local.audit_ledger_export != null && local.audit_ledger_sha256 != null}")
        self.assertEqual(run["triggers_replace"], {"export": "${local.audit_ledger_export}",
                                                   "sha256": "${local.audit_ledger_sha256}"})
        self.assertIn("${terraform_data.database_migrate}", run["depends_on"])

    def test_it_fetches_through_the_exports_reader_and_restores_as_the_migrator(self):
        self.assertEqual(body("aws_iam_role_policy.audit_ledger")["policy"],
                         "${data.aws_iam_policy_document.ledger_dump_fetch.json}")
        self.assertEqual(set(statements("data.aws_iam_policy_document.ledger_dump_fetch")), {"AskTheVendorForTheExports"})
        self.assertEqual(body("local.one_off_secrets")["audit_ledger"], ["${aws_secretsmanager_secret.foundation_migrator.arn}"])
        definitions = body("aws_ecs_task_definition.audit_ledger")["container_definitions"]
        self.assertIn('"orchestration/dagster/aws/ledger_dump.py", "fetch", "audit-ledger"', definitions)
        self.assertIn('{ name = "PGUSER", value = local.foundation.migrator_username }', definitions)
        self.assertIn('{ name = "PGPASSWORD", valueFrom = local.migrator_password }', definitions)
        self.assertIn('{ containerName = "fetch", condition = "SUCCESS" }', definitions)
        self.assertIn("--single-transaction --set ON_ERROR_STOP=1", definitions)
        self.assertIn("local.audit_ledger_export", references(body("aws_ecs_task_definition.audit_ledger")))

    def test_it_records_the_move_last_after_the_triggers_are_back_and_the_hash_matches(self):
        sql = RESTORE_SQL.read_text(encoding="utf-8")
        restored = sql.index("\\i /move/restore.sql")
        enabled = sql.index("ALTER TABLE audit.import_cursor ENABLE TRIGGER USER;")
        hashed = sql.index("audit.rows_sha256(ARRAY(SELECT e FROM audit.event e ORDER BY e.seq))")
        recorded = sql.index("SELECT audit.record_move(")
        self.assertLess(restored, enabled)
        self.assertLess(enabled, hashed)
        self.assertLess(hashed, recorded)
        self.assertLess(recorded, sql.index("\\else"))
        # The host computes the same hash the restore compares.
        self.assertIn("audit.rows_sha256(ARRAY(SELECT e FROM audit.event e ORDER BY e.seq))",
                      LEDGER["facts"]["event_rows_sha256"])


if __name__ == "__main__":
    unittest.main()
