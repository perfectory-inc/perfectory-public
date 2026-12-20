"""The restore drill's content check (restore_validation.py).

What failing this prevents: a monthly restore that AWS Backup calls COMPLETED while the copy holds no table, or cannot be
logged in to, passing as a backup we can come back from; and a check that stops without a verdict on the job.
"""

import json
import pathlib
import sys
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
sys.path.insert(0, str(PLATFORM / "orchestration" / "foundation_dagster"))
import restore_validation  # noqa: E402

DETAIL = {"restoreJobId": "job-1", "sourceResourceArn": "arn:aws:rds:ap-northeast-2:000000000000:db:synthetic-db",
          "createdResourceArn": "arn:aws:rds:ap-northeast-2:000000000000:db:awsbackup-restore-test-1"}
EXPECTED = {"synthetic-db": ["alpha", "beta"]}


class FakeRds:
    def describe_db_instances(self, DBInstanceIdentifier):
        if DBInstanceIdentifier == "synthetic-db":
            return {"DBInstances": [{"MasterUserSecret": {"SecretArn": "secret"}}]}
        assert DBInstanceIdentifier == "awsbackup-restore-test-1"
        return {"DBInstances": [{"Endpoint": {"Address": "copy.invalid", "Port": 5432}}]}


class FakeSecrets:
    class exceptions:
        class ResourceNotFoundException(Exception):
            pass

    def __init__(self, stages):
        self.stages = stages

    def get_secret_value(self, SecretId, VersionStage):
        if VersionStage not in self.stages:
            raise self.exceptions.ResourceNotFoundException()
        return {"SecretString": json.dumps({"username": "admin", "password": self.stages[VersionStage]})}


class FakeConnection:
    def __init__(self, row):
        self.row = row

    def cursor(self):
        return self

    def __enter__(self):
        return self

    def __exit__(self, *_):
        return False

    def execute(self, _query):
        pass

    def fetchone(self):
        return self.row

    def close(self):
        pass


def connector(snapshot_password, rows):
    def connect(dbname, password, **_):
        if password != snapshot_password:
            raise ValueError("password authentication failed")
        return FakeConnection(rows[dbname])
    return connect


class FakeBackup:
    def __init__(self):
        self.results = []

    def put_restore_validation_result(self, **result):
        self.results.append(result)


class FakeBoto:
    def __init__(self, secrets, backup):
        self.clients = {"rds": FakeRds(), "secretsmanager": secrets, "backup": backup}

    def client(self, name):
        return self.clients[name]


def run(stages, password, rows, expected=EXPECTED, canary=None, opens=None):
    backup = FakeBackup()
    env = {"RESTORE_EXPECTED_DATABASES": json.dumps(expected)}
    if canary:
        env["RESTORE_CANARY"] = json.dumps(canary)
    code = restore_validation.main(["restore_validation.py", json.dumps(DETAIL)], env=env,
                                   boto3=FakeBoto(FakeSecrets(stages), backup), connect=connector(password, rows),
                                   run=opens or CheckCanary(password))
    [result] = backup.results
    return code, result


class CheckCanary:
    """foundation-member-api check-canary: opens the canary when the copy takes the password it is given."""

    def __init__(self, snapshot_password, opened=True):
        self.snapshot_password, self.opened, self.calls = snapshot_password, opened, []

    def __call__(self, command, env, **_):
        self.calls.append((command, env))
        ok = self.opened and env["PGPASSWORD"] == self.snapshot_password
        out = json.dumps({"canary": "opened"}) + "\n" if ok else ""
        return type("Done", (), {"returncode": 0 if ok else 1, "stdout": out})()


class TheVerdictIsOnTheJob(unittest.TestCase):
    def test_every_expected_database_with_rows_passes(self):
        code, result = run({"AWSCURRENT": "now"}, "now", {"alpha": (3, 10), "beta": (1, 2)})
        self.assertEqual((code, result["RestoreJobId"], result["ValidationStatus"]), (0, "job-1", "SUCCESSFUL"))
        self.assertIn("alpha 3 tables ~10 rows", result["ValidationStatusMessage"])

    def test_the_snapshots_password_may_be_the_previous_version(self):
        code, result = run({"AWSCURRENT": "now", "AWSPREVIOUS": "then"}, "then", {"alpha": (3, 10), "beta": (1, 2)})
        self.assertEqual((code, result["ValidationStatus"]), (0, "SUCCESSFUL"))

    def test_an_empty_database_fails(self):
        code, result = run({"AWSCURRENT": "now"}, "now", {"alpha": (3, 10), "beta": (0, 0)})
        self.assertEqual((code, result["ValidationStatus"]), (1, "FAILED"))
        self.assertIn("empty beta", result["ValidationStatusMessage"])

    def test_a_copy_no_login_opens_fails(self):
        code, result = run({"AWSCURRENT": "now"}, "other", {"alpha": (3, 10), "beta": (1, 2)})
        self.assertEqual((code, result["ValidationStatus"]), (1, "FAILED"))
        self.assertIn("no login", result["ValidationStatusMessage"])

    def test_an_instance_nobody_declared_fails(self):
        code, result = run({"AWSCURRENT": "now"}, "now", {}, expected={})
        self.assertEqual((code, result["ValidationStatus"]), (1, "FAILED"))


class TheCanaryOpensInThePlatformsCopy(unittest.TestCase):
    CANARY = {"instance": "synthetic-db", "database": "beta"}
    ROWS = {"alpha": (3, 10), "beta": (1, 2)}

    def test_the_canary_opening_is_part_of_a_pass_and_its_password_is_never_in_the_url(self):
        opens = CheckCanary("then")
        code, result = run({"AWSCURRENT": "now", "AWSPREVIOUS": "then"}, "then", self.ROWS, canary=self.CANARY,
                           opens=opens)
        self.assertEqual((code, result["ValidationStatus"]), (0, "SUCCESSFUL"))
        self.assertIn("canary opened", result["ValidationStatusMessage"])
        for command, env in opens.calls:
            self.assertEqual(command, ["/opt/foundation-platform/release/foundation-member-api", "check-canary"])
            url = env["FOUNDATION_PLATFORM_MEMBER_API_DATABASE_URL"]
            self.assertTrue(url.startswith("postgres://admin@copy.invalid:5432/beta?"), url)
            self.assertNotIn(env["PGPASSWORD"], url)

    def test_a_canary_that_does_not_open_fails_the_restore(self):
        code, result = run({"AWSCURRENT": "now"}, "now", self.ROWS, canary=self.CANARY,
                           opens=CheckCanary("now", opened=False))
        self.assertEqual((code, result["ValidationStatus"]), (1, "FAILED"))
        self.assertIn("canary", result["ValidationStatusMessage"])

    def test_another_instances_copy_runs_no_canary(self):
        opens = CheckCanary("now")
        code, result = run({"AWSCURRENT": "now"}, "now", self.ROWS, canary={"instance": "catalog", "database": "beta"},
                           opens=opens)
        self.assertEqual((code, result["ValidationStatus"], opens.calls), (0, "SUCCESSFUL", []))


if __name__ == "__main__":
    unittest.main()
