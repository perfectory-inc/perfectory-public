"""The lanes whose command runs in an ECS task of their own (orchestration/dagster/aws/task_lane.py; root ADR-0170,
2026-12-03 W123h note), and the one architecture exception they carry.

Every AWS task and run is Graviton (root ADR-0619 section 7): the release builds the AWS images for linux/arm64 only
(ADR-0620), so a task definition on another architecture runs an image built for it or fails at its first start with
"exec format error". The RAON archives' task is the one exception (the vendor's agent is amd64 only), named in the
contract with its reason; a second one needs its own entry and its own image, and this test refuses it until then.
"""
from __future__ import annotations

import base64
import json
import pathlib
import re
import sys
import unittest
import zlib

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
ROOT = PLATFORM.parents[1]
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster" / "aws"))

import collect_lane  # noqa: E402
import task_lane  # noqa: E402

CONTRACT = json.loads((PLATFORM / "config" / "aws-platform.contract.json").read_text(encoding="utf-8"))
# The one lane off Graviton (coordinator 2026-12-03): the RAON K agent ships for amd64 alone.
EXCEPTIONS = {"vworld_raon_archives": "X86_64"}
DAGSTER = PLATFORM / "orchestration" / "dagster"


def pins(path):
    return dict(re.findall(r"^([a-z0-9_.-]+)==(\S+)", path.read_text(encoding="utf-8"), re.MULTILINE))


class OnlyTheNamedLaneLeavesGraviton(unittest.TestCase):
    def test_every_task_definition_of_the_aws_stacks_is_arm64_or_the_contract_s(self):
        found = []
        for stack in ("aws", "aws-lakekeeper"):
            for tf in sorted((PLATFORM / "infra" / stack).glob("*.tf")):
                for value in re.findall(r"cpu_architecture\s*=\s*(\S+)", tf.read_text(encoding="utf-8")):
                    found.append((tf.name, value))
        self.assertTrue(found)
        for name, value in found:
            with self.subTest(file=name):
                if value == "each.value.task.cpu_architecture":
                    self.assertEqual(name, "task-lanes.tf", "only the task lanes read their architecture")
                else:
                    self.assertEqual(value, '"ARM64"')

    def test_the_runs_and_the_vendor_function_are_arm64(self):
        launcher = (DAGSTER / "aws" / "dagster.yaml").read_text(encoding="utf-8")
        self.assertRegex(launcher, r"cpuArchitecture: ARM64")
        self.assertIn('architectures    = ["arm64"]', (PLATFORM / "infra" / "aws" / "collect.tf").read_text(encoding="utf-8"))

    def test_the_contract_names_each_exception_with_its_reason(self):
        lanes = task_lane.task_lanes(CONTRACT)
        off = {job_id: lane["task"]["cpu_architecture"] for job_id, lane in lanes.items()
               if lane["task"]["cpu_architecture"] != "ARM64"}
        self.assertEqual(off, EXCEPTIONS)
        for job_id, lane in lanes.items():
            with self.subTest(lane=job_id):
                self.assertIn(lane["task"]["cpu_architecture"], ("ARM64", "X86_64"))
                self.assertGreater(len(lane["task"]["architecture_reason"]), 80)

    def test_each_task_lane_s_image_is_a_release_variable_of_the_stack(self):
        release = (ROOT / "scripts" / "deploy" / "aws-release-images.py").read_text(encoding="utf-8")
        stack = (PLATFORM / "infra" / "aws" / "task-lanes.tf").read_text(encoding="utf-8")
        variables = CONTRACT["ci"]["stacks"]["platform"]["variables"]
        for job_id, lane in task_lane.task_lanes(CONTRACT).items():
            image = lane["task"]["image"]
            with self.subTest(lane=job_id):
                self.assertIn(f'"{image}_image": "{image}"', release)
                self.assertIn(f"{image} = var.{image}_image", stack)
                self.assertIn(f"{image}_image", variables)


class TheTaskRunnersPythonIsTheLocations(unittest.TestCase):
    def test_every_shared_pin_is_the_aws_lock_s(self):
        lane = pins(DAGSTER / "requirements-raon-lane.txt")
        aws = pins(DAGSTER / "requirements-aws.txt")
        self.assertIn("boto3", lane)
        self.assertIn("dagster-pipes", lane)
        self.assertEqual({name: version for name, version in lane.items() if aws.get(name) != version}, {})


