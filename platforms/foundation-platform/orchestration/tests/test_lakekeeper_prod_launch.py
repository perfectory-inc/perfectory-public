"""Prod Lakekeeper's launch checklist is its contract's `at_launch` (root ADR-0624 §8, 2026-12-02 W120 note).

Until launch one Lakekeeper task, one OpenFGA task (owner 2026-12-02) and a Single-AZ instance (owner 2026-11-27);
at launch the values `at_launch` names, in one PR. Each named value must exist and still differ from the current
one, so the list is the list of what launch still changes. A deploy of one task starts the new task before it
stops the old (minimum healthy 100 %, maximum 200 %), so a deploy leaves no gap.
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


def value(document: dict, path: str):
    for part in path.split("."):
        document = document[part]
    return document


class TheLaunchChecklist(unittest.TestCase):
    def test_until_launch_one_task_each_and_a_single_az_instance(self) -> None:
        prod = contract()
        self.assertEqual((prod["catalog"]["desired_count"], prod["authz"]["desired_count"]), (1, 1))
        self.assertFalse(prod["databases"]["instance"]["multi_az"])

    def test_every_launch_value_exists_and_is_not_the_current_one(self) -> None:
        prod = contract()
        launch = {path: wanted for path, wanted in prod["at_launch"].items() if path != "reason"}
        self.assertEqual(launch, {"catalog.desired_count": 2, "authz.desired_count": 2, "authz.cpu": 512, "authz.memory": 1024,
                                  "databases.instance.multi_az": True})
        for path, wanted in launch.items():
            self.assertNotEqual(value(prod, path), wanted, f"{path} is already its launch value: take it out of at_launch")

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
