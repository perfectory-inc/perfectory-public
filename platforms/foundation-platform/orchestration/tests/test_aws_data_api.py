"""The data API's task: a land's answer goes out while the search engine is down, and a start waits for no more than it
needs (contract data_api, infra/aws data-api.tf)."""

from __future__ import annotations

import re
import unittest

import aws_stack
from aws_stack import body

DATA_API = aws_stack.contract()["data_api"]


def containers() -> dict[str, str]:
    """Each container's definition as written, its runs of spaces made one."""
    text = re.sub(r" +", " ", body("aws_ecs_task_definition.data_api")["container_definitions"])
    return {re.match(r'name = "([^"]+)"', part).group(1): part for part in re.split(r"\n *\{\n *(?=name = )", text)[1:]}


def waits_for(container: str) -> dict[str, str]:
    return dict(re.findall(r'containerName = "([^"]+)", condition = "([^"]+)"', container))


class TheTask(unittest.TestCase):
    def test_an_engine_that_ends_takes_no_answer_but_the_search_with_it(self) -> None:
        engine = containers()["meilisearch"]
        self.assertEqual({name: re.findall(r"\n *essential = (\w+)", container) for name, container in containers().items()},
                         {"meilisearch": ["false"], "init": ["false"], "api": ["true"], "cloudflared": ["true"]})
        # It comes back by itself, on the database it already opened: the snapshot is for a first start alone.
        self.assertIn("restartPolicy = { enabled = true, restartAttemptPeriod = 60 }", engine)
        self.assertIn('{ name = "MEILI_IGNORE_SNAPSHOT_IF_DB_EXISTS", value = "true" }', engine)

    def test_the_service_waits_for_its_files_and_the_tunnel_for_both(self) -> None:
        started = containers()
        self.assertEqual(waits_for(started["api"]), {"init": "SUCCESS"})
        self.assertEqual(waits_for(started["meilisearch"]), {"init": "SUCCESS"})
        self.assertEqual(waits_for(started["cloudflared"]), {"api": "HEALTHY", "meilisearch": "HEALTHY"})

    def test_each_is_looked_at_every_five_seconds_and_given_the_same_minute(self) -> None:
        # Five seconds is the least ECS takes; what waits for a container waits for its next look.
        self.assertEqual(body("local.data_api_look"), {"interval": 5, "timeout": 5, "retries": 10})
        for name in ("meilisearch", "api", "cloudflared"):
            self.assertIn("healthCheck = merge(local.data_api_look, {", containers()[name], name)

    def test_two_tasks_stand_in_two_zones_and_the_old_ones_answer_until_the_new_are_ready(self) -> None:
        self.assertGreaterEqual(DATA_API["service"]["scaling"]["min_tasks"], 2)
        service = body("aws_ecs_service.data_api")
        [network] = service["network_configuration"]
        # (The helper names what the base stack makes by its own address.)
        self.assertEqual(network["subnets"], "${local.data_api_service.scaling.min_tasks > 1 ? "
                                             "[for subnet in aws_subnet.private : subnet.id] : local.egress_subnets}")
        self.assertEqual((service["deployment_minimum_healthy_percent"], service["deployment_maximum_percent"]), (100, 200))

    def test_a_serving_file_that_is_not_there_reads_as_absent(self) -> None:
        # Without the list a missing object is refused (403), which a reader cannot tell from a shut door.
        [listing, reading] = body("data.aws_iam_policy_document.data_api")["statement"]
        self.assertEqual(listing["actions"], ["s3:ListBucket"])
        self.assertEqual([condition["values"] for condition in listing["condition"]], [["serving/*"]])
        self.assertEqual((reading["actions"], reading["resources"]), (["s3:GetObject"], ["${local.work_bucket}/serving/*"]))


if __name__ == "__main__":
    unittest.main()