def message(method, **params):
    return {"__dagster_pipes_version": "0.1", "method": method, "params": params}


def check(name, passed, **metadata):
    return message("report_asset_check", asset_key="collect/x", check_name=name, passed=passed, severity="ERROR",
                   metadata={key: {"raw_value": value, "type": "__infer__"} for key, value in metadata.items()})


EXTRAS = {"check_asset_key": "collect/x", "ready_check": "ready", "done_check": "collected"}


class TheTaskReportsAsTheLaneRunner(unittest.TestCase):
    def test_the_task_starts_the_lane_s_family_with_the_runner_and_an_attended_limit(self):
        lane = CONTRACT["collect"]["lanes"]["vworld_raon_archives"]
        params = task_lane.task_params(CONTRACT, lane, "vworld_raon_archives", "run-1", {"cluster": "c"}, "1")
        self.assertEqual(params["cluster"], "c")
        self.assertEqual(params["taskDefinition"], lane["task"]["family"])
        [override] = params["overrides"]["containerOverrides"]
        self.assertEqual(override["name"], lane["task"]["container"])
        self.assertEqual(override["command"][0], lane["task"]["python"])
        self.assertEqual(override["command"][2:], ["vworld_raon_archives", "run-1", "1"])
        self.assertTrue(override["command"][1].endswith("task_lane.py"))

    def test_the_command_s_checks_and_summary_make_its_report(self):
        ran = [message("opened", extras={}), check("collected", True, outcome="changed"),
               message("report_asset_materialization", asset_key="collect/x", data_version=None,
                       metadata={"outcome": {"raw_value": "changed", "type": "__infer__"},
                                 "summary": {"raw_value": {"committed": 1}, "type": "__infer__"}}),
               message("closed", exception=None)]
        self.assertEqual(task_lane.report_of(ran, 0, EXTRAS),
                         collect_lane.Report(outcome="changed", summary={"committed": 1}))
        waits = [check("ready", False, **{"waits for": "the import"}), check("collected", True, outcome="waiting")]
        self.assertEqual(task_lane.report_of(waits, 0, EXTRAS).waiting, "the import")
        self.assertEqual(task_lane.report_of([], 1, EXTRAS).failed, "the command exited 1")

    def test_the_command_runs_under_a_session_of_its_own(self):
        seen = {}

        def run(argv, env, check):
            def decoded(name):
                return json.loads(zlib.decompress(base64.b64decode(env[name])))
            seen["context"] = decoded(task_lane.CONTEXT_ENV)["data"]
            path = pathlib.Path(decoded(task_lane.MESSAGES_ENV)["path"])
            path.write_text(json.dumps(check_message) + "\n", encoding="utf-8")
            seen["argv"] = argv
            return type("Completed", (), {"returncode": 0})()

        check_message = check("collected", True, outcome="unchanged")
        report = task_lane.session_launch(["publisher", "collect"], {"A": "1", task_lane.MESSAGES_ENV: "outer"},
                                          ["collect/x"], EXTRAS, run=run)
        self.assertEqual(report.outcome, "unchanged")
        self.assertEqual(seen["context"], {"asset_keys": ["collect/x"], "extras": EXTRAS})
        self.assertEqual(seen["argv"], ["publisher", "collect"])

    def test_the_run_answers_from_the_task_s_last_message(self):
        done = task_lane.answer("x", [{"outcome": "changed", "seconds": 3.0, "ran": True, "summary": {"a": 1},
                                       "state_read": None, "state_written": None}])
        self.assertEqual((done["outcome"], done["seconds"], done["report"].summary), ("changed", 3.0, {"a": 1}))
        with self.assertRaises(collect_lane.NotReady) as waiting:
            task_lane.answer("x", [{"waiting": "the import", "ran": True, "summary": None}])
        self.assertTrue(waiting.exception.ran)
        with self.assertRaises(collect_lane.RunFailed) as failed:
            task_lane.answer("x", [{"failed": "the vendor refused", "ran": False, "summary": None}])
        self.assertIsNone(failed.exception.report)
        with self.assertRaises(collect_lane.RunFailed):
            task_lane.answer("x", [])


if __name__ == "__main__":
    unittest.main()
