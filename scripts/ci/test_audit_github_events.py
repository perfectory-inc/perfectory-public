#!/usr/bin/env python3
"""The GitHub events the audit chain imports on AWS are written once each, with what every deploy shipped (root
ADR-0643 §2)."""

from __future__ import annotations

import importlib.util
import pathlib
import tempfile
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location("audit_github_events",
                                              pathlib.Path(__file__).with_name("audit_github_events.py"))
age = importlib.util.module_from_spec(spec)
spec.loader.exec_module(age)


def run(number: int, conclusion: str, sha: str) -> dict:
    return {"id": 9000 + number, "run_attempt": 1, "head_sha": sha, "conclusion": conclusion,
            "created_at": f"2026-12-0{number}T00:00:00Z", "updated_at": f"2026-12-0{number}T00:30:00Z",
            "run_started_at": f"2026-12-0{number}T00:01:00Z", "event": "workflow_run",
            "triggering_actor": {"id": 7, "login": "someone", "extra": "dropped"},
            "html_url": f"https://example.invalid/runs/{number}"}


class ShippedTest(unittest.TestCase):
    def test_only_a_squash_subjects_trailing_number_counts(self) -> None:
        self.assertEqual(age.shipped(["feat: a (#12)", "fix: names #13 inside", "chore: b (#14)", "merge (#0)"]),
                         [12, 14])


class DeployTest(unittest.TestCase):
    def setUp(self) -> None:
        self.ranges = []

    def compare(self, base: str, head: str) -> list[str]:
        self.ranges.append((base, head))
        return {("a", "c"): ["x (#5)", "y (#6)"]}.get((base, head), [])

    def test_a_success_ships_the_range_from_the_success_before_it(self) -> None:
        runs = [run(3, "success", "c"), run(2, "failure", "b"), run(1, "success", "a")]
        objects = age.deploy_objects(runs, self.compare, complete=True)
        third = objects["deploy/9003-1.json"]
        self.assertEqual((third["since_sha"], third["shipped"]), ("a", [5, 6]))
        self.assertEqual(objects["deploy/9002-1.json"]["shipped"], [])
        # The first apply ever: nothing before it to tell from.
        self.assertIsNone(objects["deploy/9001-1.json"]["since_sha"])
        self.assertEqual(self.ranges, [("a", "c")])
        self.assertEqual(third["actor"], {"id": 7, "login": "someone"})

    def test_the_earliest_success_read_waits_for_a_full_run(self) -> None:
        # Its predecessor lies past the newest page: written later with what it shipped, never without it.
        runs = [run(3, "success", "c"), run(1, "success", "a")]
        objects = age.deploy_objects(runs, self.compare, complete=False)
        self.assertNotIn("deploy/9001-1.json", objects)
        self.assertEqual(objects["deploy/9003-1.json"]["shipped"], [5, 6])


class MainTest(unittest.TestCase):
    def test_only_what_the_bucket_lacks_is_written(self) -> None:
        pulls = [{"number": 5, "title": "x", "user": {"id": 1, "login": "a"}, "merged_at": "2026-12-01T00:00:00Z",
                  "merged_by": {"id": 2, "login": "b"}, "merge_commit_sha": "c", "base": {"ref": "main"},
                  "html_url": "https://example.invalid/5"},
                 {"number": 6, "title": "closed unmerged", "merged_at": None}]
        held = {"github/deploy/9001-1.json", "github/pull_request/4.json"}
        listings = {False: None}

        def items(path, paginate, key=None):
            listings[False] = paginate
            return pulls if "pulls" in path else [run(1, "success", "a")]

        written = []
        with tempfile.TemporaryDirectory() as scratch, \
                mock.patch.object(age, "existing", return_value=held), \
                mock.patch.object(age, "gh_items", side_effect=items), \
                mock.patch.object(age, "put", side_effect=lambda bucket, key, body, path: written.append(key) or True):
            self.assertEqual(age.main(["--repository", "o/r", "--scratch", scratch]), 0)
        # A deploy object is held, so this is not the first run: only the newest page is read.
        self.assertFalse(listings[False])
        self.assertEqual(written, ["github/pull_request/5.json"])


if __name__ == "__main__":
    unittest.main()
