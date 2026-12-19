"""Prod Lakekeeper at launch: one Lakekeeper task, one OpenFGA task (owner 2026-12-02) and a Single-AZ instance
(owner 2026-11-27), unchanged at launch (owner 2026-12-19: one copy of everything); scaling adds a task under load.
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


def value(document: dict, path: str):
    for part in path.split("."):
        document = document[part]
    return document


class OneCopyAtLaunch(unittest.TestCase):
    def test_one_task_each_and_a_single_az_instance_with_no_launch_checklist(self) -> None:
        prod = contract()
        self.assertEqual((prod["catalog"]["scaling"]["min_tasks"], prod["authz"]["scaling"]["min_tasks"]), (1, 1))
        self.assertFalse(prod["databases"]["instance"]["multi_az"])
        self.assertNotIn("at_launch", prod)

    def test_a_rolling_deploy_at_max_tasks_fits_each_login_s_connection_limit(self) -> None:
        # A deploy doubles the running tasks (maximum 200 %); the migrate task takes the rest of the login's limit.
        prod = contract()
        pools = {"catalog": 2 * (2 + 2), "authz": 16}
        migrate = {"catalog": 8, "authz": 6}
        for service, per_task in pools.items():
            limit = prod["databases"][service]["connection_limit"]
            self.assertLessEqual(2 * prod[service]["scaling"]["max_tasks"] * per_task + migrate[service], limit, service)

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
            self.assertEqual(set(scaling), {"min_tasks", "max_tasks"}, service)
            self.assertLess(scaling["min_tasks"], scaling["max_tasks"], service)
        text = (STACK / "autoscaling.tf").read_text(encoding="utf-8")
        for needed in ("(aws_ecs_service.catalog.name) = local.catalog.scaling",
                       "(aws_ecs_service.authz.name)   = local.authz.scaling",
                       "min_capacity       = each.value.min_tasks", "max_capacity       = each.value.max_tasks",
                       'policy_type        = "TargetTrackingScaling"', "target_value       = lookup(each.value, \"cpu_target_percent\", local.platform.scaling.cpu_target_percent)",
                       "local.platform.scaling.scale_out_cooldown_seconds",
                       "local.platform.scaling.scale_in_cooldown_seconds", '"ECSServiceAverageCPUUtilization"'):
            self.assertIn(needed, text)


if __name__ == "__main__":
    unittest.main()
