#!/usr/bin/env python3
"""The open security alerts on main reach the CI alarm as counts by source and severity (W123o)."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import os
import pathlib
import unittest
from datetime import datetime, timedelta, timezone
from unittest import mock

spec = importlib.util.spec_from_file_location("security_alerts", pathlib.Path(__file__).with_name("security_alerts.py"))
sa = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sa)

REPO = "example-org/example-repo"


def dependabot_alert(severity: str) -> dict:
    return {"security_advisory": {"severity": severity}}


def scanning_alert(security: str | None, severity: str = "error") -> dict:
    return {"rule": {"security_severity_level": security, "severity": severity}}


class FakeGitHub:
    """Answers by path; a path it does not know is GitHub unreadable."""

    def __init__(self, dependabot=(), scanning=(), scanned_days_ago=1) -> None:
        self.answers = {
            f"repos/{REPO}/dependabot/alerts?state=open&per_page=100": list(dependabot),
            f"repos/{REPO}/code-scanning/alerts?state=open&ref=refs/heads/main&per_page=100": list(scanning),
            f"repos/{REPO}/code-scanning/analyses?ref=refs/heads/main&tool_name=osv-scanner&per_page=1": [
                {"created_at": f"{datetime.now(timezone.utc) - timedelta(days=scanned_days_ago):%Y-%m-%dT%H:%M:%SZ}"}],
        }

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
        self.assertEqual(verdict(FakeGitHub()), (0, []))

    def test_open_alerts_are_counted_by_source_and_severity_in_severity_order(self) -> None:
        github = FakeGitHub(
            dependabot=[dependabot_alert("medium"), dependabot_alert("high"), dependabot_alert("high")],
            scanning=[scanning_alert("high"), scanning_alert(None, "warning"), scanning_alert("critical")])
        self.assertEqual(verdict(github), (1, [
            "::error title=security-alert-count::2",
            "::error title=security-alert::dependabot: high 2, medium 1",
            "::error title=security-alert::code-scanning: critical 1, high 1, warning 1",
        ]))

    def test_an_osv_scan_that_stopped_is_a_finding(self) -> None:
        self.assertEqual(verdict(FakeGitHub(scanned_days_ago=4)), (1, [
            "::error title=security-alert-count::1",
            "::error title=security-alert::osv-scan: no scan of main in 3 days (dependency-advisories.yml)",
        ]))

    def test_github_unreadable_fails_without_a_count_so_the_verdict_before_stands(self) -> None:
        github = FakeGitHub(dependabot=[dependabot_alert("high")])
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
