"""A lane's restored databases live exactly as long as its run (restored_database.py).

What failing this prevents: a restored copy of another account's database (1 TB of storage, about 0.2
USD an hour, and personal data) left running after its run failed or was killed; and a password or address in a log.
"""

import datetime
import json
import pathlib
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
from foundation_dagster import restored_database  # noqa: E402

NOW = datetime.datetime(2099, 1, 1, 12, 0, tzinfo=datetime.timezone.utc)
PLATFORM_CONTRACT = {"database": {"identifier": "platform-db"}, "tags": {"project": "perfectory-platform"}}
LANE = {"restored_databases": {name: {"snapshot": f"arn:aws:rds:ap-northeast-2:000000000000:snapshot:synthetic-{name}",
                                      "instance_class": "db.t4g.micro", "max_hours": 3} for name in ("source", "logins")}}


class Refused(Exception):
    def __init__(self, code):
        super().__init__(code)
        self.response = {"Error": {"Code": code}}


class NotFound(Exception):
    pass


class Exists(Exception):
    pass


class FakeRds:
    """RDS as far as a lease uses it: instances by name, each with its status, tags and pending changes."""

    class exceptions:
        DBInstanceNotFoundFault = NotFound
        InvalidDBInstanceStateFault = Refused
        DBInstanceAlreadyExistsFault = Exists

    def __init__(self, instances=None, fail_restore_wait=False):
        self.instances = instances or {}
        self.instances.setdefault("platform-db", {"DBInstanceIdentifier": "platform-db", "DBInstanceStatus": "available",
                                                  "DBSubnetGroup": {"DBSubnetGroupName": "platform-subnets"},
                                                  "VpcSecurityGroups": [{"VpcSecurityGroupId": "sg-database"}]})
        self.calls = []
        self.fail_restore_wait = fail_restore_wait
        self.check = lambda _operation, _request: None

    def describe_db_instances(self, DBInstanceIdentifier):
        if self.fail_restore_wait and DBInstanceIdentifier.startswith(restored_database.PREFIX):
            raise RuntimeError("the task was stopped")
        instance = self.instances[DBInstanceIdentifier]
        if instance["DBInstanceStatus"] == "creating":
            instance["DBInstanceStatus"] = "available"
        else:
            instance.pop("PendingModifiedValues", None)
        return {"DBInstances": [instance]}

    def get_paginator(self, _name):
        fake = self

        class Pages:
            def paginate(self):
                return [{"DBInstances": list(fake.instances.values())}]

        return Pages()

    def restore_db_instance_from_db_snapshot(self, **request):
        self.check("RestoreDBInstanceFromDBSnapshot", request)
        self.calls.append(("restore", request))
        if request["DBInstanceIdentifier"] in self.instances:
            raise Exists()
        self.instances[request["DBInstanceIdentifier"]] = {
            "DBInstanceIdentifier": request["DBInstanceIdentifier"], "DBInstanceStatus": "creating",
            "TagList": request["Tags"], "MasterUsername": "old_admin", "DBName": "gongzzang",
            "Endpoint": {"Address": f"{request['DBSnapshotIdentifier'].rpartition('-')[2]}.internal", "Port": 5432}}

    def modify_db_instance(self, **request):
        self.check("ModifyDBInstance", request)
        self.calls.append(("modify", request))
        self.instances[request["DBInstanceIdentifier"]]["PendingModifiedValues"] = {"MasterUserPassword": "****"}

    def delete_db_instance(self, **request):
        self.check("DeleteDBInstance", request)
        self.calls.append(("delete", request))
        if request["DBInstanceIdentifier"] not in self.instances:
            raise NotFound()
        del self.instances[request["DBInstanceIdentifier"]]


def lease(rds, logs):
    return restored_database.lease(rds, PLATFORM_CONTRACT, "gongzzang_member_import", "0123456789abcdef", LANE,
                                   logs.append, now=NOW, sleep=lambda _seconds: None)


