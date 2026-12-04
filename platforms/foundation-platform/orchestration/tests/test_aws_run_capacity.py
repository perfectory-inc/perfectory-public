"""Every run task, and every task a run starts, runs on the contract's run capacity (aws-platform.contract.json
ecs.run_capacity_provider_strategy; W128, owner 2026-12-04: Fargate Spot), and the always-on services on demand.

The class this closes: a task placed on on-demand Fargate by a launch type no one chose. dagster-aws 0.29.27's
get_task_kwargs_from_current_task copies the launch type of the task it runs in (ecs/tasks.py), so the run launcher
puts every run on the daemon's FARGATE unless its run_task_kwargs name a strategy, and a run's own tasks
(task_lane.py, maintenance.py) on the run's FARGATE unless they are placed by collect_lane.child_task_kwargs. Runs
were 48.7 USD a month on demand (Cost Explorer 2026-11-29 to 12-02).

Read from the stack, the instance and the contract as their parsers read them (aws_stack.py).
"""

import pathlib
import re
import sys
import unittest

import aws_stack
from aws_stack import body

AWS = pathlib.Path(__file__).resolve().parents[1] / "dagster" / "aws"
sys.path.insert(0, str(AWS))
import collect_lane  # noqa: E402

STRATEGY = aws_stack.contract()["ecs"]["run_capacity_provider_strategy"]


class RunCapacityTest(unittest.TestCase):
    def test_the_run_launcher_asks_for_the_contracts_strategy(self):
        launcher = aws_stack.instance()["run_launcher"]["config"]
        self.assertEqual(launcher["run_task_kwargs"]["capacityProviderStrategy"], STRATEGY)
        self.assertNotIn("launchType", launcher["run_task_kwargs"])

    def test_the_cluster_offers_on_demand_and_every_provider_of_the_strategy(self):
        providers = body("aws_ecs_cluster_capacity_providers.platform")["capacity_providers"]
        self.assertIn('"FARGATE"', providers)
        self.assertIn("local.contract.ecs.run_capacity_provider_strategy", providers)
        self.assertTrue(all(each["capacityProvider"] in ("FARGATE", "FARGATE_SPOT") for each in STRATEGY), STRATEGY)
        self.assertNotIn("default_capacity_provider_strategy", body("aws_ecs_cluster_capacity_providers.platform"))

    def test_the_always_on_services_stay_on_demand(self):
        services = [address for address, _ in aws_stack.blocks() if address.startswith("aws_ecs_service.")]
        self.assertTrue(services)
        for address in services:
            self.assertEqual(body(address).get("launch_type"), "FARGATE", address)

    def test_a_task_a_run_starts_takes_the_strategy_in_place_of_the_copied_launch_type(self):
        copied = {"cluster": "c", "launchType": "FARGATE",
                  "networkConfiguration": {"awsvpcConfiguration": {"subnets": ["s"], "assignPublicIp": "DISABLED"}}}
        placed = collect_lane.on_run_capacity(aws_stack.contract(), copied)
        self.assertNotIn("launchType", placed)
        self.assertEqual(placed["capacityProviderStrategy"], STRATEGY)
        self.assertEqual(placed["cluster"], "c")
        self.assertEqual(placed["networkConfiguration"], copied["networkConfiguration"])

    def test_only_child_task_kwargs_copies_the_run_task(self):
        callers = sorted(path.name for path in AWS.glob("*.py")
                         if re.search(r"get_task_kwargs_from_current_task\(", path.read_text(encoding="utf-8")))
        self.assertEqual(callers, ["collect_lane.py"])


if __name__ == "__main__":
    unittest.main()
