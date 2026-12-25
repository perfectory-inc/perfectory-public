#!/usr/bin/env python3
"""scripts/ci/undone_commits.py on the two shapes that happened (#1780, be8c95f1f8) and the ways that are fine."""

import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

CHECK = Path(__file__).resolve().parent / "undone_commits.py"
# A git hook binds git to the real repository through GIT_*; the fixture must not inherit that.
ENV = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")} | {
    f"GIT_{role}_{field}": "t@example.invalid" for role in ("AUTHOR", "COMMITTER") for field in ("NAME", "EMAIL")}


class UndoneCommits(unittest.TestCase):
    def setUp(self) -> None:
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        self.repo = Path(scratch.name)
        self.git("init", "-q")

    def git(self, *args: str) -> str:
        return subprocess.run(["git", "-c", "commit.gpgsign=false", *args], cwd=self.repo, env=ENV, check=True,
                              capture_output=True, text=True).stdout.strip()

    def commit(self, message: str, **files: str) -> str:
        for name, text in files.items():
            (self.repo / f"{name}.txt").write_text(text, encoding="utf-8", newline="\n")
        self.git("add", "-A")
        self.git("commit", "-q", "-m", message)
        return self.git("rev-parse", "HEAD")

    def incident(self, before: str, after: str) -> None:
        """A branch that began before main took the commit turning rig.txt's `before` into `after`."""
        start = self.commit("the start", download="once\n", rig=before)
        self.main = self.commit("feat: the dev rig (#1777)", rig=after)
        self.git("update-ref", "refs/remotes/origin/main", self.main)
        self.git("checkout", "-q", "--detach", start)
        self.branch = self.commit("fix: retry", download="with retries\n")

    def squashed(self, message: str = "fix: retry") -> int:
        self.git("checkout", "-q", "--detach", self.branch)
        self.git("reset", "-q", "--soft", self.main)
        self.git("commit", "-q", "-m", message)
        return self.verdict()

    def verdict(self) -> int:
        return subprocess.run([sys.executable, str(CHECK)], cwd=self.repo, env=ENV, capture_output=True, check=False).returncode

    def test_a_squash_onto_a_newer_main_is_refused_unless_it_names_the_commit(self) -> None:
        self.incident("", "".join(f"rig step {n}\n" for n in range(25)))
        self.assertEqual(self.verdict(), 0, "never rebased")
        self.assertEqual(self.squashed(), 1)
        for message in (f"Reverts {self.main[:12]}", "Reverts #1777", f"This reverts commit {self.main}."):
            self.assertEqual(self.squashed(f"fix: retry\n\n{message}"), 0, message)
        self.git("checkout", "-q", "--detach", self.main)
        self.git("cherry-pick", self.branch)
        self.assertEqual(self.verdict(), 0, "rebased")

    def test_putting_deleted_lines_back_is_refused(self) -> None:
        self.incident("".join(f"old step {n}\n" for n in range(12)), "old step 0\n")
        self.assertEqual(self.squashed(), 1)

    def test_moving_the_lines_to_another_file_is_fine(self) -> None:
        self.incident("", "".join(f"rig step {n}\n" for n in range(25)))
        self.git("checkout", "-q", "--detach", self.main)
        self.git("mv", "rig.txt", "stack.txt")
        self.git("commit", "-q", "-m", "refactor: one stack")
        self.assertEqual(self.verdict(), 0)

    def test_moving_two_files_of_one_commit_is_fine_though_main_rewrote_the_first(self) -> None:
        steps = {name: "".join(f"{name} step {n}\n" for n in range(25)) for name in ("alarm", "rig")}
        self.commit("the start", download="once\n")
        self.commit("feat: two rigs", **steps)
        self.main = self.commit("refactor: the alarm anew",
                                alarm="alarm step 0\n" + "".join(f"bell {n}\n" for n in range(25)))
        self.git("update-ref", "refs/remotes/origin/main", self.main)
        self.git("mv", "alarm.txt", "bell.txt")
        self.git("mv", "rig.txt", "stack.txt")
        self.git("commit", "-q", "-m", "refactor: new names")
        self.assertEqual(self.verdict(), 0)


if __name__ == "__main__":
    unittest.main()
