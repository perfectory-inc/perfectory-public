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

RELEASES = [
    {"headSha": "third", "updatedAt": "2026-12-31T12:00:00Z"},
    {"headSha": "second", "updatedAt": "2026-12-31T11:00:00Z"},
    {"headSha": "first", "updatedAt": "2026-12-31T10:00:00Z"},
]
MIGRATIONS = f"{before.FOUNDATION}/migrations"
GRANTS = f"{before.FOUNDATION}/infra/aws-base/grants.sql"
OPENED = f"{before.FOUNDATION}/infra/compose/open.sql"
LEFT_OUT, RUNNER = before.RUNS_THEM[0], f"{before.RUNS_THEM[1]}/src/main.rs"


def apply(at: str, moved: str) -> list[dict]:
    return [
        {"name": before.CHOOSES, "started_at": at, "conclusion": "success"},
        {"name": before.MOVES, "started_at": f"{at} moved", "conclusion": moved},
        {"name": "Another stack", "conclusion": "failure"},
    ]


class TheReleaseProductionRuns(unittest.TestCase):
    def test_it_is_the_one_the_last_apply_that_moved_the_services_chose(self) -> None:
        jobs = {
            3: apply("2026-12-31T12:01:00Z", "failure"),
            2: apply("2026-12-31T11:01:00Z", "success"),
            1: apply("2026-12-31T10:01:00Z", "success"),
        }
        moves = list(before.applied([3, 2, 1], jobs.__getitem__, RELEASES))
        self.assertEqual(moves[0], ("third", "2026-12-31T12:01:00Z moved", "failure"))
        self.assertEqual(before.running(moves), "second")
        # A run whose release did not succeed runs no job, and one that put the services back skips this one.
        jobs |= {4: [], 5: apply("2026-12-31T12:02:00Z", "skipped")}
        self.assertEqual([commit for commit, _, _ in before.applied([5, 4, 1], jobs.__getitem__, RELEASES)], ["first"])

    def test_an_apply_that_moved_the_services_counts_before_it_ends(self) -> None:
        going = [*apply("2026-12-31T12:01:00Z", "success"), {"name": "The last stack", "conclusion": None}]
        runs = {2: going, 1: apply("2026-12-31T11:01:00Z", "success")}

        def answer(*command: str) -> str:
            if "api" in command:
                return json.dumps({"jobs": next(jobs for run, jobs in runs.items() if f"/runs/{run}/" in command[-1])})
            if before.RELEASE in command:
                return json.dumps(RELEASES)
            return json.dumps([{"databaseId": run} for run in ([1] if "--status" in command else [2, 1])])

        with mock.patch.object(before, "run", answer):
            self.assertEqual(before.running(before.applied_on_main()), "third")

    def test_none_found_is_a_failure(self) -> None:
        with self.assertRaises(SystemExit):
            before.running(before.applied([1], {1: apply("2026-12-31T09:00:00Z", "success")}.__getitem__, RELEASES))
        with self.assertRaises(SystemExit):
            before.running([])

    def test_the_jobs_it_reads_are_the_workflows(self) -> None:
        workflow = (before.ROOT / ".github/workflows" / before.APPLY).read_text(encoding="utf-8")
        for name in (before.CHOOSES, before.MOVES):
            self.assertIn(f"\n    name: {name}\n", workflow)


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
