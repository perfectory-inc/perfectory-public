#!/usr/bin/env python3
"""ci_wait.py: no answer is never a pass, and only a passed SHA lands."""

from __future__ import annotations

import contextlib
import io
import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

import ci_wait  # noqa: E402

SHA = "a" * 40


def answer(stdout: str = "", code: int = 0, stderr: str = "") -> subprocess.CompletedProcess[str]:
    return subprocess.CompletedProcess([], code, stdout, stderr)


class Fake:
    """Answers each command by its first words; records what ran."""

    def __init__(self, runs: str | list[str], branch: str = "w/t5-harness", push_error: str = "",
                 rules: str = '[{"type": "deletion"}]', prs: list[str] | None = None, edited: str = "",
                 migrations: str = "", checks: str = "error") -> None:
        self.runs, self.branch, self.push_error, self.ran, self.envs = runs, branch, push_error, [], {}
        self.edited, self.migrations, self.checks = edited, migrations, checks
        self.rules, self.prs = rules, prs or ['{"state": "MERGED", "mergeCommit": {"oid": "%s"}}' % SHA]

    def __call__(self, args, **kwargs):
        self.ran.append(" ".join(args[:4]))
        self.envs[" ".join(args[:4])] = kwargs.get("env")
        if args[:3] == ["git", "branch", "--show-current"]:
            return answer(self.branch + "\n")
        if args[:2] == ["git", "rev-parse"]:
            return answer(SHA + "\n")
        if args[:3] == ["gh", "run", "list"]:
            runs = self.runs if isinstance(self.runs, str) else self.runs.pop(0) if len(self.runs) > 1 else self.runs[0]
            return answer(runs) if runs != "limit" else answer(code=1, stderr="HTTP 403: API rate limit exceeded")
        if args[:2] == ["gh", "api"] and "rules/branches/main" in args[2]:
            return answer(self.rules) if self.rules != "error" else answer(code=1, stderr="HTTP 502")
        if args[:2] == ["gh", "api"] and f"commits/{SHA}/check-runs?check_name=images&" in args[2]:
            return answer(self.checks) if self.checks != "error" else answer(code=1, stderr="HTTP 502")
        if args[:3] == ["gh", "pr", "view"]:
            return answer(self.prs.pop(0) if len(self.prs) > 1 else self.prs[0])
        if args[:2] == ["git", "diff"]:
            return answer(self.edited)
        if args[:2] == ["git", "ls-files"]:
            return answer(self.migrations)
        if args[:3] == ["git", "push", "origin"] and self.push_error:
            return answer(code=1, stderr=self.push_error)
        return answer()


def main(fake: Fake, *argv: str) -> int:
    with mock.patch.object(ci_wait.subprocess, "run", fake), mock.patch.object(ci_wait.time, "sleep"), \
            contextlib.redirect_stdout(io.StringIO()), contextlib.redirect_stderr(io.StringIO()):
        return ci_wait.main(list(argv))


def listed(*conclusions: str) -> str:
    return "[" + ",".join(
        f'{{"databaseId": {i}, "headSha": "{SHA}", "name": "w{i}", "status": "{"queued" if c == "queued" else "completed"}", '
        f'"conclusion": "{"" if c == "queued" else c}"}}'
        for i, c in enumerate(conclusions)) + "]"


