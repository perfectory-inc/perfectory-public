"""The owner's password's move to the AWS Zitadel (config/owner-password-move.contract.json; W130c, coordinator
2026-12-10, root ADR-0644 2026-12-10 addendum 2): the host encrypts the staff person's bcrypt hash to a KMS key's public
half and writes only the ciphertext (scripts/ops/owner-password-export.sh); the AWS one-off checks the pinned digest,
decrypts, sets it as the owner's password and deletes the ciphertext (owner_password.py, infra/aws/owner-password.tf).
Nothing runs before the contract holds the public key and the stack pins an export."""

import hashlib
import io
import json
import pathlib
import sys
import unittest
import urllib.error

from aws_stack import blocks, body, references, statements

PLATFORM = pathlib.Path(__file__).resolve().parents[2]
sys.path.insert(0, str(PLATFORM / "orchestration" / "dagster" / "aws"))
import collect_lane  # noqa: E402
import owner_password  # noqa: E402

EXPORT_SCRIPT = PLATFORM / "scripts" / "ops" / "owner-password-export.sh"
BRONZE_EXPORT = PLATFORM / "scripts" / "ops" / "bronze-ledger-export.sh"
SPEC = owner_password.move()
NAME = "2026-12-10-owner-password"
KEY = f"{SPEC['prefix']}{NAME}.bin"
CIPHERTEXT = b"\x01" * 512
DIGEST = hashlib.sha256(CIPHERTEXT).hexdigest()
# A synthetic bcrypt hash of the right shape (not anyone's).
HASH = "$2a$14$" + "a" * 53
HASH_BYTES = HASH.encode()
ENV = {"ZITADEL_URL": "http://localhost:8080", "ISSUER_HOST": "id.example.test", "ADMIN_TOKEN": "admin-token",
       "OWNER_SUBJECT": "999999999999999999", "OWNER_EMAIL": "owner@example.test"}


class NoSuchKey(Exception):
    pass


class Store:
    def __init__(self, objects):
        self.objects, self.calls = dict(objects), []

    def get_object(self, Bucket, Key):  # noqa: N803
        self.calls.append(("get", Key))
        if Key not in self.objects:
            raise NoSuchKey(Key)
        return {"Body": io.BytesIO(self.objects[Key])}

    def delete_object(self, Bucket, Key):  # noqa: N803
        self.calls.append(("delete", Key))
        self.objects.pop(Key, None)


class Vendor:
    def __init__(self):
        self.calls = []

    def invoke(self, FunctionName, InvocationType, Payload):  # noqa: N803
        self.calls.append(FunctionName)
        answer = {"bucket": "lakehouse", "account_id": "a", "writer": {"access_key_id": "wk", "secret_access_key": "ws",
                                                                         "session_token": "wt"}, "reader": None}
        return {"Payload": io.BytesIO(json.dumps(answer).encode())}


class Kms:
    def __init__(self, plaintext):
        self.plaintext, self.calls = plaintext, []

    def decrypt(self, **arguments):
        self.calls.append(arguments)
        return {"Plaintext": self.plaintext}


class Zitadel:
    def __init__(self, status=200):
        self.status, self.requests = status, []

    def __call__(self, request, timeout):
        self.requests.append(request)
        if self.status != 200:
            raise urllib.error.HTTPError(request.full_url, self.status, "refused", {}, io.BytesIO(request.data))
        return io.BytesIO(b"{}")


