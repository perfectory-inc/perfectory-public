#!/usr/bin/env python3
"""scripts/ci/read_only_drift.py: which actions ReadOnlyAccess grants are named (W133)."""

from __future__ import annotations

import io
import json
import sys
import unittest
from contextlib import redirect_stderr, redirect_stdout
from pathlib import Path
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))
import read_only_drift as drift  # noqa: E402

READ_ONLY = json.loads(drift.CONTRACT.read_text(encoding="utf-8"))["ci"]["read_only"]
ACTIONS = {"s3": ["GetObject", "GetObjectVersion", "GetBucketPolicy", "ListBucket"],
           "logs": ["GetLogEvents", "GetLogGroupFields", "GetNewDataRead", "DescribeLogGroups"],
           "ssm": ["GetDocument", "GetParameter", "DescribeDocument"],
           "newsvc": ["GetThingContent", "DescribeThing", "ListThings"]}


def document(*actions: str) -> dict:
    return {"Version": "2012-10-17", "Statement": [{"Effect": "Allow", "Action": list(actions), "Resource": "*"}]}


class WhatIsNamed(unittest.TestCase):
    def test_a_wildcard_is_expanded_through_the_reference(self) -> None:
        self.assertEqual(drift.expand({"s3:Get*", "logs:Describe*"}, ACTIONS),
                         {"s3:GetObject", "s3:GetObjectVersion", "s3:GetBucketPolicy", "logs:DescribeLogGroups"})

    def test_a_new_data_read_under_an_old_wildcard_is_named(self) -> None:
        granted = drift.expand({"s3:Get*", "logs:Get*", "ssm:Get*", "ssm:Describe*"}, ACTIONS)
        self.assertEqual(drift.uncovered(granted | {"logs:GetNewDataRead"}, {**READ_ONLY, "data_read_patterns": READ_ONLY["data_read_patterns"] + ["*:GetNewDataRead"]}),
                         ["logs:GetNewDataRead"])

    def test_what_the_floor_refuses_or_the_review_set_aside_is_not_named(self) -> None:
        granted = drift.expand({"s3:Get*", "logs:Get*", "ssm:Get*"}, ACTIONS)
        self.assertEqual(drift.uncovered(granted, READ_ONLY), [])

    def test_a_new_service_s_content_read_is_named_its_describe_and_list_are_not(self) -> None:
        self.assertEqual(drift.uncovered(drift.expand({"newsvc:*"}, ACTIONS), READ_ONLY), ["newsvc:GetThingContent"])

    def test_a_service_the_reference_lacks_is_judged_by_its_verb(self) -> None:
        self.assertEqual(drift.uncovered(drift.expand({"gone:Get*", "gone:List*", "gone:*"}, ACTIONS), READ_ONLY), ["gone:*", "gone:Get*"])

    def test_iam_matches_case_insensitively(self) -> None:
        self.assertEqual(drift.uncovered({"S3:getobjectversion", "NewSvc:GETOBJECT"}, READ_ONLY), ["NewSvc:GETOBJECT"])

    def test_a_string_action_is_one_entry(self) -> None:
        self.assertEqual(drift.entries({"Statement": [{"Effect": "Allow", "Action": "a:B"}, {"Effect": "Deny", "Action": ["c:D"]}]}), {"a:B"})


class TheVerdict(unittest.TestCase):
    def run_check(self, live: str, granted: dict) -> tuple[int, str]:
        def aws(*args: str) -> object:
            if args[0] == "get-policy":
                return {"Policy": {"DefaultVersionId": live}}
            return {"PolicyVersion": {"Document": granted}}

        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(drift, "aws", aws), mock.patch.object(drift, "reference", lambda services: ACTIONS), \
                redirect_stdout(out), redirect_stderr(err):
            code = drift.check()
        return code, out.getvalue() + err.getvalue()

    def test_nothing_missed_is_green_and_a_new_version_a_notice(self) -> None:
        self.assertEqual(self.run_check(READ_ONLY["version"], document("s3:Get*", "logs:Describe*")), (0, f"read-only-drift: {READ_ONLY['policy']} {READ_ONLY['version']} grants no data read the floor misses\n"))
        code, out = self.run_check("v999", document("s3:Get*"))
        self.assertEqual(code, 0)
        self.assertIn("::notice title=read-only-access-version::", out)

    def test_a_missed_data_read_fails_with_one_annotation_each_and_a_count(self) -> None:
        code, out = self.run_check(READ_ONLY["version"], document("s3:Get*", "newsvc:Get*", "x:GetObject"))
        self.assertEqual(code, 1)
        self.assertEqual([line for line in out.splitlines() if line.startswith(f"::error title={drift.ITEM}::")],
                         [f"::error title={drift.ITEM}::newsvc:GetThingContent", f"::error title={drift.ITEM}::x:GetObject"])
        self.assertIn(f"::error title={drift.COUNT}::", out)

    def test_an_unreadable_policy_or_reference_is_no_verdict(self) -> None:
        def denied(*args: str) -> object:
            raise RuntimeError("aws iam get-policy: AccessDenied")

        def unreachable(services: set[str]) -> dict:
            raise OSError("servicereference: timed out")

        for aws, reference in ((denied, lambda services: ACTIONS), (lambda *args: {"Policy": {"DefaultVersionId": "v1"}, "PolicyVersion": {"Document": document("s3:Get*")}}, unreachable)):
            with mock.patch.object(drift, "aws", aws), mock.patch.object(drift, "reference", reference), \
                    redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()):
                self.assertEqual(drift.check(), 2)
            self.assertNotIn("::error", out.getvalue())


if __name__ == "__main__":
    unittest.main()
