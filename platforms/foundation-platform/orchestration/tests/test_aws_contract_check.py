"""Named tables are judged by their data contracts as they stand, by hand (orchestration/foundation_dagster/contract_check.py,
infra/aws/contract-check.tf).

What failing this prevents: a check that could write what it judges, or a launch of tables nothing judges."""

import inspect
import json
import unittest
from unittest import mock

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

    def test_it_reads_tables_of_other_lanes_and_a_lane_only_its_own(self):
        class Asked(Exception):
            pass

        def lists(principal):
            with mock.patch.object(collect_lane, "run_catalog_client", return_value={}), \
                    mock.patch.object(collect_lane.subprocess, "run", side_effect=Asked) as asked:
                with self.assertRaises(Asked):
                    collect_lane.contract_checks("search_name_index_sync", ["gold.search_name"], None, lambda wanted: {},
                                                 principal=principal)
            return asked.call_args.kwargs["env"].get(collect_lane.ALLOWED_TABLES_ENV)

        self.assertIsNone(lists(CONTRACT["checks"]["catalog_principal"]))
        self.assertIn("gold.search_name", lists(None).split(","))

    def test_no_question_takes_anothers_place(self):
        # ONCE is keyed by table, so a second question of one table would drop the first without a word.
        asking = {name for name, each in vars(contract_check).items() if inspect.ismodule(each) and hasattr(each, "ask")}
        asked = {getattr(ask, "func", ask).__module__.rpartition(".")[2] for ask in contract_check.ONCE.values()}
        self.assertEqual(asked, asking)

    def test_a_launch_names_tables_a_contract_step_judges(self):
        self.assertEqual(contract_check.run_config("contract_check", {"tables": [*TABLES[::-1], TABLES[0]]}),
                         {"ops": {"contract_check_judge": {"config": {"tables": TABLES}}}})
        self.assertEqual(contract_check.run_config("search_name_index_sync", {}), {})
        for lane, args in (("contract_check", {}), ("contract_check", {"tables": []}), ("contract_check", {"tables": "gold.search_name"}),
                           ("contract_check", {"tables": ["gold.no_such_table"]}), ("search_name_index_sync", {"tables": TABLES})):
            with self.assertRaises(ValueError, msg=(lane, args)):
                contract_check.run_config(lane, args)