class TheSet(unittest.TestCase):
    def run_set(self, objects=None, plaintext=HASH_BYTES, digest=DIGEST, status=200):
        store = Store({KEY: CIPHERTEXT} if objects is None else objects)
        vendor, kms, zitadel = Vendor(), Kms(plaintext), Zitadel(status)
        outcome = owner_password.run(NAME, digest, ENV, vendor, kms, "run-1", store_factory=lambda _: store, urlopen=zitadel)
        return outcome, store, vendor, kms, zitadel

    def test_the_hash_is_set_as_the_owner_s_password_and_then_the_ciphertext_is_deleted(self):
        outcome, store, vendor, kms, zitadel = self.run_set()
        self.assertEqual(outcome, KEY)
        self.assertEqual(vendor.calls, [f"{collect_lane.vendor_function(collect_lane.contract())}:{SPEC['vend_alias']}"])
        self.assertEqual(kms.calls, [{"KeyId": SPEC["key_alias"], "CiphertextBlob": CIPHERTEXT,
                                      "EncryptionAlgorithm": "RSAES_OAEP_SHA_256"}])
        [request] = zitadel.requests
        self.assertEqual((request.get_method(), request.full_url),
                         ("PUT", f"http://localhost:8080/v2/users/human/{ENV['OWNER_SUBJECT']}"))
        self.assertEqual(json.loads(request.data), {"email": {"email": "owner@example.test", "isVerified": True},
                                                    "password": {"hashedPassword": {"hash": HASH, "changeRequired": False}}})
        self.assertEqual(request.get_header("Host"), "id.example.test")
        self.assertEqual(request.get_header("Authorization"), "Bearer admin-token")
        self.assertEqual(store.calls, [("get", KEY), ("delete", KEY)])

    def test_bytes_that_are_not_the_pinned_ones_are_never_decrypted(self):
        with self.assertRaisesRegex(collect_lane.RunFailed, "not the pinned"):
            self.run_set(digest="0" * 64)

    def test_a_value_that_is_not_a_bcrypt_hash_is_never_set_nor_printed(self):
        for plaintext in (b"not a hash at all", b"\xff\xfe", (HASH + "x").encode()):
            with self.assertRaises(collect_lane.RunFailed) as raised:
                self.run_set(plaintext=plaintext)
            self.assertNotIn(plaintext.decode("latin-1"), str(raised.exception))

    def test_a_refusal_keeps_the_ciphertext_and_names_no_value(self):
        store = Store({KEY: CIPHERTEXT})
        with self.assertRaises(collect_lane.RunFailed) as raised:
            owner_password.run(NAME, DIGEST, ENV, Vendor(), Kms(HASH.encode()), "run-1", store_factory=lambda _: store,
                               urlopen=Zitadel(400))
        self.assertNotIn(HASH, str(raised.exception))
        self.assertEqual(store.calls, [("get", KEY)])

    def test_a_missing_export_names_the_host_job(self):
        with self.assertRaisesRegex(collect_lane.RunFailed, "bronze_ledger_export"):
            self.run_set(objects={})

    def test_a_malformed_pin_or_subject_asks_nothing(self):
        for name, digest, env in (("2026-12-10-identity-ledger", DIGEST, ENV), (NAME, "unset", ENV),
                                  (NAME, DIGEST, {**ENV, "OWNER_SUBJECT": ""}), (NAME, DIGEST, {**ENV, "OWNER_EMAIL": ""}),
                                  (NAME, DIGEST, {**ENV, "OWNER_EMAIL": "two words@example.test"})):
            vendor = Vendor()
            with self.assertRaises(collect_lane.RunFailed):
                owner_password.run(name, digest, env, vendor, Kms(HASH.encode()), "run-1")
            self.assertEqual(vendor.calls, [])


class TheHostHalf(unittest.TestCase):
    def test_nothing_is_exported_before_the_contract_holds_the_public_key(self):
        script = EXPORT_SCRIPT.read_text(encoding="utf-8")
        # The key's public half, committed once the apply made the key (null before: the host exported nothing).
        self.assertRegex(SPEC["public_key"], r"^-----BEGIN PUBLIC KEY-----\n[A-Za-z0-9+/=\n]+-----END PUBLIC KEY-----\n$")
        self.assertLess(script.index("not in its window"), script.index("lakehouse s3api"))

    def test_the_hash_goes_from_psql_into_openssl_alone_and_only_the_ciphertext_is_written(self):
        script = EXPORT_SCRIPT.read_text(encoding="utf-8")
        # KMS's RSAES_OAEP_SHA_256: OAEP with SHA-256 and MGF1 SHA-256.
        self.assertEqual(SPEC["algorithm"], "RSAES_OAEP_SHA_256")
        for option in ("rsa_padding_mode:oaep", "rsa_oaep_md:sha256", "rsa_mgf1_md:sha256"):
            self.assertIn(option, script)
        self.assertIn("""zitadel_sql <<<"SELECT payload->>'encodedHash' ${newest}" | tr -d '\\n' |""", script)
        self.assertEqual(script.count("payload->>'encodedHash' ${newest}"), 1)
        self.assertIn("--if-none-match '*'", script)
        self.assertIn('--key "${prefix}${name}.bin"', script)

    def test_the_host_job_runs_it_and_a_release_that_changes_it_runs_the_job(self):
        self.assertIn("/owner-password-export.sh", BRONZE_EXPORT.read_text(encoding="utf-8"))
        steps = json.dumps(json.loads((PLATFORM / "config" / "deploy-steps.contract.json").read_text(encoding="utf-8")))
        self.assertIn("scripts/ops/owner-password-export.sh", steps)
        self.assertIn("config/owner-password-move.contract.json", steps)