class CiWaitTest(unittest.TestCase):
    def test_only_land_pushes_to_main(self) -> None:
        fake = Fake(listed("success"))
        self.assertEqual(main(fake, "--land"), 0)
        self.assertEqual(fake.envs["git push origin HEAD:main"][ci_wait.LAND_ENV], "ci_wait")
        to_main, to_branch = f"HEAD {SHA} refs/heads/main {SHA}\n", f"HEAD {SHA} refs/heads/w/t6 {SHA}\n"
        with mock.patch.dict(ci_wait.os.environ, {}, clear=True), contextlib.redirect_stderr(io.StringIO()):
            self.assertEqual(ci_wait.pre_push(to_main), 1)
            self.assertEqual(ci_wait.pre_push(to_branch), 0)
        with mock.patch.dict(ci_wait.os.environ, {ci_wait.LAND_ENV: "ci_wait"}):
            self.assertEqual(ci_wait.pre_push(to_main), 0)

    def test_all_passed_lands(self) -> None:
        fake = Fake(listed("success", "skipped"))
        self.assertEqual(main(fake, "--land"), 0)
        self.assertIn("git push origin HEAD:main", fake.ran)

    def test_a_run_that_starts_later_is_waited_for(self) -> None:
        fake = Fake([listed("queued"), listed("success", "queued"), listed("success", "success")])
        self.assertEqual(main(fake, "--land"), 0)
        self.assertEqual([r for r in fake.ran if r.startswith("gh run watch")], ["gh run watch 0", "gh run watch 1"])

    def test_a_failed_run_stops_before_main(self) -> None:
        fake = Fake(listed("success", "failure"))
        self.assertEqual(main(fake, "--land"), 1)
        self.assertNotIn("git push origin HEAD:main", fake.ran)

    def test_no_run_or_the_rate_limit_is_no_answer(self) -> None:
        for runs in ("[]", "limit"):
            with self.subTest(runs=runs):
                fake = Fake(runs)
                self.assertEqual(main(fake, "--land"), 2)
                self.assertNotIn("git push origin HEAD:main", fake.ran)

    def test_a_push_waits_while_branch_runs_are_queued_and_an_urgent_one_does_not(self) -> None:
        def queued(branch: str) -> str:
            return "[" + ",".join([f'{{"headBranch": "{branch}"}}'] * ci_wait.QUEUED_RUNS_LIMIT) + "]"

        push = f"git push -q --force-with-lease={Fake('').branch}"
        for argv, lists, asked_before_push in (
            (["--push"], [queued("renovate/x"), queued("w/t1"), queued("main"), listed("success")], 3),
            (["--push", "--urgent"], [listed("success")], 0),
        ):
            with self.subTest(argv=argv):
                fake = Fake(lists)
                self.assertEqual(main(fake, *argv), 0)
                before = fake.ran[:fake.ran.index(push)]
                self.assertEqual(sum(r.startswith("gh run list") for r in before), asked_before_push)

    def test_only_a_worker_branch(self) -> None:
        self.assertEqual(main(Fake(listed("success"), branch="main"), "--land"), 2)

    def test_what_main_already_holds_is_checked_on_the_rebased_head(self) -> None:
        fake = Fake(listed("success"), migrations="a/migrations/20261225100000_x.sql\nb/migrations/20261225100000_y.sql\n")
        self.assertEqual(main(fake, "--land"), 0)
        self.assertLess(fake.ran.index("git rebase origin/main"), fake.ran.index("git diff --name-status -M100%"))
        for refused in (Fake(listed("success"), edited="M\ta/migrations/20261225100000_x.sql\n",
                             migrations="a/migrations/20261225100001_y.sql\n"),
                        Fake(listed("success"), migrations="a/migrations/20261225100000_x.sql\na/migrations/20261225100000_y.sql\n")):
            self.assertEqual(main(refused, "--land"), 1)
            self.assertNotIn("git push origin HEAD:main", refused.ran)

    def test_git_names_an_edited_a_renamed_and_a_deleted_migration_and_not_a_new_or_a_moved_one(self) -> None:
        env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
        with tempfile.TemporaryDirectory() as scratch:
            def git(*args: str) -> str:
                return subprocess.run(["git", "-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "commit.gpgsign=false",
                                       *args], cwd=scratch, env=env, check=True, capture_output=True, text=True).stdout
            folder = Path(scratch, "area/migrations")
            folder.mkdir(parents=True)
            (folded := Path(scratch, "folded/migrations")).mkdir(parents=True)
            for version in "123":
                (folded / f"2026122510000{version}_x.sql").write_text(f"select {version}0;\n", encoding="utf-8")
            gone = Path(scratch, "retired/migrations")
            gone.mkdir(parents=True)
            old, new = Path(scratch, "platforms/area/migrations"), Path(scratch, "migrations")
            old.mkdir(parents=True), new.mkdir()
            for version in "67":
                (old / f"2026122510000{version}_x.sql").write_text(f"select {version};\n", encoding="utf-8")
            (gone / "20261225100000_x.sql").write_text("select 0;\n", encoding="utf-8")
            for version in "123":
                (folder / f"2026122510000{version}_x.sql").write_text(f"select {version};\n", encoding="utf-8")
            git("init", "-q"), git("add", "-A"), git("commit", "-qm", "main"), git("update-ref", "refs/remotes/origin/main", "HEAD")
            (folder / "20261225100001_x.sql").write_text("select 9;\n", encoding="utf-8")
            (folder / "20261225100002_x.sql").unlink()
            (gone / "20261225100000_x.sql").unlink()  # the whole service left: not named
            (old / "20261225100006_x.sql").rename(new / "20261225100006_x.sql")  # moved with its folder: not named
            (old / "20261225100007_x.sql").unlink()  # moved and edited: named
            (new / "20261225100007_x.sql").write_text("select 8;\n", encoding="utf-8")
            (folder / "20261225100003_x.sql").rename(folder / "20261225100003_y.sql")
            (folder / "20261225100004_new.sql").write_text("select 4;\n", encoding="utf-8")
            (folded / "20261225100001_x.sql").unlink()  # folded into the baseline with the next: not named
            (folded / "20261225100002_x.sql").unlink()
            (folded / "20261225100002_baseline.sql").write_text("select 1, 2;\n", encoding="utf-8")
            (folded / "20261225100003_x.sql").unlink()  # past the baseline: named
            git("add", "-A"), git("commit", "-qm", "branch")
            real = subprocess.run
            with mock.patch.object(ci_wait.subprocess, "run", lambda args, **kw: real(args, **{**kw, "cwd": scratch, "env": env})), \
                    self.assertRaises(ci_wait.Refused) as refused:
                ci_wait.keep_what_main_holds()
        self.assertEqual([name for name in str(refused.exception).split() if name.endswith(".sql")],
                         [*(f"area/migrations/2026122510000{version}_x.sql" for version in "123"),
                          "folded/migrations/20261225100003_x.sql",
                          "platforms/area/migrations/20261225100007_x.sql"])

    def test_main_moving_three_times_stops(self) -> None:
        fake = Fake(listed("success"), push_error="! [remote rejected] HEAD -> main (cannot lock ref)")
        self.assertEqual(main(fake, "--land"), 2)
        self.assertEqual(fake.ran.count("git push origin HEAD:main"), ci_wait.LAND_TRIES)


