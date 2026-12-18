"""The masked-lot models' training on AWS (root ADR-0662 §5; orchestration/foundation_dagster/matching.py, infra/aws
matching.tf): one hand-launched job, one task whose export container feeds its training container through the task's
own volume, and nothing written to object storage.

What failing this prevents (root ADR-0001): a training run nobody approved (a run costs money and is approved run by run,
coordinator 2026-12-18), and an intermediate export left in a bucket, or sent to R2, outliving the run.

The Dagster wiring is loaded with Dagster where it is installed (CI), and skipped elsewhere.
"""

import json
import pathlib
import re
import unittest

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
AWS = PLATFORM / "orchestration" / "foundation_dagster"
from foundation_dagster import collect_lane  # noqa: E402
from foundation_dagster import matching  # noqa: E402

PLATFORM_CONTRACT = collect_lane.contract()
TERRAFORM = (PLATFORM / "infra" / "aws" / "matching.tf").read_text(encoding="utf-8")


class TheTaskIsTheContracts(unittest.TestCase):
    def test_the_task_is_the_contracts_family_in_the_runs_network_with_the_sido_for_the_export(self):
        network = {"cluster": "c", "launchType": "FARGATE", "networkConfiguration": {"awsvpcConfiguration": {}}}
        task = matching.training_task(PLATFORM_CONTRACT, network, "43")
        self.assertEqual(task["taskDefinition"], PLATFORM_CONTRACT["matching"]["family"])
        self.assertEqual(task["cluster"], "c")
        [export] = task["overrides"]["containerOverrides"]
        self.assertEqual(export["name"], PLATFORM_CONTRACT["matching"]["export_container"])
        self.assertEqual(export["environment"], [{"name": "FOUNDATION_PLATFORM_SCORING_PAIRS_SIDO", "value": "43"}])

    def test_the_training_gets_the_contracts_place_inference_and_reads_the_task_volume(self):
        extras = matching.extras(PLATFORM_CONTRACT)
        self.assertEqual(extras["place_inference"], matching.place_inference())
        self.assertEqual(extras["memory"], PLATFORM_CONTRACT["matching"]["train_memory"])
        self.assertIn(f'value = "{extras["export"]}"', TERRAFORM, "the export container writes where the training reads")

    def test_the_runs_carry_the_matching_role_under_the_run_path_and_their_kind(self):
        tags = matching.run_tags(PLATFORM_CONTRACT)
        role = json.loads(tags["ecs/task_overrides"])["taskRoleArn"]
        self.assertTrue(role.startswith(f"arn:aws:iam::{PLATFORM_CONTRACT['account']['id']}:role"
                                        f"{PLATFORM_CONTRACT['ecs']['run_role_path']}"), role)
        self.assertTrue(role.endswith(PLATFORM_CONTRACT["matching"]["role"]))
        self.assertEqual(tags[collect_lane.KIND_TAG], matching.KIND)

    def test_the_training_starts_after_the_export_succeeded_and_neither_holds_an_aws_role(self):
        self.assertIn('dependsOn        = [{ containerName = local.matching.export_container, condition = "SUCCESS" }]',
                      TERRAFORM)
        self.assertIn("readOnly = true", TERRAFORM)
        # No task role: the containers reach no AWS API, so no bucket; the catalog's own vended credentials read tables.
        self.assertNotIn("task_role_arn", TERRAFORM)
        self.assertNotRegex(TERRAFORM, re.compile(r"s3:|r2", re.I))


@unittest.skipIf(dagster is None, "Dagster is not installed here; CI runs it")
class ItRunsOnlyWhenLaunched(unittest.TestCase):
    def test_one_asset_with_no_automation_one_job_with_the_runs_tags_and_the_tasks_results(self):
        calls = []

        class Invocation:
            def get_results(self):
                return [dagster.MaterializeResult(asset_key=matching.models_key(), metadata={"trained": 1})]

        def train(context, sido, platform):
            calls.append(sido)
            return Invocation()

        defs = matching.definitions(train=train)
        [spec] = defs.resolve_all_asset_specs()
        self.assertEqual(spec.key, matching.models_key())
        self.assertIsNone(spec.automation_condition)
        self.assertFalse(defs.sensors or defs.schedules)
        job = defs.resolve_job_def(matching.JOB)
        self.assertEqual(job.run_tags, matching.run_tags(PLATFORM_CONTRACT))
        result = dagster.materialize(defs.assets, run_config={"ops": {"matching__masked_lot_models": {"config": {"sido": "44"}}}})
        self.assertTrue(result.success)
        self.assertEqual(calls, ["44"])
        self.assertEqual([event.asset_key for event in result.get_asset_materialization_events()],
                         [matching.models_key()])


if __name__ == "__main__":
    unittest.main()
