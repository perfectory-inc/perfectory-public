#!/usr/bin/env python3
"""A CI-health verdict reaches Slack once per change, never once per run (W123)."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import os
import pathlib
import tempfile
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location("ci_alert", pathlib.Path(__file__).with_name("ci_alert.py"))
ca = importlib.util.module_from_spec(spec)
spec.loader.exec_module(ca)

COUNT, ITEM = "main-red-count", "main-red"


def failure(title: str, message: str) -> dict:
    return {"annotation_level": "failure", "title": title, "message": message}


class FindingsTest(unittest.TestCase):
    def test_a_failed_job_with_its_count_is_red_with_its_items(self) -> None:
        got = ca.findings([failure(COUNT, "2"), failure(ITEM, "a"), failure(ITEM, "b")], COUNT, ITEM)
        self.assertEqual(got, frozenset({"a", "b"}))

    def test_a_failed_job_without_the_annotations_has_no_verdict(self) -> None:
        # GitHub unreadable or a lost runner: not a verdict on main (the old relay kept the one before).
        self.assertIsNone(ca.findings([failure("Process completed with exit code 1.", "")], COUNT, ITEM))

    def test_warnings_are_not_findings(self) -> None:
        warning = {"annotation_level": "warning", "title": ITEM, "message": "could not read"}
        self.assertIsNone(ca.findings([warning], COUNT, ITEM))


class GhApiTest(unittest.TestCase):
    """W123o: on 2026-12-04 one run's jobs answered 502 about every other time, and each cost an hour's verdict."""

    @staticmethod
    def answers(*results: tuple[int, str, str]):
        calls = iter(results)
        return lambda *a, **k: mock.Mock(returncode=(r := next(calls))[0], stdout=r[1], stderr=r[2])

    def test_a_server_error_is_asked_again_after_a_wait(self) -> None:
        waits = []
        run = self.answers((1, "", "gh: Server Error (HTTP 502)"), (0, "[1]", ""))
        with mock.patch.object(ca.subprocess, "run", run):
            self.assertEqual(ca.gh_api("repos/o/r/actions/runs/1/jobs", wait=waits.append), "[1]")
        self.assertEqual(waits, [2])

    def test_the_last_server_error_and_any_other_error_raise(self) -> None:
        server = [(1, "", "gh: Server Error (HTTP 502)")] * 3
        with mock.patch.object(ca.subprocess, "run", self.answers(*server)):
            with self.assertRaisesRegex(RuntimeError, "HTTP 502"):
                ca.gh_api("repos/o/r", wait=lambda _s: None)
        with mock.patch.object(ca.subprocess, "run", self.answers((1, "", "gh: Not Found (HTTP 404)"))):
            with self.assertRaisesRegex(RuntimeError, "HTTP 404"):
                ca.gh_api("repos/o/r", wait=lambda _s: self.fail("a 404 is not asked again"))


class DecideTest(unittest.TestCase):
    def decide(self, now: frozenset[str] | None, before: frozenset[str] | None) -> dict[str, str]:
        with tempfile.TemporaryDirectory() as directory:
            output = pathlib.Path(directory) / "out"
            env = {"GITHUB_REPOSITORY": "o/r", "GITHUB_RUN_ID": "7", "GITHUB_OUTPUT": str(output)}
            with mock.patch.dict(os.environ, env), \
                    mock.patch.object(ca, "job_verdict", return_value=now), \
                    mock.patch.object(ca, "previous_verdict", return_value=before), \
                    contextlib.redirect_stdout(io.StringIO()):
                ca.main(["decide", "--workflow", "main-health.yml", "--job", "Main health",
                         "--count-title", COUNT, "--item-title", ITEM])
            text = output.read_text(encoding="utf-8")
        return {"changed": text.split("changed=", 1)[1].split("\n", 1)[0], "text": text}

    def test_the_same_red_twice_is_not_news(self) -> None:
        self.assertEqual(self.decide(frozenset({"a"}), frozenset({"a"}))["changed"], "false")

    def test_green_to_red_alerts_and_names_the_finding(self) -> None:
        got = self.decide(frozenset({"a"}), frozenset())
        self.assertEqual(got["changed"], "true")
        self.assertIn("- new: a", got["text"])

    def test_a_new_finding_while_red_alerts(self) -> None:
        got = self.decide(frozenset({"a", "b"}), frozenset({"a"}))
        self.assertEqual(got["changed"], "true")
        self.assertIn("- new: b", got["text"])

    def test_new_blame_on_the_same_finding_is_not_news(self) -> None:
        plain = '{"workflow": "w", "job": "j"}'
        blamed = '{"workflow": "w", "job": "j", "blame": {"culprit": "abc"}}'
        self.assertEqual(self.decide(frozenset({blamed}), frozenset({plain}))["changed"], "false")
        got = self.decide(frozenset({blamed}), frozenset())
        self.assertEqual(got["changed"], "true")
        self.assertIn('"culprit": "abc"', got["text"])

    def test_red_to_green_says_so(self) -> None:
        got = self.decide(frozenset(), frozenset({"a"}))
        self.assertEqual(got["changed"], "true")
        self.assertIn("green again", got["text"])

    def test_no_verdict_now_says_nothing(self) -> None:
        self.assertEqual(self.decide(None, frozenset({"a"}))["changed"], "false")

    def test_green_with_no_earlier_verdict_says_nothing(self) -> None:
        self.assertEqual(self.decide(frozenset(), None)["changed"], "false")


class HeardTest(unittest.TestCase):
    """W123n: run 47215116513 turned green after red, but its alert job was skipped (a failed ancestor job), and the
    next run compared with it: the change would never have reached #alerts. The verdict to compare with is the last
    one #alerts heard."""

    def previous(self, runs: list[tuple[int, frozenset[str] | None, str | None]]) -> frozenset[str] | None:
        """`runs`, newest first: (id, verdict, the alert job's conclusion or None when the run had no alert job)."""

        table = {run_id: (verdict, alert) for run_id, verdict, alert in runs}

        def jobs(repo: str, run_id: int) -> list[dict]:
            alert = table[run_id][1]
            return [] if alert is None else [{"name": ca.ALERT_JOB, "conclusion": alert}]

        def verdict(repo, run_id, job, count_title, item_title, jobs=None):
            return table[run_id][0]

        listing = {"workflow_runs": [{"id": run_id} for run_id, _, _ in [(9, None, None), *runs]]}
        with mock.patch.object(ca, "gh_json", return_value=listing), mock.patch.object(ca, "run_jobs", jobs),                 mock.patch.object(ca, "job_verdict", verdict):
            return ca.previous_verdict("o/r", "dependency-advisories.yml", "Drift", COUNT, ITEM, 9)

    def test_a_change_whose_alert_was_skipped_is_compared_with_what_was_heard(self) -> None:
        red = frozenset({"has_issues"})
        self.assertEqual(self.previous([(8, frozenset(), "skipped"), (7, red, "skipped"), (6, red, None)]), red)

    def test_a_published_verdict_is_the_one_heard(self) -> None:
        self.assertEqual(self.previous([(8, frozenset(), "success"), (7, frozenset({"a"}), None)]), frozenset())

    def test_runs_without_a_verdict_are_passed_over_past_the_lookback(self) -> None:
        """ADR-0661 덧붙임 2026-12-18: main-health's runs after a gating run that did not fail watch nothing."""
        quiet = [(100 - n, None, None) for n in range(ca.LOOKBACK + 5)]
        self.assertEqual(self.previous([*quiet, (7, frozenset({"a"}), "success")]), frozenset({"a"}))

    def test_with_none_heard_in_the_lookback_the_newest_verdict_counts(self) -> None:
        self.assertEqual(self.previous([(8, None, "skipped"), (7, frozenset({"a"}), "skipped"),
                                        (6, frozenset(), "skipped")]), frozenset({"a"}))


if __name__ == "__main__":
    unittest.main()
