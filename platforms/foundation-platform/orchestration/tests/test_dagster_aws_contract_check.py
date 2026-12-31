"""Named tables are judged by their data contracts as they stand, by hand (orchestration/foundation_dagster/contract_check.py).

What failing this prevents: rows published by a run that skipped its contract step are read and never judged. Tables
and findings are synthetic or the contract's own names."""

import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

from fake_aws import fake_boto3
from foundation_dagster import collect_lane, contract_check

CONTRACT = collect_lane.contract()
TABLES = ["gold.parcel_marker", "gold.search_name"]
KEY = "contract_key_unique"


@unittest.skipIf(dagster is None, "dagster is not installed")
class TheVerdictsAreTheTablesOwnChecks(unittest.TestCase):
    def judge(self, passes, uncounted=None):
        """(the run, its instance, what the checks were asked with); the table `uncounted` cannot be counted."""
        from foundation_dagster import contract_judge

        asked = []

        def checks(job_id, tables, parameters, latest, **settings):
            asked.append((job_id, tables, settings["principal"]))
            if tables == [uncounted]:
                raise contract_judge.NotCounted("out of memory")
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

    def test_a_table_that_was_not_counted_fails_the_run_once_the_others_are_judged(self):
        result, instance, asked = self.judge(True, uncounted=TABLES[0])
        self.assertFalse(result.success)
        self.assertEqual(len(asked), 2)
        self.assertTrue(self.newest(instance, TABLES[1])[0])

    def ask(self, answers):
        """(whether the run succeeded, what its log holds) of a question the publisher gave `answers` to."""
        asked = {"tables": TABLES, "questions": ["SELECT 1"] * len(answers)}
        instance = dagster.DagsterInstance.ephemeral()
        with fake_boto3(), mock.patch.object(contract_check, "ask", return_value=answers):
            result = contract_check.contract_check_job(CONTRACT, lambda _: {}).execute_in_process(
                run_config=contract_check.run_config("contract_check", asked), instance=instance, raise_on_error=False)
        said = [entry.user_message for entry in instance.all_logs(result.run_id)]
        return result.success, [line.removeprefix("contract_check: ") for line in said if line.startswith("contract_check: {")]

    def test_an_answer_is_lines_of_the_log_and_a_refused_question_fails_the_run_after_the_others(self):
        self.assertEqual(self.ask([{"rows": [{"n": 3}]}]), (True, ['{"question": 1, "n": 3}']))
        self.assertEqual(self.ask([{"rows": [], "error": "no such column"}, {"rows": [{"n": 3}]}]), (False, ['{"question": 2, "n": 3}']))


if __name__ == "__main__":
    unittest.main()
