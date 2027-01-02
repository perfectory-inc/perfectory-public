"""The files customers read from that no edition names any more are taken away once a day
(orchestration/foundation_dagster/serving_clearing.py, infra/aws/serving-clearing.tf).

What failing this prevents: a clearing that can reach the pointer's closed file, another store or the old places, or one
told too few datasets, which would take a served one out of service.

The Dagster wiring is loaded with Dagster where it is installed (CI), and skipped elsewhere.
"""

import json
import os
import unittest
from unittest import mock

try:
    import dagster
except ImportError:  # pragma: no cover - CI installs it
    dagster = None

import aws_stack
from foundation_dagster import collect_lane, serving_clearing

CONTRACT = collect_lane.contract()
WORK = "${aws_s3_bucket.work.arn}"


class TheRunSaysWhatTheLanesMakeAndReachesNothingElse(unittest.TestCase):
    def test_a_dataset_is_the_folder_a_lane_writes_under_serving_and_a_file_beside_them_is_none(self):
        lanes = {"land": ["serving/edition.json", "serving/land/"], "map": ["serving/map/", "work/map/"],
                 "parts": ["serving/land/files/"], "closing": ["serving/closed.json"], "none": []}
        platform = {"collect": {"lanes": {name: {"write_prefixes": prefixes} for name, prefixes in lanes.items()}}}
        self.assertEqual(serving_clearing.made(platform), ["land", "map"])
        with mock.patch.dict(os.environ, {"FOUNDATION_PLATFORM_PUBLISHER_BIN": "publisher"}):
            self.assertEqual(serving_clearing.command(platform),
                             ["publisher", "clear-serving-files", "--dataset", "land", "--dataset", "map"])
        self.assertTrue(serving_clearing.made(CONTRACT))

    def test_it_is_told_the_work_store_alone(self):
        self.assertEqual(serving_clearing.environment(CONTRACT), {
            "FOUNDATION_PLATFORM_WORK_BUCKET": CONTRACT["collect"]["work_store"]["bucket"],
            "FOUNDATION_PLATFORM_WORK_REGION": CONTRACT["region"]})

    def test_its_role_deletes_a_file_or_a_list_and_writes_the_pointer_alone(self):
        role = json.loads(serving_clearing.run_tags(CONTRACT)["ecs/task_overrides"])["taskRoleArn"]
        self.assertTrue(role.endswith(f"{CONTRACT['ecs']['run_role_path']}{CONTRACT['tags']['project']}-serving-clearing"))
        self.assertIn("local.contract.serving_clearing.role",
                      aws_stack.references(aws_stack.body("aws_iam_role.serving_clearing")))
        policy = aws_stack.statements("data.aws_iam_policy_document.serving_clearing")
        self.assertEqual({sid: (each["actions"], each["resources"]) for sid, each in policy.items()}, {
            "ListWhatLiesThere": (["s3:ListBucket"], [WORK]),
            "ReadWhatStays": (["s3:GetObject"], [f"{WORK}/serving/*"]),
            "MoveThePointer": (["s3:PutObject"], [f"{WORK}/serving/edition.json"]),
            "TakeAwayFilesAndLists": (["s3:DeleteObject"], [f"{WORK}/serving/*/files/*", f"{WORK}/serving/*/lists/*"])})


@unittest.skipIf(dagster is None, "dagster is not installed")
class ItRunsOnceADayAndByHand(unittest.TestCase):
    def test_its_beat_starts_it_unless_the_data_lanes_are_paused(self):
        for paused, status in ((True, "STOPPED"), (False, "RUNNING")):
            platform = collect_lane.contract()
            platform["dagster"]["automation"]["paused"] = paused
            platform["checks"]["code_changed"]["approved"] = {}
            defs = serving_clearing.definitions(platform)
            [sensor] = defs.sensors
            self.assertEqual(sensor.default_status.value, status)
            self.assertEqual({job.name: job.run_tags for job in defs.jobs},
                             dict.fromkeys(("serving_clearing_job", "serving_clearing_rehearsal"), sensor.run_tags))
        [spec] = defs.resolve_all_asset_specs()
        self.assertEqual(spec.automation_condition,
                         dagster.AutomationCondition.cron_tick_passed(*collect_lane.cron_of(CONTRACT["serving_clearing"]["beat"])))

    def test_its_rehearsal_asks_the_same_and_takes_nothing(self):
        defs = serving_clearing.definitions(CONTRACT)
        with mock.patch.object(serving_clearing, "subprocess") as ran:
            defs.resolve_job_def("serving_clearing_rehearsal").execute_in_process()
        [asked], told = ran.run.call_args
        self.assertEqual(asked, [*serving_clearing.command(CONTRACT), "--preview"])
        self.assertLessEqual(serving_clearing.environment(CONTRACT).items(), told["env"].items())
        self.assertTrue(told["check"])


if __name__ == "__main__":
    unittest.main()
