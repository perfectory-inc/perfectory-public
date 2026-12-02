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

    def test_red_to_green_says_so(self) -> None:
        got = self.decide(frozenset(), frozenset({"a"}))
        self.assertEqual(got["changed"], "true")
        self.assertIn("green again", got["text"])

    def test_no_verdict_now_says_nothing(self) -> None:
        self.assertEqual(self.decide(None, frozenset({"a"}))["changed"], "false")

    def test_green_with_no_earlier_verdict_says_nothing(self) -> None:
        self.assertEqual(self.decide(frozenset(), None)["changed"], "false")


if __name__ == "__main__":
    unittest.main()
