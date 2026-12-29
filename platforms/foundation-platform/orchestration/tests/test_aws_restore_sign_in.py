"""The restore drill's sign-in (restore_sign_in.py; infra/aws restore-sign-in.tf).

What failing this prevents: a copy of the identity database that mails real members or calls out; a drill that passes
though Zitadel signed nothing; and a drill whose Zitadel could open the live database.
"""

import base64
import json
import pathlib
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

import aws_stack

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parents[1] / "foundation_dagster"))
import restore_sign_in as drill  # noqa: E402

TASK = (aws_stack.STACK / "restore-sign-in.tf").read_text(encoding="utf-8")


class Ec2:
    """A security group whose HTTPS way out closes when revoked, unless it is stuck."""

    def __init__(self, stuck=False):
        self.open, self.stuck, self.revoked = True, stuck, []

    def revoke_security_group_egress(self, **asked):
        self.revoked.append(asked)
        self.open = self.stuck

    def reach(self, host, port):
        return port == 5432 if host == "copy.invalid" else self.open and port == 443


def close(ec2, **env):
    return drill.close({"SECURITY_GROUP": "sg-1", "COPY_HOST": "copy.invalid",
                        "WAYS_OUT": json.dumps({"issuer.invalid": [443], "mail.invalid": [443, 587]}), **env},
                       ec2, reach=ec2.reach, wait=lambda _, holds: holds())


class NothingLeavesBeforeZitadelStarts(unittest.TestCase):
    def test_it_shuts_the_one_way_out_and_sees_it_shut(self):
        ec2 = Ec2()
        self.assertEqual(close(ec2), 0)
        [asked] = ec2.revoked
        self.assertEqual(asked["GroupId"], "sg-1")
        # The rule the state machine opens, to the letter: another shape would leave it open.
        opened = aws_stack.stack()["locals"]["restore_sign_in_way_out"]
        self.assertEqual(asked["IpPermissions"], opened)

    def test_a_way_out_that_stays_open_stops_the_drill(self):
        self.assertEqual(close(Ec2(stuck=True)), drill.STILL_OPEN)

    def test_silence_before_the_shutting_proves_nothing(self):
        ec2 = Ec2()
        ec2.open = False
        self.assertEqual((close(ec2), ec2.revoked), (drill.NO_WAY_OUT_BEFORE, []))

    def test_a_copy_that_does_not_answer_stops_the_drill(self):
        self.assertEqual(close(Ec2(), COPY_HOST="another.invalid"), drill.NO_COPY)

    def test_its_group_s_only_standing_way_out_is_the_copy(self):
        rules = [(address, value) for address, value in aws_stack.blocks()
                 if address.startswith("aws_vpc_security_group_") and value.get("security_group_id") == "${aws_security_group.restore_sign_in.id}"]
        self.assertEqual([address for address, _ in rules], ["aws_vpc_security_group_egress_rule.restore_sign_in_copy"])
        self.assertEqual(rules[0][1]["referenced_security_group_id"], "${aws_security_group.restore_drill.id}")
        self.assertNotIn("egress", aws_stack.body("aws_security_group.restore_sign_in"))

    def test_zitadel_waits_for_the_shutting_and_never_has_the_live_database(self):
        containers = TASK[TASK.index("container_definitions"):TASK.index('data "aws_iam_policy_document" "restore_sign_in_launcher"')]
        self.assertEqual(containers.count('{ containerName = "close", condition = "SUCCESS" }'), 2)
        self.assertIn('if each.name != "ZITADEL_DATABASE_POSTGRES_HOST"]', containers)
        # A log driver would hold a container that can no longer send its lines.
        self.assertNotIn("logConfiguration", containers)
        self.assertNotIn("aws_db_instance", containers)

    def test_the_clients_come_as_the_whole_secret(self):
        # By its key the list would come as Go prints it, which is no JSON.
        self.assertIn('{ name = "CLIENTS", valueFrom = aws_secretsmanager_secret.identity_load_clients.arn }', TASK)


@unittest.skipUnless(shutil.which("openssl"), "no openssl here")
class OnlyASignedTokenPasses(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        def text(value):
            return base64.urlsafe_b64encode(value).rstrip(b"=").decode()

        with tempfile.TemporaryDirectory() as directory:
            key = pathlib.Path(directory) / "key.pem"
            subprocess.run(["openssl", "genrsa", "-out", str(key), "2048"], check=True, capture_output=True)
            modulus = subprocess.run(["openssl", "rsa", "-in", str(key), "-noout", "-modulus"], check=True, capture_output=True, text=True).stdout
            signed = text(json.dumps({"alg": "RS256", "kid": "k1"}).encode()) + "." + text(b'{"sub": "load-test-0"}')
            made = subprocess.run(["openssl", "dgst", "-sha256", "-sign", str(key)], input=signed.encode(), check=True, capture_output=True).stdout
        cls.token = f"{signed}.{text(made)}"
        cls.key = {"kty": "RSA", "kid": "k1", "e": "AQAB", "n": text(bytes.fromhex(modulus.strip().split("=", 1)[1]))}

    def prove(self, keys, token_status=200, ready=200):
        answers = {"/debug/ready": (ready, b""), "/oauth/v2/keys": (200, json.dumps({"keys": keys}).encode()),
                   "/oauth/v2/token": (token_status, json.dumps({"access_token": self.token}).encode())}
        env = {"CLIENTS": json.dumps({"token_url": "", "clients": [{"client_id": "load-test-0", "client_secret": "synthetic"}]})}
        return drill.prove(env, asked=lambda _, path, form=None: answers[path], wait=lambda _, holds: holds())

    def test_a_token_its_own_keys_verify_passes(self):
        self.assertEqual(self.prove([self.key]), 0)

    def test_a_signature_no_key_made_fails(self):
        other = {**self.key, "n": self.key["n"][:-6] + "AAAAAQ"}
        for keys in ([], [other], [{**self.key, "kid": "k2"}]):
            self.assertEqual(self.prove(keys), drill.BAD_SIGNATURE)

    def test_a_refused_token_and_a_zitadel_that_never_starts_fail(self):
        self.assertEqual(self.prove([self.key], token_status=500), drill.NO_TOKEN)
        self.assertEqual(self.prove([self.key], ready=0), drill.NOT_READY)


class TheDrillComesBeforeTheVerdict(unittest.TestCase):
    def test_each_step_leads_to_the_next_and_one_that_fails_to_the_check(self):
        source = (aws_stack.STACK / "restore-validation.tf").read_text(encoding="utf-8")
        states = source[source.index("    States = {"):]
        steps = {name: re.search(rf"\n      {name} = {{\n(.*?)\n      }}\n", states, re.S).group(1)
                 for name in ("FindTheCopy", "OpenTheWayOut", "SignIn", "CheckTheCopy")}
        self.assertEqual([re.search(r'^        Next += "(\w+)"', step, re.M).group(1) for step in list(steps.values())[:3]],
                         ["OpenTheWayOut", "SignIn", "CheckTheCopy"])
        for step in ("FindTheCopy", "SignIn"):
            self.assertRegex(steps[step], r"Catch += local\.restore_sign_in_not_run")
        self.assertIn("'signIn': $signIn", steps["CheckTheCopy"])


if __name__ == "__main__":
    unittest.main()
