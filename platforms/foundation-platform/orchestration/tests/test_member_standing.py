"""The daily standing run asks the member API's check-standing each day with its own role (foundation_dagster/
member_standing.py).

What failing this prevents: a closed business or an office gone from the roster whose members keep listing because no
run asks again; a run that reads a secret beyond the member role, the listing hold role and the tax office's key, or
holds listings as the listing service's own role; a key the run cannot read
because the slot's own policy left its role out; a failed check that the run calls done.
"""

import json
import pathlib
import subprocess
import sys
import unittest
from unittest import mock

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1]))

import aws_stack  # noqa: E402
from foundation_dagster import member_standing  # noqa: E402

try:
    import dagster
except ImportError:  # the code location's own tests run with it; the rest run anywhere
    dagster = None

COUNTS = {"brokerage_ended": 1, "representatives_off_roster": 1, "businesses_asked": 2, "businesses_changed": 1,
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


class TheHold(unittest.TestCase):
    def test_a_stopped_offices_listings_pause_and_an_open_ones_show_again(self):
        commands = []

        def run(command, env, **_):
            commands.append((command, env))
            answer = {"listers": {"brokerages": ["o1", "o2"], "businesses": ["b1", "b2"]},
                      "lister-standing": {"brokerages": {"o1": "stopped", "o2": "open"},
                                          "businesses": {"b1": "open", "b2": "closed"}},
                      "hold": {"paused": 1, "resumed": 2, "closed": 1}}[command[1]]
            return subprocess.CompletedProcess(command, 0, stdout=json.dumps(answer) + "\n", stderr="")

        self.assertEqual(member_standing.hold_listings("postgres://listing", "postgres://member", run=run),
                         {"paused": 1, "resumed": 2, "closed": 1})
        (listers, listing_env), (ask, member_env), (hold, hold_env) = commands
        self.assertEqual(ask[1:], ["lister-standing", "--brokerages", "o1", "o2", "--businesses", "b1", "b2"])
        self.assertEqual(hold[1:], ["hold", "--stopped", "o1", "--closed", "b2", "--open", "b1", "o2"])
        self.assertIn("postgres://listing", listing_env.values())
        self.assertIn("postgres://listing", hold_env.values())
        self.assertIn("postgres://member", member_env.values())
        self.assertNotIn("postgres://member", listing_env.values())

    def test_no_listed_office_asks_nothing(self):
        commands = []

        def run(command, env, **_):
            commands.append(command)
            return subprocess.CompletedProcess(command, 0, stdout=json.dumps({"brokerages": [], "businesses": []}),
                                               stderr="")

        self.assertEqual(member_standing.hold_listings("l", "m", run=run), {"paused": 0, "resumed": 0, "closed": 0})
        self.assertEqual(len(commands), 1)

    def test_an_office_the_member_service_did_not_answer_fails_the_run(self):
        def run(command, env, **_):
            answer = {"listers": {"brokerages": ["o1"], "businesses": []},
                      "lister-standing": {"brokerages": {}, "businesses": {}}}[command[1]]
            return subprocess.CompletedProcess(command, 0, stdout=json.dumps(answer), stderr="")

        with self.assertRaisesRegex(RuntimeError, "did not answer"):
            member_standing.hold_listings("l", "m", run=run)

    def test_the_count_for_the_move_is_one_line_and_a_failed_one_fails_no_run(self):
        def answers(code, out, err=""):
            return lambda command, env, **_: subprocess.CompletedProcess(command, code, stdout=out, stderr=err)

        self.assertEqual(member_standing.count_for_move("postgres://listing", run=answers(0, '{"cannot_move": 0}\n')),
                         'listing count-for-move: {"cannot_move": 0}')
        self.assertIn("gave no count: count-for-move exited 1: statement timeout",
                      member_standing.count_for_move("postgres://listing", run=answers(1, "", "statement timeout")))


class TheRole(unittest.TestCase):
    def test_the_run_reads_the_member_and_listing_hold_roles_and_the_key_and_no_other_secret(self):
        policy = aws_stack.statements("data.aws_iam_policy_document.member_standing")
        reads = [each["resources"] for each in policy.values() if "secretsmanager:GetSecretValue" in each["actions"]]
        self.assertEqual(reads, [["${aws_secretsmanager_secret.foundation_member.arn}",
                                  "${aws_secretsmanager_secret.foundation_listing_holder.arn}",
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
        self.assertIn(platform["member_api"]["standing"]["after"], member_standing.collect_lane.lanes_here(platform))

    def test_a_run_connects_as_the_two_roles_whose_secrets_its_role_may_read(self):
        platform = member_standing.collect_lane.contract()
        foundation = platform["database"]["foundation"]
        # What infra/aws/member-standing.tf lets the run read; every other secret is refused, as AWS refuses it.
        kept = {foundation[f"{role}_secret"]: json.dumps({"username": role, "password": "p", "host": "db.example.invalid",
                                                          "port": 5432, "dbname": "foundation"})
                for role in ("member", "listing_holder")}
        client = mock.Mock(**{"get_secret_value.side_effect": lambda SecretId: {"SecretString": kept[SecretId]}})
        [standing] = member_standing.definitions(platform).assets
        with (mock.patch("boto3.Session", return_value=mock.Mock(**{"client.return_value": client})),
              mock.patch.object(member_standing, "service_key", return_value="key"),
              mock.patch.object(member_standing, "check_standing", return_value=json.loads(json.dumps(COUNTS))) as check,
              mock.patch.object(member_standing, "hold_listings",
                                return_value={"paused": 0, "resumed": 0, "closed": 0}) as hold,
              mock.patch.object(member_standing, "count_for_move", return_value="counted")):
            self.assertTrue(dagster.materialize([standing]).success)
        self.assertTrue(check.call_args.args[0].startswith("postgres://member:p@db.example.invalid:5432/foundation?"))
        listing, member = hold.call_args.args
        self.assertTrue(listing.startswith("postgres://listing_holder:p@"))
        self.assertEqual(member, check.call_args.args[0])

    def test_it_starts_when_the_roster_s_load_changed_it_and_at_its_beat_not_on_a_same_version_load(self):
        import datetime

        platform = member_standing.collect_lane.contract()
        platform["member_api"]["service"]["desired_count"] = 1
        [standing] = member_standing.definitions(platform).assets
        roster = dagster.AssetKey(["collect", platform["member_api"]["standing"]["after"]])
        # The roster's load is an asset of the same location (an external spec's data version is not read the same).
        defs = dagster.Definitions(assets=[dagster.asset(key=roster)(lambda: None), standing])
        minute, hour = (int(each) for each in platform["member_api"]["standing"]["beat"]["cron"].split()[:2])
        start = datetime.datetime(2026, 12, 1, tzinfo=datetime.timezone.utc) + datetime.timedelta(hours=hour, minutes=minute + 5)
        instance, cursor, asked = dagster.DagsterInstance.ephemeral(), None, []
        for step, version in enumerate(["first", None, "1", "1", None, "beat"]):
            if version not in (None, "first", "beat"):
                instance.report_runless_asset_event(dagster.AssetMaterialization(asset_key=roster, tags={
                    "dagster/data_version": version}))
            # The next day's beat is 24 hours on; every other step is a minute apart.
            at = start + (datetime.timedelta(days=1) if version == "beat" else datetime.timedelta(minutes=step))
            result = dagster.evaluate_automation_conditions(defs=defs, instance=instance, cursor=cursor,
                                                            asset_selection=dagster.AssetSelection.assets(standing.key),
                                                            evaluation_time=at)
            cursor = result.cursor
            asked.append(result.get_num_requested(standing.key))
        # New: starts; nothing; the roster's new version: starts; the same version again: nothing; nothing; the beat: starts.
        self.assertEqual(asked, [1, 0, 1, 0, 0, 1])


if __name__ == "__main__":
    unittest.main()