class PassedBeforeTest(unittest.TestCase):
    """--passed: main skips what this answers true for, so only a success is a pass."""

    def says(self, checks: str) -> tuple[int, str]:
        with mock.patch.object(ci_wait.subprocess, "run", Fake("[]", checks=checks)), \
                contextlib.redirect_stdout(io.StringIO()) as out, contextlib.redirect_stderr(io.StringIO()):
            code = ci_wait.main(["--passed", "images", "--sha", SHA])
        return code, out.getvalue().strip()

    def test_only_the_success_of_the_last_run_that_ran_is_a_pass(self) -> None:
        for conclusions, answered in {
            (): "false", ("skipped",): "false", ("cancelled",): "false", ("neutral",): "false", ("timed_out",): "false",
            ("failure",): "false", (None,): "false", ("success",): "true",
            # What a landed commit holds: its branch's pass, then main's own push, which skips the job.
            ("success", "skipped", "skipped"): "true",
            ("success", "failure"): "false", ("success", "cancelled"): "false", ("failure", "success"): "true",
        }.items():
            runs = [{"status": "completed" if each else "in_progress", "conclusion": each,
                     "completed_at": f"2026-01-01T00:00:0{at}Z" if each else None} for at, each in enumerate(conclusions)]
            with self.subTest(conclusions):
                self.assertEqual(self.says(json.dumps({"check_runs": runs})), (0, answered))

    def test_no_answer_from_github_is_not_a_pass(self) -> None:
        self.assertEqual(self.says("error"), (2, ""))


class LaunchGateTest(unittest.TestCase):
    """Once main's live rules hold the merge queue, --land goes through a pull request and the queue, never a push."""

    GATE = '[{"type": "pull_request"}, {"type": "merge_queue"}]'

    def test_with_the_gate_on_it_opens_a_pull_request_and_waits_for_the_queue(self) -> None:
        fake = Fake(listed("success"), rules=self.GATE, prs=['{}', '{"state": "OPEN", "autoMergeRequest": {}}',
                                                             '{"state": "MERGED", "mergeCommit": {"oid": "%s"}}' % SHA])
        self.assertEqual(main(fake, "--land"), 0)
        self.assertIn("gh pr create --base", fake.ran)
        self.assertIn("gh pr merge w/t5-harness", fake.ran)
        self.assertNotIn("git push origin HEAD:main", fake.ran)

    def test_an_open_pull_request_is_kept(self) -> None:
        fake = Fake(listed("success"), rules=self.GATE, prs=['{"state": "OPEN"}', '{"state": "MERGED", "mergeCommit": {"oid": "%s"}}' % SHA])
        self.assertEqual(main(fake, "--land"), 0)
        self.assertNotIn("gh pr create --base", fake.ran)

    def test_a_pull_request_the_queue_dropped_fails(self) -> None:
        fake = Fake(listed("success"), rules=self.GATE, prs=['{}', '{"state": "OPEN", "autoMergeRequest": null}'])
        self.assertEqual(main(fake, "--land"), 1)

    def test_unreadable_rules_are_no_answer(self) -> None:
        fake = Fake(listed("success"), rules="error")
        self.assertEqual(main(fake, "--land"), 2)
        self.assertNotIn("git push origin HEAD:main", fake.ran)


if __name__ == "__main__":
    unittest.main()
