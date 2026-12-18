#!/usr/bin/env python3
"""scripts/ci/lint_changed.py: which files each tool reads, and the reviewdog lines it hands on."""
import unittest

import lint_changed as lint


class Selection(unittest.TestCase):
    def test_each_tool_reads_its_own_files(self):
        migration = "platforms/foundation-platform/migrations/20991231000000_x.sql"
        picked = lint.selected(["a.sh", "b.py", "c.md", migration, "products/gongzzang/migrations/20991231000000_y.sql",
                                "tools/semgrep/rules/fixture.sh"])
        self.assertEqual(picked, {"shellcheck": ["a.sh"], "ruff": ["b.py"], "squawk": [migration]})

    def test_squawk_holds_only_the_migrations_after_the_rule(self):
        migration = "platforms/foundation-platform/migrations/{}_x.sql"
        self.assertFalse(lint.held_to_expand_contract(migration.format(lint.SQUAWK_AFTER)))
        self.assertTrue(lint.held_to_expand_contract(migration.format("20261119054702")))
        self.assertFalse(lint.held_to_expand_contract("products/gongzzang/migrations/20991231000000_x.sql"))


class Diagnostics(unittest.TestCase):
    def test_a_finding_is_one_rdjsonl_error_at_its_line(self):
        self.assertEqual(lint.diagnostic("shellcheck", "a.sh", 3, 7, "SC2312", "masked"), {
            "message": "masked", "location": {"path": "a.sh", "range": {"start": {"line": 3, "column": 7}}},
            "severity": "ERROR", "source": {"name": "shellcheck"}, "code": {"value": "SC2312"}})


if __name__ == "__main__":
    unittest.main()
