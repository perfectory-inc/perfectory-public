#!/usr/bin/env python3
"""scripts/ci/read_only_drift.py: which entries a new ReadOnlyAccess adds are named (W133)."""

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


def document(*actions: str) -> dict:
    return {"Version": "2012-10-17", "Statement": [{"Effect": "Allow", "Action": list(actions), "Resource": "*"}]}


class WhatIsNamed(unittest.TestCase):
    def test_an_exact_data_read_the_floor_misses_is_named(self) -> None:
        self.assertEqual(drift.uncovered({"newsvc:GetObject", "newsvc:DescribeThing"}, READ_ONLY), ["newsvc:GetObject"])

    def test_an_exact_data_read_the_floor_refuses_is_not(self) -> None:
        self.assertEqual(drift.uncovered({"s3:GetObject", "secretsmanager:GetSecretValue", "ssm:GetParameters"}, READ_ONLY), [])

    def test_a_new_service_s_get_wildcard_is_named_its_describe_and_list_are_not(self) -> None:
        added = {"newsvc:Get*", "newsvc:Describe*", "newsvc:List*", "newsvc:BatchGet*", "other:*"}
        self.assertEqual(drift.uncovered(added, READ_ONLY), ["newsvc:BatchGet*", "newsvc:Get*", "other:*"])

    def test_iam_matches_case_insensitively(self) -> None:
        self.assertEqual(drift.uncovered({"S3:getobject", "NewSvc:GETOBJECT"}, READ_ONLY), ["NewSvc:GETOBJECT"])

    def test_a_string_action_is_one_entry(self) -> None:
        self.assertEqual(drift.entries({"Statement": [{"Effect": "Allow", "Action": "a:B"}, {"Effect": "Deny", "Action": ["c:D"]}]}), {"a:B"})


class TheVerdict(unittest.TestCase):
    def run_check(self, answers: dict) -> tuple[int, str]:
        def aws(*args: str) -> object:
            if args[0] == "get-policy":
                return {"Policy": {"DefaultVersionId": answers["live"]}}
            return {"PolicyVersion": {"Document": answers[args[-1]]}}

        out, err = io.StringIO(), io.StringIO()
        with mock.patch.object(drift, "aws", aws), redirect_stdout(out), redirect_stderr(err):
            code = drift.check()
        return code, out.getvalue() + err.getvalue()

    def test_the_same_version_is_green(self) -> None:
        self.assertEqual(self.run_check({"live": READ_ONLY["version"]})[0], 0)

    def test_a_new_version_without_a_missed_data_read_is_a_notice(self) -> None:
        code, out = self.run_check({"live": "v999", "v999": document("a:Describe*", "b:List*"), READ_ONLY["version"]: document("a:Describe*")})
        self.assertEqual(code, 0)
        self.assertIn("::notice title=read-only-access-version::", out)

    def test_a_missed_data_read_fails_with_one_annotation_each_and_a_count(self) -> None:
        code, out = self.run_check({"live": "v999", "v999": document("a:Describe*", "newsvc:Get*", "x:GetObject"),
                                    READ_ONLY["version"]: document("a:Describe*")})
        self.assertEqual(code, 1)
        self.assertEqual([line for line in out.splitlines() if line.startswith(f"::error title={drift.ITEM}::")],
                         [f"::error title={drift.ITEM}::newsvc:Get*", f"::error title={drift.ITEM}::x:GetObject"])
        self.assertIn(f"::error title={drift.COUNT}::", out)

    def test_an_unreadable_policy_is_no_verdict(self) -> None:
        def aws(*args: str) -> object:
            raise RuntimeError("aws iam get-policy: AccessDenied")

        with mock.patch.object(drift, "aws", aws), redirect_stdout(io.StringIO()) as out, redirect_stderr(io.StringIO()):
            self.assertEqual(drift.check(), 2)
        self.assertNotIn("::error", out.getvalue())


if __name__ == "__main__":
    unittest.main()
