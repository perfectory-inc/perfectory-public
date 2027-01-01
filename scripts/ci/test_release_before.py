#!/usr/bin/env python3
"""The release production runs is found from its applies, and gets the change's database and nothing else of it."""

from __future__ import annotations

import json
import sys
import tempfile
import unittest
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import release_before as before  # noqa: E402

MIGRATIONS = f"{before.FOUNDATION}/migrations"
GRANTS = f"{before.FOUNDATION}/infra/aws-base/grants.sql"
OPENED = f"{before.FOUNDATION}/infra/compose/open.sql"
LEFT_OUT, RUNNER = before.RUNS_THEM[0], f"{before.RUNS_THEM[1]}/src/main.rs"


def release(number: int) -> dict:
    return {"databaseId": number, "headSha": f"commit {number}"}


def jobs_of(moved: str | None) -> list[dict]:
    """A release's jobs, and how the one that moves the services ended; None while it waits or runs."""
    return [{"name": "Build console", "started_at": "", "conclusion": "success"},
            {"name": before.MOVES, "started_at": "then", "conclusion": moved},
            {"name": "Apply cdn / Apply", "started_at": "", "conclusion": "failure"}]


class TheReleaseProductionRuns(unittest.TestCase):
    def test_it_is_the_last_one_that_moved_the_services(self) -> None:
        # One that is still going, whatever comes after the services; one that stopped before them; one that failed there.
        jobs = {5: jobs_of(None), 4: [{"name": "Apply platform", "conclusion": "skipped"}], 3: jobs_of("failure"), 2: jobs_of("success"), 1: jobs_of("success")}
        moves = list(before.applied(map(release, (5, 4, 3, 2, 1)), jobs.__getitem__))
        self.assertEqual([(commit, ended) for commit, _, ended in moves], [("commit 3", "failure"), ("commit 2", "success"), ("commit 1", "success")])
        self.assertEqual((moves[0][1], before.running(moves)), ("then", "commit 2"))

    def test_none_found_is_a_failure(self) -> None:
        with self.assertRaises(SystemExit):
            before.running(before.applied([release(1)], {1: jobs_of("failure")}.__getitem__))

    def test_before_the_first_release_of_one_run_it_is_what_a_run_apart_applied(self) -> None:
        apart = [{"name": "Choose the release to apply", "started_at": "2026-12-31T11:01:00Z", "conclusion": "success"},
                 {"name": "Apply platform", "started_at": "then", "conclusion": "success"}]
        jobs = {3: jobs_of(None), 2: [{"name": "Build console", "conclusion": "success"}], 90: apart}

        def answer(*command: str) -> str:
            if "api" in command:
                return json.dumps({"jobs": next(found for run, found in jobs.items() if f"/runs/{run}/" in command[-1])})
            if "aws-apply.yml" in command:
                return json.dumps([{"databaseId": 90}])
            if "--status" in command:
                return json.dumps([{"headSha": "later", "updatedAt": "2026-12-31T12:00:00Z"}, {"headSha": "commit 2", "updatedAt": "2026-12-31T11:00:00Z"}])
            return json.dumps([release(3), release(2)])

        with mock.patch.object(before, "run", answer):
            self.assertEqual(before.running(before.applied_on_main()), "commit 2")
            jobs[3] = jobs_of("success")
            self.assertEqual(before.running(before.applied_on_main()), "commit 3")

    def test_the_job_it_reads_is_the_workflows(self) -> None:
        workflows = before.ROOT / ".github/workflows"
        caller, called = before.MOVES.split(" / ")
        self.assertIn(f"\n    name: {caller}\n", (workflows / before.RELEASE).read_text(encoding="utf-8"))
        self.assertIn(f"\n    name: {called}\n", (workflows / "aws-apply.yml").read_text(encoding="utf-8"))


class TheCheckout(unittest.TestCase):
    def setUp(self) -> None:
        directory = tempfile.TemporaryDirectory(ignore_cleanup_errors=True)
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.git("init", "--quiet", "--initial-branch=main")
        old = {"code.rs": "old", LEFT_OUT: "old", RUNNER: "old"}
        self.first = self.commit({f"{MIGRATIONS}/1.sql": "one", GRANTS: "a", OPENED: "o", **old})
        self.git("branch", "change")

    def git(self, *command: str) -> str:
        settings = ("-c", "user.name=t", "-c", "user.email=t@example.invalid", "-c", "core.hooksPath=/dev/null")
        return before.run("git", *settings, *command, root=self.root)

    def read(self, name: str) -> str:
        return (self.root / name).read_text(encoding="utf-8")

    def commit(self, files: dict[str, str]) -> str:
        for name, text in files.items():
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_text(text, encoding="utf-8")
        self.git("add", "--all")
        self.git("commit", "--quiet", "--message", "c")
        return self.git("rev-parse", "HEAD").strip()

    def test_a_branch_behind_the_release_keeps_the_migrations_production_has(self) -> None:
        release = self.commit({f"{MIGRATIONS}/2.sql": "two", "code.rs": "released"})
        self.git("switch", "--quiet", "change")
        self.commit({f"{MIGRATIONS}/3.sql": "three", "code.rs": "changed", GRANTS: "b", LEFT_OUT: "new", RUNNER: "new"})
        self.assertTrue(before.check_out(release, root=self.root))
        self.assertEqual(sorted(path.name for path in (self.root / MIGRATIONS).iterdir()), ["1.sql", "2.sql", "3.sql"])
        # Both edited the code, and it is the release's.
        self.assertEqual([self.read("code.rs"), self.read(GRANTS)], ["released", "b"])
        self.assertEqual([self.read(LEFT_OUT), self.read(RUNNER)], ["new", "new"])

    def test_the_same_database_leaves_the_checkout_alone(self) -> None:
        self.commit({"code.rs": "changed"})
        self.assertFalse(before.check_out(self.first, root=self.root))
        self.assertEqual(self.read("code.rs"), "changed")

    def test_two_edits_of_one_file_of_the_database_are_refused(self) -> None:
        release = self.commit({GRANTS: "released"})
        self.git("switch", "--quiet", "change")
        self.commit({GRANTS: "changed"})
        with self.assertRaises(SystemExit) as refused:
            before.check_out(release, root=self.root)
        self.assertIn("grants.sql", str(refused.exception))


if __name__ == "__main__":
    unittest.main()
