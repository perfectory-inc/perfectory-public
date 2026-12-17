#!/usr/bin/env python3
"""verify_change.py finds the workspaces and the script tests a change reaches."""

import sys
import tempfile
import unittest
from unittest import mock
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import verify_change  # noqa: E402


class FromChangedPaths(unittest.TestCase):
    def setUp(self):
        self.root = Path(tempfile.mkdtemp())
        for path, text in {
            "area/Cargo.toml": "[workspace]\nmembers = ['crates/a']\n",
            "area/crates/a/Cargo.toml": "[package]\nname = 'a'\n",
            "area/crates/a/src/lib.rs": "",
            "scripts/ci/some-tool.py": "",
            "scripts/ci/test_some_tool.py": "",
            "scripts/ci/untested.py": "",
            "area/orchestration/dagster/lane.py": "",
            "area/orchestration/tests/test_lane.py": "",
        }.items():
            (self.root / path).parent.mkdir(parents=True, exist_ok=True)
            (self.root / path).write_text(text, encoding="utf-8")

    def test_a_member_file_selects_its_workspace_not_the_member(self):
        changed = ["area/crates/a/src/lib.rs", "docs/x.md"]
        self.assertEqual(verify_change.workspaces(changed, self.root), ["area"])

    def test_a_document_in_a_workspace_selects_no_workspace(self):
        self.assertEqual(verify_change.workspaces(["area/AGENTS.md", "area/crates/a/README.md"], self.root), [])

    def test_a_file_selects_its_named_test_beside_it_or_in_tests_above_and_a_test_selects_itself(self):
        changed = ["scripts/ci/some-tool.py", "scripts/ci/untested.py", "scripts/ci/test_some_tool.py",
                   "area/orchestration/dagster/lane.py", "area/x.md"]
        self.assertEqual(verify_change.named_tests(changed, self.root),
                         ["area/orchestration/tests/test_lane.py", "scripts/ci/test_some_tool.py"])


class Clippy(unittest.TestCase):
    def test_more_than_one_changed_crate_is_left_to_ci_and_one_is_linted(self):
        calls = []
        with mock.patch.object(verify_change, "run", lambda cmd, **kw: calls.append(cmd) or True), \
                mock.patch.object(verify_change, "free_bytes", lambda: None):
            self.assertTrue(verify_change.clippy([("area", "a"), ("other", "b")]))
            self.assertEqual(calls, [])
            self.assertTrue(verify_change.clippy([("area", "a")]))
        self.assertEqual(calls[0][:3], ["cargo", verify_change.CLIPPY[0], "-p"])
        self.assertEqual(calls[0][3], "a")


if __name__ == "__main__":
    unittest.main()
