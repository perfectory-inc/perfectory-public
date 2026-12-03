#!/usr/bin/env python3
"""The open security alerts on main reach the CI alarm as counts by source and severity (W123o)."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import os
import pathlib
import unittest
from unittest import mock

spec = importlib.util.spec_from_file_location("security_alerts", pathlib.Path(__file__).with_name("security_alerts.py"))
sa = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sa)

REPO = "example-org/example-repo"


def dependabot_alert(severity: str) -> dict:
    return {"security_advisory": {"severity": severity}}


def scanning_alert(security: str | None, severity: str = "error") -> dict:
    return {"rule": {"security_severity_level": security, "severity": severity}}


def run(run_id: int, created: str) -> dict:
    return {"id": run_id, "created_at": created}


class FakeGitHub:
    """Answers by path; a path it does not know is GitHub unreadable."""

    def __init__(self, dependabot=(), scanning=(), schedule=(), dispatch=(), jobs=None, notes=None) -> None:
        self.answers = {
            f"repos/{REPO}/dependabot/alerts?state=open&per_page=100": list(dependabot),
            f"repos/{REPO}/code-scanning/alerts?state=open&ref=refs/heads/main&per_page=100": list(scanning),
        }
        for event, runs in (("schedule", schedule), ("workflow_dispatch", dispatch)):
            self.answers[f"repos/{REPO}/actions/workflows/dependency-advisories.yml/runs"
                         f"?branch=main&event={event}&status=completed&per_page=3"] = {"workflow_runs": list(runs)}
        for run_id, conclusion in (jobs or {}).items():
            self.answers[f"repos/{REPO}/actions/runs/{run_id}/jobs?per_page=100"] = {"jobs": [
                {"id": run_id * 10, "name": "Cargo advisories", "conclusion": conclusion},
                {"id": run_id * 10 + 1, "name": "OSV scan of main (code scanning)", "conclusion": "success"}]}
        for run_id, messages in (notes or {}).items():
            self.answers[f"repos/{REPO}/check-runs/{run_id * 10}/annotations?per_page=100"] = [
                {"annotation_level": "failure", "title": "advisory", "message": message} for message in messages
            ] + [{"annotation_level": "failure", "title": None, "message": "Process completed with exit code 1."}]

    def __call__(self, path: str, paginate: bool = False) -> object:
        if path not in self.answers:
            raise sa.Unreadable(f"gh api {path}: HTTP 502")
        return self.answers[path]


def verdict(github: FakeGitHub) -> tuple[int, list[str]]:
    out = io.StringIO()
    with mock.patch.dict(os.environ, {"GITHUB_REPOSITORY": REPO}), contextlib.redirect_stdout(out), \
            contextlib.redirect_stderr(io.StringIO()):
        code = sa.main(github)
    return code, [line for line in out.getvalue().splitlines() if line.startswith("::error")]


class SecurityAlertsTest(unittest.TestCase):
    def test_nothing_open_is_green(self) -> None:
        self.assertEqual(verdict(FakeGitHub(schedule=[run(1, "2026-12-04T00:00:00Z")], jobs={1: "success"})), (0, []))

    def test_open_alerts_are_counted_by_source_and_severity_in_severity_order(self) -> None:
        github = FakeGitHub(
            dependabot=[dependabot_alert("medium"), dependabot_alert("high"), dependabot_alert("high")],
            scanning=[scanning_alert("high"), scanning_alert(None, "warning"), scanning_alert("critical")],
            schedule=[run(1, "2026-12-04T00:00:00Z")], jobs={1: "success"})
        self.assertEqual(verdict(github), (1, [
            "::error title=security-alert-count::2",
            "::error title=security-alert::dependabot: high 2, medium 1",
            "::error title=security-alert::code-scanning: critical 1, high 1, warning 1",
        ]))

    def test_the_cargo_check_names_its_advisories_from_mains_newest_whole_tree_run(self) -> None:
        # The manual run is newer than the nightly; a run's own annotations already name the advisories.
        github = FakeGitHub(schedule=[run(1, "2026-12-03T21:41:00Z")], dispatch=[run(2, "2026-12-04T01:00:00Z")],
                            jobs={1: "success", 2: "failure"},
                            notes={2: ["RUSTSEC-2099-0002 cargo:b", "RUSTSEC-2099-0001 cargo:a"]})
        self.assertEqual(verdict(github), (1, [
            "::error title=security-alert-count::1",
            "::error title=security-alert::cargo-advisories: 2 (RUSTSEC-2099-0001 cargo:a, RUSTSEC-2099-0002 cargo:b)",
        ]))

    def test_a_cargo_run_that_failed_before_the_check_spoke_leaves_the_one_before(self) -> None:
        github = FakeGitHub(schedule=[run(1, "2026-12-03T21:41:00Z"), run(2, "2026-12-04T21:41:00Z")],
                            jobs={1: "success", 2: "failure"}, notes={2: []})
        self.assertEqual(verdict(github), (0, []))

    def test_a_cargo_check_silent_for_every_run_read_is_a_finding(self) -> None:
        runs = [run(n, f"2026-12-0{n}T21:41:00Z") for n in (1, 2, 3)]
        github = FakeGitHub(schedule=runs, jobs={1: "cancelled", 2: "failure", 3: "skipped"}, notes={2: []})
        code, lines = verdict(github)
        self.assertEqual(code, 1)
        self.assertIn("cargo-advisories: no verdict in main's last 3 nightly or manual runs", lines[1])

    def test_github_unreadable_fails_without_a_count_so_the_verdict_before_stands(self) -> None:
        github = FakeGitHub(dependabot=[dependabot_alert("high")], schedule=[run(1, "2026-12-04T00:00:00Z")],
                            jobs={1: "success"})
        del github.answers[f"repos/{REPO}/code-scanning/alerts?state=open&ref=refs/heads/main&per_page=100"]
        self.assertEqual(verdict(github), (1, []))

    def test_an_item_is_one_annotation_line(self) -> None:
        self.assertEqual(sa.escape("a%b\nc"), "a%25b%0Ac")


class CiAlertShapeTest(unittest.TestCase):
    def test_ci_alert_reads_these_annotations_as_the_verdict(self) -> None:
        alert_spec = importlib.util.spec_from_file_location("ci_alert", pathlib.Path(__file__).with_name("ci_alert.py"))
        ca = importlib.util.module_from_spec(alert_spec)
        alert_spec.loader.exec_module(ca)
        notes = [{"annotation_level": "failure", "title": sa.COUNT_TITLE, "message": "1"},
                 {"annotation_level": "failure", "title": sa.ITEM_TITLE, "message": "dependabot: high 1"}]
        self.assertEqual(ca.findings(notes, sa.COUNT_TITLE, sa.ITEM_TITLE), frozenset({"dependabot: high 1"}))


if __name__ == "__main__":
    unittest.main()
