"""Named tables are judged by their data contracts as they stand, by hand (orchestration/foundation_dagster/contract_check.py,
infra/aws/contract-check.tf).

What failing this prevents: a check that could write what it judges, or a launch of tables nothing judges."""

import json
import unittest

import aws_stack
from foundation_dagster import collect_lane, contract_check

CONTRACT = collect_lane.contract()
TABLES = ["gold.parcel_marker", "gold.search_name"]


class TheRunReadsAsTheReaderAndWritesNothing(unittest.TestCase):
    def test_its_role_reads_the_readers_client_alone(self):
        role = json.loads(contract_check.run_tags(CONTRACT)["ecs/task_overrides"])["taskRoleArn"]
        self.assertTrue(role.endswith(f"{CONTRACT['ecs']['run_role_path']}{CONTRACT['tags']['project']}-contract-check"), role)
        policy = aws_stack.statements("data.aws_iam_policy_document.contract_check")
        self.assertEqual({sid: each["actions"] for sid, each in policy.items()},
                         {"ReadTheReadersCatalogClient": ["ssm:GetParameters"], "DecryptItsClientSecret": ["kms:Decrypt"]})
        writes = {lane for lane, grants in collect_lane.lakekeeper_declaration()["lanes"].items() if grants.get("write")}
        self.assertNotIn(CONTRACT["checks"]["catalog_principal"], writes)

    def test_a_launch_names_tables_a_contract_step_judges(self):
        self.assertEqual(contract_check.run_config("contract_check", {"tables": [*TABLES[::-1], TABLES[0]]}),
                         {"ops": {"contract_check_judge": {"config": {"tables": TABLES}}}})
        self.assertEqual(contract_check.run_config("search_name_index_sync", {}), {})
        for lane, args in (("contract_check", {}), ("contract_check", {"tables": []}), ("contract_check", {"tables": "gold.search_name"}),
                           ("contract_check", {"tables": ["gold.no_such_table"]}), ("search_name_index_sync", {"tables": TABLES})):
            with self.assertRaises(ValueError, msg=(lane, args)):
                contract_check.run_config(lane, args)