class LeaseTest(unittest.TestCase):
    def test_the_run_gets_each_restored_copy_and_all_are_deleted_after(self):
        rds, logs = FakeRds(), []
        with lease(rds, logs) as copies:
            self.assertEqual(list(copies), ["source", "logins"])
            for name, url in copies.items():
                self.assertTrue(url.startswith("postgres://old_admin:"))
                self.assertTrue(url.endswith(f"@{name}.internal:5432/gongzzang?sslmode=verify-full"))
        # Both are asked for before either is waited for.
        self.assertEqual([call for call, _ in rds.calls], ["restore", "restore", "modify", "modify", "delete", "delete"])
        restore = rds.calls[0][1]
        self.assertEqual(restore["DBSnapshotIdentifier"], LANE["restored_databases"]["source"]["snapshot"])
        self.assertEqual(restore["DBSubnetGroupName"], "platform-subnets")
        self.assertEqual(restore["VpcSecurityGroupIds"], ["sg-database"])
        self.assertFalse(restore["PubliclyAccessible"])
        self.assertFalse(restore["DeletionProtection"])
        self.assertEqual(restore["BackupRetentionPeriod"], 0)
        self.assertIn({"Key": restored_database.EXPIRES_TAG, "Value": "2099-01-01T15:00:00Z"}, restore["Tags"])
        delete = dict(rds.calls)["delete"]
        self.assertTrue(delete["SkipFinalSnapshot"])
        self.assertTrue(delete["DeleteAutomatedBackups"])
        self.assertEqual(list(rds.instances), ["platform-db"])
        for password in (request["MasterUserPassword"] for call, request in rds.calls if call == "modify"):
            self.assertFalse(any(password in line or "postgres://" in line for line in logs))

    def test_a_failed_run_still_deletes_it(self):
        rds = FakeRds()
        with self.assertRaises(RuntimeError), lease(rds, []):
            raise RuntimeError("the command failed")
        self.assertEqual(list(rds.instances), ["platform-db"])

    def test_a_failure_before_the_copy_is_up_still_deletes_it(self):
        rds = FakeRds(fail_restore_wait=True)
        with self.assertRaises(RuntimeError), lease(rds, []):
            pass
        self.assertEqual([call for call, _ in rds.calls], ["restore", "restore", "delete", "delete"])

    def test_a_retry_of_the_step_waits_for_the_copy_its_earlier_attempt_restored(self):
        name = restored_database.identifier("source", "0123456789abcdef")
        rds = FakeRds({name: {"DBInstanceIdentifier": name, "DBInstanceStatus": "creating", "TagList": [],
                              "MasterUsername": "old_admin", "Endpoint": {"Address": "restored.internal", "Port": 5432}}})
        with lease(rds, []) as copies:
            self.assertTrue(copies["source"].endswith("@restored.internal:5432/postgres?sslmode=verify-full"))
        self.assertEqual([call for call, _ in rds.calls], ["restore", "restore", "modify", "modify", "delete", "delete"])
        self.assertEqual(list(rds.instances), ["platform-db"])

    def test_a_lane_without_one_gets_none_and_rds_is_not_asked(self):
        rds = FakeRds()
        with restored_database.lease(rds, PLATFORM_CONTRACT, "other", "run", {}, print) as copies:
            self.assertEqual(copies, {})
        self.assertEqual(rds.calls, [])


class SweepTest(unittest.TestCase):
    def instance(self, name, expires, status="available"):
        return {"DBInstanceIdentifier": name, "DBInstanceStatus": status,
                "TagList": [{"Key": restored_database.FOR_TAG, "Value": "lane"},
                            {"Key": restored_database.EXPIRES_TAG, "Value": expires}]}

    def test_only_restored_instances_past_their_expiry_are_deleted(self):
        old = f"{restored_database.PREFIX}lane-old"
        young = f"{restored_database.PREFIX}lane-young"
        rds = FakeRds({old: self.instance(old, "2099-01-01T11:59:59Z"),
                       young: self.instance(young, "2099-01-01T12:30:00Z"),
                       "someone-else": self.instance("someone-else", "2000-01-01T00:00:00Z")})
        self.assertEqual(restored_database.sweep(rds, lambda _line: None, NOW), [old])
        self.assertEqual(sorted(rds.instances), sorted(["platform-db", young, "someone-else"]))

    def test_an_instance_being_deleted_is_left_alone(self):
        name = f"{restored_database.PREFIX}lane-going"
        rds = FakeRds({name: self.instance(name, "2000-01-01T00:00:00Z", status="deleting")})
        self.assertEqual(restored_database.sweep(rds, lambda _line: None, NOW), [])

    def test_the_name_fits_rds(self):
        name = restored_database.identifier("logins", "f" * 36)
        self.assertLessEqual(len(name), 63)
        self.assertRegex(name, r"^[a-z][a-z0-9-]*[a-z0-9]$")


