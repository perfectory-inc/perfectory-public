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


RED = '{"ci.yml": ["foundation-db", "repo", "required"], "release.yml": ["Build console"]}'


def main(fake: Fake, jobs: str = RED, shas: str = SHA, retry: str = "") -> tuple[str, str]:
    output = Path(tempfile.mkdtemp()) / "output"
    out = io.StringIO()
    with mock.patch.object(revert_culprit.subprocess, "run", fake), \
            mock.patch.dict(revert_culprit.os.environ, {"GITHUB_OUTPUT": str(output), "GITHUB_REPOSITORY": "o/r"}), contextlib.redirect_stdout(out):
        code = revert_culprit.main(["--sha", shas, "--jobs", jobs, "--branch", "w/t4-ssot5", "--retry", retry])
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
                          ["release.yml", "--ref", "main"]])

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


# As the logs print them: Vitest in colour, cargo-nextest, pytest, and a probe's own line that names no test.
LOG = """2026-12-25T13:36:00.1Z      \x1b[31m×\x1b[39m a visitor past the allowance is answered 429 20435ms
2026-12-25T13:36:00.2Z         FAIL [   0.010s] (3/9) a-crate::it a_test
2026-12-25T13:36:00.3Z FAILED tests/test_x.py::test_y - AssertionError
2026-12-25T13:36:00.4Z a-probe https://x: FAILED GET /v1
2026-12-25T13:36:00.5Z ##[error]Process completed with exit code 1.
"""


class SecondTryTest(unittest.TestCase):
    """2026-12-25: one test's timeout on a busy runner took thirteen sound commits off main."""

    def tried(self, conclusion: str, main_moves: bool = False) -> tuple[str, str, Fake, list[int]]:
        fake, waits, ends = Fake(), [], iter(["in_progress", "completed"])
        heads = iter(["1\n", "2\n" if main_moves else "1\n"])

        def ran(args, **kwargs):
            if args == ["git", "rev-parse", "origin/main"]:
                return answer(next(heads))
            return fake(args, **kwargs)

        def api(path: str) -> dict:
            if "/jobs?" in path:
                return {"jobs": [{"id": 1, "name": name, "conclusion": "failure", "html_url": "https://x/1",
                                  "steps": [{"conclusion": "failure"}]} for name in ("suites", "required")]}
            return {"status": next(ends), "conclusion": conclusion}

        with mock.patch.object(revert_culprit, "api", api), mock.patch.object(revert_culprit, "job_log", lambda *_: LOG), \
                mock.patch.object(revert_culprit.passed_on_a_second_try, "__defaults__", (waits.append,)):
            output, out = main(ran, retry="7")
        self.assertIn(["gh", "api", "-X", "POST", "repos/o/r/actions/runs/7/rerun-failed-jobs"], fake.full)
        self.assertEqual(waits, [revert_culprit.POLL_SECONDS])
        return output, out, fake, waits

    def test_a_job_that_passes_on_the_second_try_reverts_nothing_and_names_the_tests(self) -> None:
        output, _, fake, _ = self.tried("success")
        self.assertEqual(output, "reverted=\nnote=다시 돌리니 초록, 되돌리지 않음. 흔들린 시험(오늘 고칠 것): suites: "
                                 "a visitor past the allowance is answered 429 20435ms, (3/9) a-crate::it a_test, "
                                 "tests/test_x.py::test_y - AssertionError\nflaky=true\n")
        self.assertNotIn("git push origin HEAD:main", fake.ran)

    def test_a_job_that_fails_again_is_reverted(self) -> None:
        output, _, fake, _ = self.tried("failure")
        self.assertTrue(output.startswith(f"reverted={REVERT}\nnote=자동 되돌림"))
        self.assertIn("git push origin HEAD:main", fake.ran)

    def test_a_log_not_served_yet_is_asked_again_and_then_done_without(self) -> None:
        answers, waits = iter([answer(code=1, stderr="HTTP 404"), answer(LOG)]), []
        with contextlib.redirect_stdout(io.StringIO()):
            with mock.patch.object(revert_culprit.subprocess, "run", side_effect=lambda *_, **__: next(answers)):
                self.assertEqual(revert_culprit.job_log("o/r", {"id": 7}, wait=waits.append), LOG)
            self.assertEqual(waits, [revert_culprit.LOG_WAIT_SECONDS])
            with mock.patch.object(revert_culprit.subprocess, "run", return_value=answer(code=1, stderr="HTTP 404")):
                self.assertEqual(revert_culprit.job_log("o/r", {"id": 7}, wait=lambda _: None), "")

    def test_main_moving_during_the_second_try_leaves_it_to_the_next_look(self) -> None:
        output, out, fake, _ = self.tried("failure", main_moves=True)
        self.assertEqual(output, "reverted=\nnote=\n")
        self.assertIn("main moved", out)
        self.assertNotIn("git push origin HEAD:main", fake.ran)


if __name__ == "__main__":
    unittest.main()
