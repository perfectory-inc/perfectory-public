"""The restore drill's content check (restore_validation.py).

What failing this prevents: a monthly restore that AWS Backup calls COMPLETED while the copy holds no table, or cannot be
logged in to, passing as a backup we can come back from; and a check that stops without a verdict on the job.
"""

import base64
import collections
import json
import pathlib
import shutil
import subprocess
import sys
import unittest

PLATFORM = pathlib.Path(__file__).resolve().parents[1].parent
sys.path.insert(0, str(PLATFORM / "orchestration" / "foundation_dagster"))
import restore_validation  # noqa: E402

DETAIL = {"restoreJobId": "job-1", "sourceResourceArn": "arn:aws:rds:ap-northeast-2:000000000000:db:synthetic-db",
          "createdResourceArn": "arn:aws:rds:ap-northeast-2:000000000000:db:awsbackup-restore-test-1"}
EXPECTED = {"synthetic-db": ["alpha", "beta"]}
MASTER = "synthetic-master-key-of-32-chars"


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

    def get_secret_value(self, SecretId, VersionStage="AWSCURRENT"):
        if SecretId == "master":
            return {"SecretString": json.dumps({"masterkey": MASTER})}
        if VersionStage not in self.stages:
            raise self.exceptions.ResourceNotFoundException()
        return {"SecretString": json.dumps({"username": "admin", "password": self.stages[VersionStage]})}


class FakeConnection:
    def __init__(self, row, asked):
        self.row, self.every = row, asked

    def cursor(self):
        return self

    def __enter__(self):
        return self

    def __exit__(self, *_):
        return False

    def execute(self, query):
        self.asked = query
        self.every.append(query)

    def fetchone(self):
        return self.row[self.asked] if isinstance(self.row, dict) else self.row

    def close(self):
        pass


def connector(snapshot_password, rows):
    """A copy whose databases are their owners' alone (`<database>_owner`): each opens once the master took its owner."""
    owners = {restore_validation.OWNER.format(name): (f"{name}_owner",) for name in rows}
    asked = []

    def connect(dbname, password, **_):
        if password != snapshot_password:
            raise ValueError("password authentication failed")
        if dbname == "postgres":
            return FakeConnection(collections.defaultdict(lambda: None, owners), asked)
        if f"GRANT {dbname}_owner TO CURRENT_USER WITH INHERIT TRUE" not in asked:
            raise ValueError(f"permission denied for database {dbname}")
        return FakeConnection(rows[dbname], asked)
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


def run(stages, password, rows, expected=EXPECTED, canary=None, opens=None, masterkey=None, sign_in="exit 0", catalog=None):
    backup = FakeBackup()
    env = {"RESTORE_EXPECTED_DATABASES": json.dumps(expected)}
    if canary:
        env["RESTORE_CANARY"] = json.dumps(canary)
    if masterkey:
        env["RESTORE_MASTERKEY"] = json.dumps(masterkey)
    if catalog:
        env["RESTORE_CATALOG"] = json.dumps(catalog)
    code = restore_validation.main(["restore_validation.py", json.dumps({**DETAIL, "signIn": sign_in})], env=env,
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


class TheCatalogsCopySaysHowManyTablesItLists(unittest.TestCase):
    CATALOG = {"instance": "synthetic-db", "database": "beta"}

    def drill(self, listed, catalog=CATALOG):
        return run({"AWSCURRENT": "now"}, "now", {"alpha": (3, 10), "beta": {
            restore_validation.TABLES: (1, 2), restore_validation.LISTED: (listed,)}}, catalog=catalog)

    def test_the_number_is_in_the_verdict(self):
        code, result = self.drill(7)
        self.assertEqual((code, result["ValidationStatus"]), (0, "SUCCESSFUL"))
        self.assertIn("7 tables listed", result["ValidationStatusMessage"])

    def test_a_catalog_that_lists_none_fails(self):
        code, result = self.drill(0)
        self.assertEqual((code, result["ValidationStatus"]), (1, "FAILED"))
        self.assertIn("beta lists no table", result["ValidationStatusMessage"])

    def test_another_instances_copy_is_not_asked(self):
        code, result = self.drill(0, {**self.CATALOG, "instance": "other"})
        self.assertEqual((code, result["ValidationStatus"]), (0, "SUCCESSFUL"))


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
            self.assertEqual(command, ["/opt/foundation-platform/servers/foundation-member-api", "check-canary"])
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


def sealed(key, plain):
    iv = b"0123456789abcdef"
    return iv + subprocess.run(["openssl", "enc", "-e", "-aes-256-cfb", "-K", key.hex(), "-iv", iv.hex()], input=plain,
                               stdout=subprocess.PIPE, check=True).stdout


@unittest.skipUnless(shutil.which("openssl"), "no openssl here")
class TheMasterKeyOpensThePlatformsCopy(unittest.TestCase):
    HELD = {"instance": "synthetic-db", "database": "beta", "secret": "master"}

    def drill(self, master, held=HELD, opens=subprocess.run, sign_in="exit 0"):
        own_key = bytes(range(200, 232))
        signing = (base64.urlsafe_b64encode(sealed(master.encode(), own_key)).decode(),
                   base64.b64encode(sealed(own_key, b'{"kty": "RSA"}')).decode())
        rows = {"alpha": (3, 10),
                "beta": {restore_validation.TABLES: (1, 2), restore_validation.SIGNING_KEY: signing}}
        return run({"AWSCURRENT": "now"}, "now", rows, masterkey=held, opens=opens, sign_in=sign_in)

    def test_the_key_that_opens_the_copy_is_part_of_a_pass(self):
        code, result = self.drill(MASTER)
        self.assertEqual((code, result["ValidationStatus"]), (0, "SUCCESSFUL"))
        self.assertIn("master key opens", result["ValidationStatusMessage"])

    def test_another_key_fails_though_the_cipher_refuses_none(self):
        code, result = self.drill("a-master-key-made-a-second-time!")
        self.assertEqual((code, result["ValidationStatus"]), (1, "FAILED"))
        self.assertIn("the master key does not open beta", result["ValidationStatusMessage"])

    def test_a_zitadel_that_did_not_sign_in_fails_though_the_key_opens(self):
        for ended in ("exit 6", "States.TaskFailed", "not run", None):
            code, result = self.drill(MASTER, sign_in=ended)
            self.assertEqual((code, result["ValidationStatus"]), (1, "FAILED"))
            self.assertIn(f"did not sign in on the copy: {ended}", result["ValidationStatusMessage"])

    def test_a_failing_openssl_never_puts_the_key_in_the_verdict(self):
        code, result = self.drill(MASTER, opens=lambda command, **_: subprocess.CompletedProcess(command, 1, b""))
        self.assertEqual((code, result["ValidationStatus"]), (1, "FAILED"))
        self.assertNotIn(MASTER.encode().hex(), result["ValidationStatusMessage"])
        self.assertNotIn(MASTER, result["ValidationStatusMessage"])

    def test_another_instances_copy_reads_no_key(self):
        code, result = self.drill(MASTER, held={**self.HELD, "instance": "catalog", "secret": "absent"})
        self.assertEqual((code, result["ValidationStatus"]), (0, "SUCCESSFUL"))
        self.assertNotIn("master key", result["ValidationStatusMessage"])


if __name__ == "__main__":
    unittest.main()
