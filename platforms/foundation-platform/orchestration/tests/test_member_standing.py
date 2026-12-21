"""The daily standing run asks the member API's check-standing each day with its own role (foundation_dagster/
member_standing.py).

What failing this prevents: a closed business or an office gone from the roster whose members keep listing because no
run asks again; a run that reads a secret beyond the member role and the tax office's key; a key the run cannot read
because the slot's own policy left its role out; a failed check that the run calls done.
"""

import json
import pathlib
import subprocess
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import aws_stack  # noqa: E402
from foundation_dagster import member_standing  # noqa: E402

try:
    import dagster
except ImportError:  # the code location's own tests run with it; the rest run anywhere
    dagster = None

COUNTS = {"brokerage_ended": {"office_gone": 1}, "businesses_asked": 2, "businesses_changed": 1,
          "businesses_suspended": 0, "businesses_unknown": 0, "business_ended": 1}


class TheCheck(unittest.TestCase):
    def test_the_check_runs_with_the_member_role_and_the_key_and_reads_its_line(self):
        seen = {}

        def run(command, env, **_):
            seen.update(command=command, env=env)
            return subprocess.CompletedProcess(command, 0, stdout=json.dumps(COUNTS) + "\n", stderr="")

        self.assertEqual(member_standing.check_standing("postgres://member", "key", run=run), COUNTS)
        self.assertEqual(seen["command"][-1], "check-standing")
        self.assertEqual(seen["env"]["DATA_GO_KR_SERVICE_KEY"], "key")
        self.assertIn("postgres://member", seen["env"].values())

    def test_a_failed_check_fails_the_run(self):
        def run(command, **_):
            return subprocess.CompletedProcess(command, 1, stdout="", stderr="the roster holds no office")

        with self.assertRaisesRegex(RuntimeError, "exited 1"):
            member_standing.check_standing("postgres://member", "key", run=run)

    def test_an_empty_key_slot_is_not_ready(self):
        class Secrets:
            def get_secret_value(self, SecretId):
                return {"SecretString": " "}

        with self.assertRaises(member_standing.collect_lane.NotReady):
            member_standing.service_key(Secrets(), aws_stack.contract())


class TheRole(unittest.TestCase):
    def test_the_run_reads_the_member_role_and_the_key_and_no_other_secret(self):
        policy = aws_stack.statements("data.aws_iam_policy_document.member_standing")
        reads = [each["resources"] for each in policy.values() if "secretsmanager:GetSecretValue" in each["actions"]]
        self.assertEqual(reads, [["${aws_secretsmanager_secret.foundation_member.arn}",
                                  "${aws_secretsmanager_secret.source[local.contract.member_api.business_registry_key].arn}"]])
        self.assertEqual([action for each in policy.values() for action in each["actions"]], ["secretsmanager:GetSecretValue"])

    def test_the_key_slot_lets_the_run_read(self):
        self.assertIn("aws_iam_role.member_standing.arn", json.dumps(aws_stack.body("data.aws_iam_policy_document.source_secret")))

    def test_the_run_role_is_one_dagster_may_pass(self):
        role = aws_stack.body("aws_iam_role.member_standing")
        self.assertEqual(role["path"], "${local.contract.ecs.run_role_path}")
        tags = member_standing.run_tags(aws_stack.contract())
        self.assertTrue(json.loads(tags["ecs/task_overrides"])["taskRoleArn"].endswith("-member-standing"))


@unittest.skipIf(dagster is None, "Dagster is not installed here")
class DefinedWithTheMemberService(unittest.TestCase):
    def test_nothing_is_defined_while_the_member_service_does_not_run(self):
        platform = member_standing.collect_lane.contract()  # its schedules placed, as the location reads it
        platform["member_api"]["service"]["desired_count"] = 0
        self.assertEqual(len(list(member_standing.definitions(platform).assets or [])), 0)

    def test_the_asset_and_its_sensor_once_it_runs(self):
        platform = member_standing.collect_lane.contract()  # its schedules placed, as the location reads it
        platform["member_api"]["service"]["desired_count"] = 1
        defs = member_standing.definitions(platform)
        self.assertEqual([asset.key.path for asset in defs.assets], [["members", "standing"]])
        [sensor] = defs.sensors
        self.assertIn("member-standing", json.loads(sensor.run_tags["ecs/task_overrides"])["taskRoleArn"])


if __name__ == "__main__":
    unittest.main()