class TheSetOnAws(unittest.TestCase):
    def test_it_runs_once_the_window_pins_an_export_and_only_when_the_pin_changes(self):
        # Both pinned or neither (2026-12-10: the window's one export).
        export, digest = body("local.owner_password_export"), body("local.owner_password_sha256")
        self.assertEqual(export is None, digest is None)
        if export is not None:
            self.assertRegex(export, owner_password.NAME.pattern)
            self.assertRegex(digest, owner_password.SHA256.pattern)
        run = body("terraform_data.owner_password")
        self.assertEqual(run["count"], "${local.identity_runs && local.owner_password_export != null && "
                                       "local.owner_password_sha256 != null ? 1 : 0}")
        self.assertEqual(run["triggers_replace"], {"export": "${local.owner_password_export}",
                                                   "sha256": "${local.owner_password_sha256}"})
        self.assertIn("${terraform_data.identity_config}", run["depends_on"])

    def test_only_the_move_s_role_decrypts_and_only_with_the_contract_s_algorithm(self):
        key = statements("data.aws_iam_policy_document.owner_password_key")["OnlyTheMoveDecrypts"]
        self.assertEqual(key["actions"], ["kms:Decrypt"])
        conditions = {condition["variable"]: condition["values"] for condition in key["condition"]}
        self.assertEqual(conditions["aws:PrincipalArn"],
                         ["arn:aws:iam::${local.contract.account.id}:role/${local.owner_password_role}"])
        self.assertEqual(conditions["kms:EncryptionAlgorithm"], ["${local.owner_password_move.algorithm}"])
        self.assertEqual(body("aws_iam_role.owner_password")["name"], "${local.owner_password_role}")
        self.assertEqual(body("aws_kms_key.owner_password")["key_usage"], "ENCRYPT_DECRYPT")
        role = statements("data.aws_iam_policy_document.owner_password")
        self.assertEqual({sid: statement["resources"] for sid, statement in role.items()}, {
            "AskTheVendorForTheMove": ["${aws_lambda_alias.owner_password.arn}"],
            "DecryptTheMove": ["${aws_kms_key.owner_password.arn}"]})

    def test_the_vendor_s_grant_is_the_move_s_prefix_alone(self):
        self.assertIn("local.owner_password_move.vend_alias", json.dumps(body("local.vendor_lanes")))
        self.assertTrue(SPEC["prefix"].startswith(collect_lane.LEDGER_EXPORTS))

    def test_the_task_runs_its_own_zitadel_and_sets_with_the_admin_token_and_the_owner_s_id(self):
        definitions = body("aws_ecs_task_definition.owner_password")["container_definitions"]
        self.assertIn('{ containerName = "zitadel", condition = "HEALTHY" }', definitions)
        self.assertIn("identity_tokens.arn}:admin::", definitions)
        self.assertIn("identity_results.arn}:owner_subject::", definitions)
        # The owner's address: a secret the stack names and leaves empty (a public repository holds no address).
        self.assertIn('{ name = "OWNER_EMAIL", valueFrom = aws_secretsmanager_secret.owner_email.arn }', definitions)
        self.assertEqual(body("aws_secretsmanager_secret.owner_email")["name"], "${local.owner_password_move.email_secret}")
        self.assertFalse([address for address, _ in blocks() if address.startswith("aws_secretsmanager_secret_version.owner_email")])
        self.assertIn("aws_secretsmanager_secret.owner_email.arn", json.dumps(body("local.identity_execution_secrets")["owner_password"]))
        self.assertIn('"orchestration/dagster/aws/owner_password.py", "set"', definitions)
        for address in ("aws_ecs_task_definition.owner_password", "aws_iam_role.owner_password"):
            self.assertIn("local.identity_runs", references(body(address)), address)


if __name__ == "__main__":
    unittest.main()
