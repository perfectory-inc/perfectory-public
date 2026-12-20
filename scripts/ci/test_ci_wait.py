#!/usr/bin/env python3
"""ci_wait.py: no answer is never a pass, and only a passed SHA lands."""

from __future__ import annotations

import contextlib
import io
import subprocess
import sys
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

    def __init__(self, runs: str | list[str], branch: str = "w/t5-harness", push_error: str = "") -> None:
        self.runs, self.branch, self.push_error, self.ran, self.envs = runs, branch, push_error, [], {}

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

    def test_only_a_worker_branch(self) -> None:
        self.assertEqual(main(Fake(listed("success"), branch="main"), "--land"), 2)

    def test_main_moving_three_times_stops(self) -> None:
        fake = Fake(listed("success"), push_error="! [remote rejected] HEAD -> main (cannot lock ref)")
        self.assertEqual(main(fake, "--land"), 2)
        self.assertEqual(fake.ran.count("git push origin HEAD:main"), ci_wait.LAND_TRIES)


if __name__ == "__main__":
    unittest.main()
