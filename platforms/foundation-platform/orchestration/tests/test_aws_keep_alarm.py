"""The pipeline marks the snapshots it deletes as the alarm of what cannot be taken back leaves them out (infra/aws/tests
says the rest of it), and the catalog's database carries the tag the fixed layer holds it by (infra/aws-ci-root keep.tf);
the platform's is infra/aws-base/tests'."""

from __future__ import annotations

import json
import unittest

import aws_stack
from aws_stack import body

LAKEKEEPER = aws_stack.STACK.parent / "aws-lakekeeper"


class WhatCannotBeTakenBackIsTold(unittest.TestCase):
    def test_the_snapshots_the_pipeline_deletes_carry_the_mark_the_rule_leaves_out(self) -> None:
        script = (aws_stack.STACK.parents[3] / "scripts/deploy/aws-stack.py").read_text(encoding="utf-8")
        self.assertIn('SNAPSHOT_MARK = "-pre-apply-"', script)

    def test_the_catalog_s_database_carries_the_keep_tag_and_so_do_its_snapshots(self) -> None:
        instance = body("aws_db_instance.catalog", LAKEKEEPER)
        self.assertIn("local.platform.ci.root.keep_tag", json.dumps(instance["tags"]))
        self.assertIs(instance["copy_tags_to_snapshot"], True)


if __name__ == "__main__":
    unittest.main()
