"""The lineage steward tables are written in one place at a time (root ADR-0635; coordinator 2026-12-03).

The lineage stewardship run moves to AWS and its tables' rows go there once (the publisher's
steward_ledger_move.rs, inside the Bronze ledger's move). Dawneer stays on the host, where those tables are
read-only for foundation-api (infra/compose/stewardship-read-only-here.sql), so a claim, decision or approval
cannot be written where the run no longer reads it. The class this closes: one table written in two ledgers that
are not connected. These tests keep the three places that say which tables move in step, keep the read-only
grant on the host, and keep it off the AWS ledger, where foundation_api is the role the run and the import
write as.
"""

from __future__ import annotations

import pathlib
import re
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
READ_ONLY = PLATFORM / "infra/compose/stewardship-read-only-here.sql"
GRANTS = PLATFORM / "infra/compose/grant-foundation-runtime.sql"
COMPOSE = PLATFORM / "docker-compose.yml"
MOVE = PLATFORM / "services/foundation-outbox-publisher/src/steward_ledger_move.rs"
AWS = PLATFORM / "infra/aws"


def moved_tables():
    """The tables steward_ledger_move.rs TABLES exports and imports."""
    text = MOVE.read_text(encoding="utf-8")
    block = re.search(r"const TABLES: \[\(&str, &str\); \d+\] = \[(.*?)\];", text, re.S)
    assert block, "steward_ledger_move.rs declares no TABLES"
    return re.findall(r'\("(\w+)", "\w+"\)', block.group(1))


def stewardship_tables():
    """Every catalog table a migration names lineage_review_* or lineage_steward_*."""
    names = set()
    for migration in (PLATFORM / "migrations").glob("*.sql"):
        names.update(re.findall(r"CREATE TABLE catalog\.(lineage_(?:review|steward)_\w+)",
                                migration.read_text(encoding="utf-8")))
    return names


class StewardMoveTest(unittest.TestCase):
    def test_the_host_grant_takes_the_writes_of_exactly_the_tables_that_move(self):
        revoked = re.search(r"REVOKE INSERT, UPDATE, DELETE, TRUNCATE ON TABLE(.*?)FROM foundation_api;",
                            READ_ONLY.read_text(encoding="utf-8"), re.S)
        self.assertIsNotNone(revoked, "the read-only grant takes no write from foundation_api")
        named = re.findall(r"catalog\.(\w+)", revoked.group(1))
        self.assertEqual(sorted(named), sorted(moved_tables()))
        # A new steward table moves too, or a decision written on it stays behind on the host.
        self.assertEqual(set(moved_tables()), stewardship_tables())

    def test_the_host_runs_it_after_the_blanket_grant(self):
        compose = COMPOSE.read_text(encoding="utf-8")
        service = compose.split("  foundation-runtime-grants:\n", 1)[1].split("\n\n", 1)[0]
        self.assertIn("./infra/compose/stewardship-read-only-here.sql:/workspace/stewardship-read-only-here.sql:ro",
                      service)
        files = re.findall(r'"--file=/workspace/([\w.-]+)"', service)
        self.assertEqual(files, ["grant-foundation-runtime.sql", "stewardship-read-only-here.sql"])

    def test_the_aws_ledger_keeps_the_writes(self):
        for path in AWS.rglob("*"):
            if path.is_file() and path.suffix in {".tf", ".sh", ".sql", ".json"}:
                self.assertNotIn("stewardship-read-only-here", path.read_text(encoding="utf-8"), path)
        self.assertNotIn("lineage_", GRANTS.read_text(encoding="utf-8"),
                         "the shared grants file runs on the AWS ledger too; the host-only narrowing has its own file")


if __name__ == "__main__":
    unittest.main()
