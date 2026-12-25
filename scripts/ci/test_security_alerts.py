#!/usr/bin/env python3
"""The open security alerts on main reach the CI alarm as counts by source and severity (W123o)."""

from __future__ import annotations

import contextlib
import importlib.util
import io
import json
import os
import pathlib
import unittest
from datetime import datetime, timedelta, timezone
from unittest import mock

spec = importlib.util.spec_from_file_location("security_alerts", pathlib.Path(__file__).with_name("security_alerts.py"))
sa = importlib.util.module_from_spec(spec)
spec.loader.exec_module(sa)

REPO = "example-org/example-repo"
# No security release of our own Node major, unless a test says otherwise.
NO_NODE_FIX = [{"version": "v999.0.0", "security": True}]


def project(name: str) -> str:
    return f"repos/{name}/security-advisories?state=published&per_page=100"


def published(severity: str, *ranges: str | None) -> dict:
    return {"severity": severity, "vulnerabilities": [{"vulnerable_version_range": text} for text in ranges]}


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
        self.answers |= {project(name): [] for name in sa.IMAGE_PROJECTS.values()}

    def __call__(self, path: str, paginate: bool = False) -> object:
        if path not in self.answers:
            raise sa.Unreadable(f"gh api {path}: HTTP 502")
        return self.answers[path]


def verdict(github: FakeGitHub) -> tuple[int, list[str]]:
    out = io.StringIO()
    with mock.patch.dict(os.environ, {"GITHUB_REPOSITORY": REPO}), contextlib.redirect_stdout(out), \
            contextlib.redirect_stderr(io.StringIO()), \
            mock.patch.dict(sa.SOURCES, {"images": lambda repo, api: sa.images(repo, api, lambda: NO_NODE_FIX)}):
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

    def test_a_deployed_images_own_advisories_are_counted_against_the_pinned_version(self) -> None:
        contract = {"manifest_exact_pins": {"node": "24.22.3"},
                    "container_images": {f"{name}:v1.2.3": "" for name in sa.IMAGE_PROJECTS}
                    | {"ghcr.io/zitadel/zitadel:v0.9.0": ""}}
        github = FakeGitHub()
        github.answers[project("zitadel/zitadel")] = [
            published("critical", ">= 1.0.0, <= 1.2.3"), published("high", ">= 0.1.0, < 0.9.1", "< v1.2.3"),
            published("medium", "< 1.0.0 || >= 1.2.0, < 1.3.0")]
        releases = [{"version": "v24.24.0", "security": True}, {"version": "v24.25.0", "security": False},
                    {"version": "v24.22.1", "security": True}, {"version": "v26.1.0", "security": True}]
        with mock.patch.object(sa, "CONTRACT", mock.Mock(read_text=lambda encoding: json.dumps(contract))):
            self.assertEqual(sa.images(REPO, github, lambda: releases),
                             "zitadel critical 1, medium 1; node security release v24.24.0")
            self.assertIsNone(sa.images(REPO, FakeGitHub(), lambda: []))

    def test_a_range_is_read_in_every_way_the_projects_write_it(self) -> None:
        for text, inside, outside in (
                (">= 1.0.0, < 1.2.3", "v1.2.2", "v1.2.3"), (">=v1.8.0 <=v1.13.1", "1.13.1", "1.13.2"),
                ("3.0.0 - 3.4.15", "3.4.15", "3.4.16"), ("2.53.0-2.53.8, 2.57.0, 2.58.0", "2.57.0", "2.54.0"),
                ("<=2.71.19 , 3.0.0 - 3.4.10", "3.1.0", "2.72.0"), ("<2.71.6, <2.70.8", "2.71.5", "2.71.6"),
                ("4.0.0-rc.1 - 4.6.2", "4.0.0", "4.6.3"), ("<= 4.0.0-rc.3", "3.9.0", "4.0.1"),
                ("<= openfga-0.2.58", "0.2.58", "0.2.59"), ("<= 4.0", "4.0.0", "4.0.1"), ("> 1.2", "1.2.1", "1.2.0"),
                ("< 1.0.0 || >= 1.2.0, < 1.3.0", "1.2.0", "1.1.0"), (">= 2.0.0, 1.5.0", "2.1.0", "1.6.0"),
                ("< 2.41.6, <2.39.9, >=2.39.0", "2.41.5", "4.23.2"), ("<= 2.71.19, >= 3.0.0", "4.0.0", "2.72.0"),
                (">= 4.0.0 || < 1.0.0", "4.1.0", "1.5.0")):
            with self.subTest(text):
                self.assertTrue(sa.affected(inside, text))
                self.assertFalse(sa.affected(outside, text))

    def test_what_cannot_be_read_counts(self) -> None:
        for text in (None, "", "all versions", "< 1.0.0 and forks", "2.x", ">= 1.0.0, unknown"):
            with self.subTest(text):
                self.assertTrue(sa.affected("v3.0.0", text))
        github = FakeGitHub()
        github.answers[project("openfga/openfga")] = [published("high")]
        self.assertEqual(sa.images(REPO, github, lambda: []), "openfga high 1")

    def test_images_unreadable_is_a_finding_and_hides_no_other(self) -> None:
        github = FakeGitHub(dependabot=[dependabot_alert("high")])
        del github.answers[project("openfga/openfga")]
        self.assertEqual(verdict(github), (1, [
            "::error title=security-alert-count::2", "::error title=security-alert::dependabot: high 1",
            "::error title=security-alert::images: unreadable"]))

    def test_every_project_has_a_pinned_image(self) -> None:
        self.assertIsNone(sa.images(REPO, FakeGitHub(), lambda: []))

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