if __name__ == "__main__":
    unittest.main()


class FakeSecrets:
    def __init__(self):
        self.values = []

    def put_secret_value(self, SecretId, SecretString):
        self.values.append((SecretId, SecretString))


class FakeStates:
    def __init__(self, ends):
        self.statuses = ["RUNNING", ends]
        self.started = []

    def start_execution(self, stateMachineArn, input):
        self.started.append((stateMachineArn, input))
        return {"executionArn": "execution"}

    def describe_execution(self, executionArn):
        return {"status": self.statuses.pop(0)}


HANDOFF_PLATFORM = {"region": "ap-northeast-2", "account": {"id": "000000000000"},
                    "member_import": {"launcher": "import", "source_secret": "source"}}
HANDOFF_LANE = {"handoff": {"to": "member_import", "databases": {"source": "gongzzang_db", "logins": "keycloak"}}}


class HandOffTest(unittest.TestCase):
    def hand_off(self, ends):
        secrets, states = FakeSecrets(), FakeStates(ends)

        def run():
            copies = {"source": "postgresql://u:p@host:5432/postgres", "logins": "postgresql://u:p@login:5432/postgres"}
            restored_database.hand_off(HANDOFF_PLATFORM, HANDOFF_LANE, copies, print, secrets, states, sleep=lambda _: None)
        return secrets, states, run

    def test_the_task_gets_the_copy_of_its_database_and_the_secret_is_emptied_after(self):
        secrets, states, run = self.hand_off("SUCCEEDED")
        run()
        [(given, addresses), emptied] = secrets.values
        self.assertEqual((given, emptied), ("source", ("source", "{}")))
        self.assertEqual(json.loads(addresses), {"source": "postgresql://u:p@host:5432/gongzzang_db",
                                                 "logins": "postgresql://u:p@login:5432/keycloak"})
        self.assertEqual(states.started,
                         [("arn:aws:states:ap-northeast-2:000000000000:stateMachine:import", "{}")])

    def test_the_copy_goes_on_only_while_the_task_it_names_is_active(self):
        self.assertTrue(restored_database.hands_off(HANDOFF_PLATFORM, HANDOFF_LANE))
        off = {**HANDOFF_PLATFORM, "member_import": {**HANDOFF_PLATFORM["member_import"], "active": False}}
        self.assertFalse(restored_database.hands_off(off, HANDOFF_LANE))
        self.assertFalse(restored_database.hands_off(HANDOFF_PLATFORM, {}))
        held = {"handoff": {**HANDOFF_LANE["handoff"], "held": "The run counts alone."}}
        self.assertFalse(restored_database.hands_off(HANDOFF_PLATFORM, held))
        # The command writes what is to be there before the task only in a run that starts it.
        told = [restored_database.environment(HANDOFF_PLATFORM, {"env_prefix": "X", **lane}, {"source": "postgres://a"})
                for lane in (HANDOFF_LANE, held)]
        self.assertEqual(told, [{"X_SOURCE_DATABASE_URL": "postgres://a", "X_HANDS_ON": "1"},
                                {"X_SOURCE_DATABASE_URL": "postgres://a"}])

    def test_a_failed_task_fails_the_run_and_still_empties_the_secret(self):
        secrets, _, run = self.hand_off("FAILED")
        with self.assertRaises(RuntimeError):
            run()
        self.assertEqual(secrets.values[-1], ("source", "{}"))
