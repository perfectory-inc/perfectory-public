#!/usr/bin/env python3
"""revert_culprit.py: a certain culprit is reverted on main once, and anything doubtful pushes nothing."""

from __future__ import annotations

import contextlib
import io
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import revert_culprit  # noqa: E402

SHA = "c" * 40
REVERT = "d" * 40


def answer(stdout: str = "", code: int = 0, stderr: str = "") -> subprocess.CompletedProcess[str]:
    return subprocess.CompletedProcess([], code, stdout, stderr)


class Fake:
    """Answers git and gh by their first words; records what ran."""

    def __init__(self, *, on_main: bool = True, reverted_before: str = "", subject: str = "feat: b",
                 conflict: bool = False, push_errors: tuple[str, ...] = (), dispatch_error: str = "",
                 touched: str = "scripts/ci/x.py\n") -> None:
        self.on_main, self.reverted_before, self.subject, self.conflict = on_main, reverted_before, subject, conflict
        self.touched = touched
        self.push_errors, self.dispatch_error, self.ran, self.full = list(push_errors), dispatch_error, [], []

    def __call__(self, args, **_kwargs):
        self.ran.append(" ".join(args[:4]))
        self.full.append(list(args))
        if args[:2] == ["git", "merge-base"]:
            return answer(code=0 if self.on_main else 1)
        if args[:3] == ["git", "log", "--format=%H"]:
            return answer(self.reverted_before)
        if args[:4] == ["git", "log", "-1", "--format=%s"]:
            return answer(self.subject + "\n")
        if args[:2] == ["git", "diff-tree"]:
            return answer(self.touched)
        if args[:3] == ["git", "revert", "--no-commit"] and self.conflict:
            return answer(code=1, stderr="CONFLICT (content)")
        if args[:2] == ["git", "push"] and self.push_errors:
            return answer(code=1, stderr=self.push_errors.pop(0))
        if args[:2] == ["git", "rev-parse"]:
            return answer(REVERT + "\n")
        if args[:3] == ["gh", "workflow", "run"] and self.dispatch_error:
            return answer(code=1, stderr=self.dispatch_error)
        return answer()


RED = '{"ci.yml": ["foundation-db", "repo", "required"], "foundation-release-build.yml": ["Build the AWS images"]}'


def main(fake: Fake, jobs: str = RED, shas: str = SHA) -> tuple[str, str]:
    output = Path(tempfile.mkdtemp()) / "output"
    out = io.StringIO()
    with mock.patch.object(revert_culprit.subprocess, "run", fake), \
            mock.patch.dict(revert_culprit.os.environ, {"GITHUB_OUTPUT": str(output)}), contextlib.redirect_stdout(out):
        code = revert_culprit.main(["--sha", shas, "--jobs", jobs, "--branch", "w/t4-ssot5"])
    assert code == 0
    return output.read_text(encoding="utf-8"), out.getvalue()


