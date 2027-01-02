"""The masked-lot models' training on AWS (orchestration/foundation_dagster/matching.py, infra/aws
matching.tf): three hand-launched assets, a task per 시도 whose export container feeds its training container through
the task's own volume, and nothing written to object storage.

What failing this prevents: a training run nobody approved (a run costs money and is approved run by run,
coordinator 2026-12-18), an intermediate export left in a bucket, or sent to R2, outliving the run, a national training
a failed 시도 makes start over, and bands measured under weights other than the model's.

The Dagster wiring is loaded with Dagster where it is installed (CI), and skipped elsewhere.
"""

import copy
import importlib.util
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
import aws_stack  # noqa: E402
from foundation_dagster import collect_lane  # noqa: E402
from foundation_dagster import matching  # noqa: E402

PLATFORM_CONTRACT = collect_lane.contract()
spec = importlib.util.spec_from_file_location(
    "train_masked_lots", PLATFORM / "orchestration" / "deploy" / "matching" / "train_masked_lots.py")
train = importlib.util.module_from_spec(spec)
spec.loader.exec_module(train)
TERRAFORM = (PLATFORM / "infra" / "aws" / "matching.tf").read_text(encoding="utf-8")


class TheTaskIsTheContracts(unittest.TestCase):
    def test_the_task_is_the_contracts_family_in_the_runs_network_with_the_sido_for_the_export(self):
        network = {"cluster": "c", "launchType": "FARGATE", "networkConfiguration": {"awsvpcConfiguration": {}}}
        task = matching.training_task(PLATFORM_CONTRACT, network, "43")
        self.assertEqual(task["taskDefinition"], PLATFORM_CONTRACT["matching"]["family"])
        self.assertEqual(task["cluster"], "c")
        [export] = task["overrides"]["containerOverrides"]
        self.assertEqual(export["name"], PLATFORM_CONTRACT["matching"]["export_container"])
        self.assertEqual(export["environment"], [
            {"name": "FOUNDATION_PLATFORM_SCORING_PAIRS_SIDO", "value": "43"},
            {"name": "FOUNDATION_PLATFORM_SCORING_PAIRS_DEALS",
             "value": str(PLATFORM_CONTRACT["matching"]["deals_per_dataset"])}])

    def test_the_training_reads_the_task_volume_and_measures_only_when_given_weights(self):
        extras = matching.extras(PLATFORM_CONTRACT)
        self.assertEqual(extras, {"export": matching.EXPORT, "memory": PLATFORM_CONTRACT["matching"]["train_memory"]})
        self.assertEqual(matching.extras(PLATFORM_CONTRACT, {"d": {}})["weights"], {"d": {}})
        self.assertIn(f'value = "{extras["export"]}"', TERRAFORM, "the export container writes where the training reads")

    def test_the_runs_carry_the_matching_role_under_the_run_path_and_their_kind(self):
        tags = matching.run_tags(PLATFORM_CONTRACT)
        role = json.loads(tags["ecs/task_overrides"])["taskRoleArn"]
        self.assertTrue(role.startswith(f"arn:aws:iam::{PLATFORM_CONTRACT['account']['id']}:role"
                                        f"{PLATFORM_CONTRACT['ecs']['run_role_path']}"), role)
        self.assertTrue(role.endswith(PLATFORM_CONTRACT["matching"]["role"]))
        self.assertEqual(tags[collect_lane.KIND_TAG], matching.KIND)

    def test_the_training_starts_after_the_export_succeeded_and_their_task_reads_the_tables_alone(self):
        self.assertIn('dependsOn        = [{ containerName = local.matching.export_container, condition = "SUCCESS" }]',
                      TERRAFORM)
        self.assertIn("readOnly = true", TERRAFORM)
        # No bucket of its own: at the old catalog its vended credentials read the tables, at AWS Glue the task's role.
        self.assertNotRegex(TERRAFORM, re.compile(r"s3:|r2", re.I))
        self.assertEqual(aws_stack.references(aws_stack.body("aws_ecs_task_definition.matching")["task_role_arn"]),
                         ["aws_iam_role.matching_task.arn"])
        self.assertEqual([aws_stack.references(policy["policy"]) for policy in aws_stack.stack()["resource"]["aws_iam_role_policy"].values()
                          if "aws_iam_role.matching_task.id" in aws_stack.references(policy["role"])],
                         [["data.aws_iam_policy_document.read_tables.json"]])


