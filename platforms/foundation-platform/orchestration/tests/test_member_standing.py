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


class TheWindUp(unittest.TestCase):
    def test_the_listings_of_the_closed_end_as_the_listing_hold_role(self):
        seen = {}

        def run(command, env, **_):
            seen.update(command=command, env=env)
            return subprocess.CompletedProcess(command, 0, stdout='{"released": 1, "closed": 2, "asked": 3, "lapsed": 4}\n', stderr="")

        self.assertEqual(member_standing.wind_up("postgres://listing", run=run),
                         {"released": 1, "closed": 2, "asked": 3, "lapsed": 4})
        self.assertEqual(seen["command"][1:], ["wind-up", "--after-leave-days", "30"])
        self.assertIn("postgres://listing", seen["env"].values())

    def test_a_preview_names_what_would_close_and_what_would_only_stop(self):
        seen = []

        def run(command, **_):
            seen.append(command[1:])
            return subprocess.CompletedProcess(command, 0, stdout="{}\n", stderr="")

        changed = [{"organization_id": "a", "why": "closed", "open": False}, {"organization_id": "b", "why": "paused", "open": False},
                   {"organization_id": "c", "why": "merged", "open": True}, {"organization_id": "d", "why": "broker_office", "open": False}]
        member_standing.wind_up("postgres://listing", changed, run=run)
        member_standing.wind_up("postgres://listing", [], run=run)
        member_standing.check_standing("postgres://member", "key", preview=True, run=run)
        days = ["wind-up", "--after-leave-days", "30", "--preview"]
        self.assertEqual(seen, [[*days, "--closing", "a", "--stopping", "b", "d"], days, ["check-standing", "--preview"]])


class ThePreview(unittest.TestCase):
    def test_it_says_each_organization_by_its_id_why_and_how_many_listings(self):
        lines = []
        changed = [{"organization_id": "a", "why": "closed", "open": False}, {"organization_id": "c", "why": "merged", "open": True}]
        ended = {"released": 0, "closed": 5, "asked": 0, "lapsed": 0, "organizations": {"a": 2, "z": 3}}
        with (mock.patch.dict(sys.modules, {"boto3": mock.Mock()}),
              mock.patch.object(member_standing.collect_lane, "database_url", return_value="postgres://any"),
              mock.patch.object(member_standing, "service_key", return_value="key"),
              mock.patch.object(member_standing, "check_standing", return_value={**COUNTS, "organizations": changed}) as check,
              mock.patch.object(member_standing, "wind_up", return_value=ended) as wind_up):
            member_standing.rehearse(aws_stack.contract(), lines.append)
        self.assertEqual((check.call_args.args[-1], wind_up.call_args.args[-1]), (True, changed))
        counts, *named = lines
        self.assertTrue(counts.startswith("member standing preview: "))
        self.assertEqual(json.loads(counts.split(": ", 1)[1])["listings_closed"], 5)
        self.assertEqual([json.loads(line.split(": ", 1)[1]) for line in named],
                         [{"organization_id": "z", "why": "over_before", "listings": 3},
                          {"organization_id": "a", "why": "closed", "listings": 2},
                          {"organization_id": "c", "why": "merged", "listings": 0}])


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
        platform["member_api"]["service"]["scaling"]["min_tasks"] = 0
        self.assertEqual(len(list(member_standing.definitions(platform).assets or [])), 0)

    def test_the_asset_and_its_sensor_once_it_runs(self):
        platform = member_standing.collect_lane.contract()  # its schedules placed, as the location reads it
        platform["member_api"]["service"]["scaling"]["min_tasks"] = 1
        defs = member_standing.definitions(platform)
        self.assertEqual([asset.key.path for asset in defs.assets], [["members", "standing"], ["listings", "wind_up"]])
        sensor, winding = defs.sensors
        self.assertIn("member-standing", json.loads(sensor.run_tags["ecs/task_overrides"])["taskRoleArn"])
        self.assertEqual((winding.name, winding.run_tags), ("listing_wind_up_automation", sensor.run_tags))
        by_hand, rehearsal = defs.jobs
        self.assertEqual((by_hand.name, by_hand.run_tags), ("member_standing_job", sensor.run_tags))
        self.assertEqual((rehearsal.name, rehearsal.run_tags), ("member_standing_rehearsal", sensor.run_tags))
        # It materializes nothing, or the sensor would take the roster's change as handled.
        with mock.patch.object(member_standing, "rehearse") as rehearse:
            ran = rehearsal.execute_in_process()
        self.assertTrue(ran.success)
        rehearse.assert_called_once()
        self.assertEqual([event for event in ran.all_events if event.is_step_materialization], [])
        self.assertEqual(platform["checks"]["launch"]["jobs"]["member_standing"]["jobs"], ["job", "rehearsal"])
        self.assertIn(platform["member_api"]["standing"]["after"], member_standing.collect_lane.lanes_here(platform))

    def test_a_run_connects_as_the_two_roles_whose_secrets_its_role_may_read(self):
        platform = member_standing.collect_lane.contract()
        foundation = platform["database"]["foundation"]
        # What infra/aws/member-standing.tf lets the run read; every other secret is refused, as AWS refuses it.
        kept = {foundation[f"{role}_secret"]: json.dumps({"username": role, "password": "p", "host": "db.example.invalid",
                                                          "port": 5432, "dbname": "foundation"})
                for role in ("member", "listing_holder")}
        client = mock.Mock(**{"get_secret_value.side_effect": lambda SecretId: {"SecretString": kept[SecretId]}})
        assets = member_standing.definitions(platform).assets
        with (mock.patch("boto3.Session", return_value=mock.Mock(**{"client.return_value": client})),
              mock.patch.object(member_standing, "service_key", return_value="key"),
              mock.patch.object(member_standing, "check_standing", return_value=json.loads(json.dumps(COUNTS))) as check,
              mock.patch.object(member_standing, "wind_up",
                                return_value={"released": 0, "closed": 0, "asked": 0, "lapsed": 0}) as wind_up):
            self.assertTrue(dagster.materialize(assets).success)
        self.assertTrue(check.call_args.args[0].startswith("postgres://member:p@db.example.invalid:5432/foundation?"))
        self.assertTrue(wind_up.call_args.args[0].startswith("postgres://listing_holder:p@"))

    def test_a_tax_office_that_does_not_answer_holds_back_no_listing_and_is_asked_again(self):
        platform = member_standing.collect_lane.contract()
        platform["collect"]["step_retry"].update(max_retries=1, delay_seconds=0)
        with (mock.patch.object(member_standing, "stand", side_effect=RuntimeError("the tax office asked to slow down")) as stand,
              mock.patch.object(member_standing, "end_listings", return_value={"closed": 1}) as end_listings):
            ran = dagster.materialize(member_standing.definitions(platform).assets, raise_on_error=False)
        self.assertFalse(ran.success)
        self.assertEqual((stand.call_count, end_listings.call_count), (2, 1))
        self.assertEqual([event.asset_key.path for event in ran.get_asset_materialization_events()], [["listings", "wind_up"]])

    def test_it_starts_when_the_roster_s_load_changed_it_and_at_its_beat_not_on_a_same_version_load(self):
        import datetime

        platform = member_standing.collect_lane.contract()
        platform["member_api"]["service"]["scaling"]["min_tasks"] = 1
        standing, _listings = member_standing.definitions(platform).assets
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