class RevertTest(unittest.TestCase):
    def test_a_certain_culprit_is_reverted_pushed_and_its_red_jobs_run_on_main(self) -> None:
        fake = Fake()
        output, _ = main(fake)
        self.assertEqual(output, f"reverted={REVERT}\nnote=자동 되돌림: {SHA[:10]} feat: b (작업 가지 w/t4-ssot5) → {REVERT[:10]}\n")
        self.assertIn(f"git revert --no-commit {SHA}", fake.ran)
        commit = next(args for args in fake.full if args[:2] == ["git", "commit"])
        self.assertEqual(commit[3:6], ["-m", 'Revert "feat: b"', "-m"])
        self.assertEqual(commit[6], f"This reverts commit {SHA}.")
        self.assertIn("git push origin HEAD:main", fake.ran)
        self.assertEqual([args[3:] for args in fake.full if args[:3] == ["gh", "workflow", "run"]],
                         [["ci.yml", "--ref", "main", "-f", "jobs=foundation-db repo"],
                          ["foundation-release-build.yml", "--ref", "main"]])

    def test_when_only_the_plan_or_the_result_was_red_every_job_runs(self) -> None:
        fake = Fake()
        main(fake, jobs='{"ci.yml": ["plan", "required"]}')
        self.assertIn(["gh", "workflow", "run", "ci.yml", "--ref", "main"], fake.full)

    def test_a_push_s_commits_are_reverted_newest_first_in_one_commit_naming_each(self) -> None:
        older = "a" * 40
        fake = Fake()
        output, _ = main(fake, shas=f"{older} {SHA}")
        self.assertEqual(output, f"reverted={REVERT}\nnote=자동 되돌림: {older[:10]}..{SHA[:10]} (2개) feat: b "
                                 f"(작업 가지 w/t4-ssot5) → {REVERT[:10]}\n")
        self.assertIn(["git", "revert", "--no-commit", SHA, older], fake.full)
        commit = next(args for args in fake.full if args[:2] == ["git", "commit"])
        self.assertEqual(commit[4], 'Revert "feat: b" 외 같은 push 의 1개')
        self.assertEqual(commit[6], f"This reverts commit {older}.\nThis reverts commit {SHA}.")
        self.assertEqual(fake.ran.count("git push origin HEAD:main"), 1)

    def assert_nothing_pushed(self, fake: Fake, why: str) -> None:
        output, out = main(fake)
        self.assertEqual(output, "reverted=\nnote=\n")
        self.assertNotIn("git push origin HEAD:main", fake.ran)
        self.assertNotIn("gh workflow run", " ".join(fake.ran))
        self.assertIn(why, out)

    def test_a_commit_reverted_before_is_not_reverted_again(self) -> None:
        self.assert_nothing_pushed(Fake(reverted_before="e" * 40 + "\n"), "once only")

    def test_a_commit_not_on_main_is_not_reverted(self) -> None:
        self.assert_nothing_pushed(Fake(on_main=False), "is not on main")

    def test_a_revert_is_never_reverted(self) -> None:
        self.assert_nothing_pushed(Fake(subject='Revert "feat: a"'), "a revert is never reverted")

    def test_a_commit_touching_a_migration_is_not_reverted(self) -> None:
        fake = Fake(touched="platforms/foundation-platform/migrations/20261223140000_x.sql\n")
        self.assert_nothing_pushed(fake, "migrations go forward only")
        self.assertNotIn("git revert --no-commit", " ".join(fake.ran))

    def test_a_migration_readme_is_not_a_migration(self) -> None:
        self.assertIsNone(revert_culprit.MIGRATION.search("platforms/foundation-platform/migrations/README.md"))
        self.assertTrue(revert_culprit.MIGRATION.search(
            "platforms/foundation-platform/services/foundation-map-edit-gateway/migrations/20260101000000_a.sql"))

    def test_a_conflict_is_aborted_and_only_warned(self) -> None:
        fake = Fake(conflict=True)
        self.assert_nothing_pushed(fake, "fixes forward")
        self.assertIn("git revert --abort", fake.ran)

    def test_main_moving_first_is_rebased_and_pushed_once_more(self) -> None:
        fake = Fake(push_errors=("! [rejected] HEAD -> main (fetch first)",))
        output, _ = main(fake)
        self.assertTrue(output.startswith(f"reverted={REVERT}\n"))
        self.assertEqual(fake.ran.count("git push origin HEAD:main"), 2)
        self.assertIn("git rebase -q origin/main", fake.ran)

    def test_a_second_refusal_or_another_error_gives_up(self) -> None:
        rejected = "! [rejected] HEAD -> main (fetch first)"
        self.assert_nothing_pushed_after_push(Fake(push_errors=(rejected, rejected)), 2)
        self.assert_nothing_pushed_after_push(Fake(push_errors=("refusing to allow a GitHub App to create or update workflow",)), 1)

    def assert_nothing_pushed_after_push(self, fake: Fake, pushes: int) -> None:
        output, out = main(fake)
        self.assertEqual(output, "reverted=\nnote=\n")
        self.assertEqual(fake.ran.count("git push origin HEAD:main"), pushes)
        self.assertIn("nothing reverted", out)

    def test_a_workflow_without_workflow_dispatch_is_warned_and_the_revert_stands(self) -> None:
        output, out = main(Fake(dispatch_error="Workflow does not have 'workflow_dispatch' trigger"))
        self.assertTrue(output.startswith(f"reverted={REVERT}\n"))
        self.assertIn("was not run on the revert", out)


if __name__ == "__main__":
    unittest.main()