@unittest.skipIf(dagster is None, "Dagster is not installed here; CI runs it")
class TheNationASidoAtATime(unittest.TestCase):
    CODES = ["43", "44"]
    DATASET = "real_transaction_land_trade"

    def setUp(self):
        self.platform = copy.deepcopy(PLATFORM_CONTRACT)
        self.platform["collect"]["sido_partitions"]["codes"] = self.CODES
        self.calls = []
        self.m = [None, 0.9, 0.1]

    def fit(self):
        return {"m": {"area": self.m}, "u": {"area": [None, 0.1, 0.9]}, "m_weight": {"area": 10}, "u_weight": 100,
                "seconds": 1}

    def task(self, context, sido, platform, weights=None):
        self.calls.append((context.asset_key.path[-1], sido, weights))
        if weights is None:
            value = {self.DATASET: self.fit()}
        else:
            counts = {"weights": train.digest(weights[self.DATASET]), "deals_test": 5, "seconds": 1,
                      "bands": [{"truths": [[100, 100], [100, 100]], "top_deals": 3} for _ in train.BANDS]}
            value = {self.DATASET: {"model": {"weights": "w"}, "counts": counts}}
        results = [dagster.MaterializeResult(metadata={name: dagster.MetadataValue.json(each)
                                                       for name, each in value.items()})]

        class Invocation:
            def get_results(self):
                return results

        return Invocation()

    def assets(self):
        defs = matching.definitions(platform=self.platform, task=self.task, train=train)
        return [next(a for a in defs.assets if a.key == key)
                for key in (matching.fits_key(), matching.bands_key(), matching.models_key())]

    def test_three_assets_none_automated_the_sido_ones_in_one_pool_the_bands_after_every_fit(self):
        defs = matching.definitions(platform=self.platform, task=self.task, train=train)
        specs = {spec.key: spec for spec in defs.resolve_all_asset_specs()}
        self.assertEqual(set(specs), {matching.fits_key(), matching.bands_key(), matching.models_key()})
        self.assertFalse(defs.sensors or defs.schedules or defs.jobs)
        for key in (matching.fits_key(), matching.bands_key()):
            self.assertEqual(specs[key].partitions_def.get_partition_keys(), self.CODES)
            self.assertIsNone(specs[key].automation_condition)
        [dep] = specs[matching.bands_key()].deps
        self.assertIsInstance(dep.partition_mapping, dagster.AllPartitionMapping)
        graph = defs.resolve_asset_graph()
        self.assertEqual(graph.get(matching.fits_key()).pools, {matching.KIND})

    def test_the_bands_wait_for_every_fit_and_the_models_add_every_sidos_counts(self):
        fits, bands, models = self.assets()
        instance = dagster.DagsterInstance.ephemeral()
        self.assertTrue(dagster.materialize([fits], partition_key="43", instance=instance).success)
        early = dagster.materialize([bands, fits], selection=[matching.bands_key()], partition_key="43",
                                    instance=instance, raise_on_error=False)
        self.assertFalse(early.success, "a 시도 without its fit stops the bands")
        self.assertTrue(dagster.materialize([fits], partition_key="44", instance=instance).success)
        for code in self.CODES:
            self.assertTrue(dagster.materialize([bands, fits], selection=[matching.bands_key()], partition_key=code,
                                                instance=instance).success)
        weights = train.combined([self.fit()] * 2)
        self.assertEqual([call for call in self.calls if call[0] == "masked_lot_bands"],
                         [("masked_lot_bands", code, {self.DATASET: weights}) for code in self.CODES])
        result = dagster.materialize([models, bands], selection=[matching.models_key()], instance=instance)
        [event] = result.get_asset_materialization_events()
        measured = event.materialization.metadata[self.DATASET].value["measured"]
        self.assertEqual(measured["deals_test"], 10)
        self.assertEqual(measured["bands"][0]["truths"], [[200, 200], [200, 200]])

    def test_a_fit_newer_than_a_sidos_bands_stops_the_models(self):
        fits, bands, models = self.assets()
        instance = dagster.DagsterInstance.ephemeral()
        for code in self.CODES:
            dagster.materialize([fits], partition_key=code, instance=instance)
        for code in self.CODES:
            dagster.materialize([bands, fits], selection=[matching.bands_key()], partition_key=code, instance=instance)
        self.m = [None, 0.8, 0.2]
        dagster.materialize([fits], partition_key="44", instance=instance)
        result = dagster.materialize([models, bands], selection=[matching.models_key()], instance=instance,
                                     raise_on_error=False)
        self.assertFalse(result.success, "시도 43 and 44 were measured under weights the newest fits no longer give")


if __name__ == "__main__":
    unittest.main()
