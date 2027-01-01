"""Where the tables are is one word of the contract (lakehouse.catalog), and the stacks read it there
(infra/aws/lakehouse-tables.tf, infra/aws-lakekeeper/reconciler.tf).

What failing this prevents: a task the stacks define told of another catalog than a lane's run is, a deployment that brings
the tables to their contracts at a catalog nothing reads, or at neither, and runs that start before the tables stand.
"""

from __future__ import annotations

import unittest

import aws_stack
from aws_stack import body, references, statements
from foundation_dagster import collect_lane

LAKEKEEPER = aws_stack.PLATFORM / "infra" / "aws-lakekeeper"


class TheTablesAreAtOnePlace(unittest.TestCase):
    def test_a_lanes_run_is_told_what_the_stacks_tasks_are(self) -> None:
        # infra/aws/tests holds the stack's tasks to the same.
        contract = aws_stack.contract()
        self.assertIn(contract["lakehouse"]["catalog"], ("lakekeeper", "glue"))
        self.assertEqual(collect_lane.glue_client(contract), {
            "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER": "aws_glue",
            "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_URI": "https://glue.ap-northeast-2.amazonaws.com/iceberg",
            "FOUNDATION_PLATFORM_LAKEHOUSE_WAREHOUSE": contract["account"]["id"]})

    def test_a_deployment_runs_the_reconcile_of_the_place_they_are_at_alone(self) -> None:
        for directory, enabled, place, blocks in (
                (LAKEKEEPER, "local.reconciles", '${var.code_location_image != null && local.platform.lakehouse.catalog == "lakekeeper"}',
                 ("aws_ecs_task_definition.reconciler", "terraform_data.reconcile")),
                (None, "local.at_glue", '${local.contract.lakehouse.catalog == "glue"}',
                 ("aws_ecs_task_definition.lakehouse_tables", "terraform_data.lakehouse_tables"))):
            self.assertEqual(body(enabled, directory), place)
            for block in blocks:
                [lifecycle] = body(block, directory)["lifecycle"]
                self.assertEqual(references(lifecycle["enabled"]), [enabled], block)

    def test_a_run_of_the_release_waits_for_it(self) -> None:
        self.assertIn("terraform_data.lakehouse_tables", references(body("aws_ecs_service.code_server")["depends_on"]))

    def test_its_role_drops_a_table_and_deletes_no_file(self) -> None:
        documents = ("data.aws_iam_policy_document.make_tables", "data.aws_iam_policy_document.lakehouse_tables",
                     "data.aws_iam_policy_document.read_tables")
        actions = [action for document in documents for statement in statements(document).values() for action in statement["actions"]]
        self.assertEqual([action for action in actions if "Delete" in action], ["glue:DeleteTable"])
        self.assertFalse([action for action in actions if "*" in action])


if __name__ == "__main__":
    unittest.main()
