"""Prod Lakekeeper runs one catalog task, one OpenFGA task and a Single-AZ instance, at launch too (owner 2026-12-23).

A deploy of one task starts the new task before it stops the old (minimum healthy 100 %, maximum 200 %), so a deploy
leaves no gap.
"""

from __future__ import annotations

import json
import pathlib
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
CONTRACT = PLATFORM / "config" / "lakekeeper-prod.contract.json"
STACK = PLATFORM / "infra" / "aws-lakekeeper"


def contract() -> dict:
    return json.loads(CONTRACT.read_text(encoding="utf-8"))


class OneOfEach(unittest.TestCase):
    def test_one_task_each_and_a_single_az_instance(self) -> None:
        prod = contract()
        self.assertEqual((prod["catalog"]["desired_count"], prod["authz"]["desired_count"]), (1, 1))
        self.assertFalse(prod["databases"]["instance"]["multi_az"])

    def test_a_deploy_starts_the_new_task_before_it_stops_the_old(self) -> None:
        for name, service in (("catalog.tf", "catalog"), ("authz.tf", "authz")):
            text = (STACK / name).read_text(encoding="utf-8")
            block = text[text.index(f'resource "aws_ecs_service" "{service}"'):]
            block = block[:block.index("\n}\n")]
            self.assertRegex(block, rf"desired_count\s*=\s*local\.{service}\.desired_count")
            self.assertRegex(block, r"deployment_minimum_healthy_percent\s*=\s*100\b")
            self.assertRegex(block, r"deployment_maximum_percent\s*=\s*200\b")


if __name__ == "__main__":
    unittest.main()
