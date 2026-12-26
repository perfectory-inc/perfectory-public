"""Named tables are judged by their data contracts as they stand, by hand (orchestration/foundation_dagster/contract_check.py,
infra/aws/contract-check.tf).

What failing this prevents: rows published by a run that skipped its contract step are read and never judged, and a check
that could write what it judges. Tables and findings are synthetic or the contract's own names."""

import json
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

import aws_stack
from fake_aws import fake_boto3
from foundation_dagster import collect_lane, contract_check

CONTRACT = collect_lane.contract()
TABLES = ["gold.parcel_marker", "gold.search_name"]
KEY = "contract_key_unique"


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


@unittest.skipIf(dagster is None, "dagster is not installed")
class TheVerdictsAreTheTablesOwnChecks(unittest.TestCase):
    def judge(self, passes):
        """(the run, its instance, what the checks were asked with)."""
        asked = []

        def checks(job_id, tables, parameters, latest, **settings):
            asked.append((job_id, tables, settings["principal"]))
            return [(table, KEY, passes, "ERROR", {"duplicated_keys": 0 if passes else 2, "duplicated_rows": 4})
                    for table in tables]

        instance = dagster.DagsterInstance.ephemeral()
        with fake_boto3(), mock.patch.object(collect_lane, "contract_checks", checks):
            result = contract_check.contract_check_job(CONTRACT, lambda _: {}).execute_in_process(
                run_config=contract_check.run_config("contract_check", {"tables": TABLES}), instance=instance,
                raise_on_error=False)
        return result, instance, asked

    def newest(self, instance, table):
        from foundation_dagster import lanes

        return lanes.latest_evaluations(instance)([(table, KEY)])[(table, KEY)]

    def test_each_table_is_judged_as_the_reader_and_its_next_load_finds_the_verdict(self):
        result, instance, asked = self.judge(True)
        self.assertTrue(result.success)
        self.assertEqual(asked, [("gold_parcel_marker_versions_build", [TABLES[0]], "checker"),
                                 ("gold_search_name_versions_build", [TABLES[1]], "checker")])
        self.assertEqual(result.asset_materializations_for_node(contract_check.OP), [])
        self.assertEqual([self.newest(instance, table)[0] for table in TABLES], [True, True])

    def test_a_refused_table_fails_the_run_once_every_table_is_judged(self):
        result, instance, asked = self.judge(False)
        self.assertFalse(result.success)
        self.assertEqual(len(asked), 2)
        self.assertEqual([self.newest(instance, table)[0] for table in TABLES], [False, False])


if __name__ == "__main__":
    unittest.main()
