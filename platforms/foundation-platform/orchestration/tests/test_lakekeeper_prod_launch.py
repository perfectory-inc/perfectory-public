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
        self.assertEqual((prod["catalog"]["scaling"]["min_tasks"], prod["authz"]["scaling"]["min_tasks"]), (1, 1))
        self.assertFalse(prod["databases"]["instance"]["multi_az"])

    def test_every_launch_value_exists_and_is_not_the_current_one(self) -> None:
        prod = contract()
        launch = {path: wanted for path, wanted in prod["at_launch"].items() if path != "reason"}
        self.assertEqual(launch, {"catalog.scaling.min_tasks": 2, "authz.scaling.min_tasks": 2, "authz.cpu": 512, "authz.memory": 1024,
                                  "databases.instance.multi_az": True})
        for path, wanted in launch.items():
            self.assertNotEqual(value(prod, path), wanted, f"{path} is already its launch value: take it out of at_launch")

    def test_a_deploy_starts_the_new_task_before_it_stops_the_old(self) -> None:
        for name, service in (("catalog.tf", "catalog"), ("authz.tf", "authz")):
            text = (STACK / name).read_text(encoding="utf-8")
            block = text[text.index(f'resource "aws_ecs_service" "{service}"'):]
            block = block[:block.index("\n}\n")]
            self.assertRegex(block, rf"desired_count\s*=\s*local\.{service}\.scaling\.min_tasks")
            self.assertRegex(block, r"ignore_changes\s*=\s*\[desired_count\]")
            self.assertRegex(block, r"deployment_minimum_healthy_percent\s*=\s*100\b")
            self.assertRegex(block, r"deployment_maximum_percent\s*=\s*200\b")

    def test_both_services_scale_on_cpu_within_their_bounds_at_the_platform_cooldowns(self) -> None:
        # Coordinator 2026-12-19: the platform's target tracking (infra/aws autoscaling.tf), the same contract shape.
        prod = contract()
        for service in ("catalog", "authz"):
            scaling = prod[service]["scaling"]
            self.assertEqual(set(scaling), {"min_tasks", "max_tasks", "cpu_target_percent"}, service)
            self.assertLess(scaling["min_tasks"], scaling["max_tasks"], service)
            self.assertLessEqual(prod["at_launch"][f"{service}.scaling.min_tasks"], scaling["max_tasks"], service)
        text = (STACK / "autoscaling.tf").read_text(encoding="utf-8")
        for needed in ("(aws_ecs_service.catalog.name) = local.catalog.scaling",
                       "(aws_ecs_service.authz.name)   = local.authz.scaling",
                       "min_capacity       = each.value.min_tasks", "max_capacity       = each.value.max_tasks",
                       'policy_type        = "TargetTrackingScaling"', "target_value       = each.value.cpu_target_percent",
                       "local.platform.scaling.scale_out_cooldown_seconds",
                       "local.platform.scaling.scale_in_cooldown_seconds", '"ECSServiceAverageCPUUtilization"'):
            self.assertIn(needed, text)


if __name__ == "__main__":
    unittest.main()
