"""The owner's password moves to the AWS Zitadel once, its AWS half (config/owner-password-move.contract.json; W130c,
coordinator 2026-12-10, root ADR-0644 2026-12-10 addendum 2).

The host's job bronze_ledger_export encrypts the staff ledger's one person's bcrypt hash to the contract's KMS key
(scripts/ops/owner-password-export.sh) and writes only the ciphertext, `<prefix><date>-owner-password.bin`. `set`, the
one-off task infra/aws/owner-password.tf runs beside its own Zitadel, takes the export the stack names by name and
sha256 (the prefix is written with the host's lakehouse writer key, which other host jobs hold too, so other bytes fail
here), decrypts it with kms:Decrypt (the key's policy lets this task's role alone), checks it is a bcrypt hash, sets it
as the AWS owner's password (Zitadel v2 UpdateHumanUser, hashed_password; Zitadel verifies bcrypt) with the owner's
address (the contract's email_secret, set verified), and then deletes the
ciphertext through its own alias of the credential vendor, whose grant is the move's prefix alone. The hash never reaches
a log, an error or a disk: every message here names the export, never the value.
"""

import datetime
import hashlib
import json
import re
import sys
import urllib.error
import urllib.request

from collect_lane import PLATFORM_ROOT, RunFailed, contract, object_store, vended, vendor_function

MOVE = PLATFORM_ROOT / "config" / "owner-password-move.contract.json"
NAME = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}-owner-password$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")
SUBJECT = re.compile(r"^[0-9]+$")
BCRYPT = re.compile(r"^\$2[aby]\$[0-9]{2}\$[./A-Za-z0-9]{53}$")
# One address, no spaces; Zitadel checks the rest.
EMAIL = re.compile(r"^[^@\s]{1,64}@[^@\s]+\.[^@\s]+$")


def move():
    """The contract."""
    return json.loads(MOVE.read_text(encoding="utf-8"))


def decrypted(ciphertext, kms_client, spec):
    """The bcrypt hash the ciphertext holds; RunFailed (without the value) on anything else."""
    plain = kms_client.decrypt(KeyId=spec["key_alias"], CiphertextBlob=ciphertext,
                               EncryptionAlgorithm=spec["algorithm"])["Plaintext"]
    try:
        text = plain.decode("ascii")
    except UnicodeDecodeError:
        text = ""
    if not BCRYPT.match(text):
        raise RunFailed("the decrypted export is not a bcrypt hash: nothing set")
    return text


def set_owner(zitadel_url, issuer_host, token, subject, encoded, email, urlopen=urllib.request.urlopen):
    """Sets `encoded` as user `subject`'s password, no change required, and `email` as its address, verified (no
    code is sent). Zitadel finds its instance by the issuer's host, as Login V2 calls it in the service's task
    (CUSTOM_REQUEST_HEADERS)."""
    body = json.dumps({"email": {"email": email, "isVerified": True},
                       "password": {"hashedPassword": {"hash": encoded, "changeRequired": False}}}).encode()
    request = urllib.request.Request(f"{zitadel_url}/v2/users/human/{subject}", data=body, method="PUT",
                                     headers={"Authorization": f"Bearer {token}", "Content-Type": "application/json",
                                              "Host": issuer_host, "X-Forwarded-Proto": "https"})
    try:
        with urlopen(request, timeout=30) as response:
            response.read()
    except urllib.error.HTTPError as error:
        # Not the body: a validation error may quote the request.
        raise RunFailed(f"Zitadel refused the owner's password and address: HTTP {error.code}") from None


def run(name, sha256, env, lambda_client, kms_client, run_id, store_factory=object_store, urlopen=urllib.request.urlopen):
    """Sets the export `name` (pinned by `sha256`) as the owner's password and deletes it. Returns its key."""
    if not NAME.match(name):
        raise RunFailed(f"{name!r} is not an export's name (<date>-owner-password)")
    if not SHA256.match(sha256):
        raise RunFailed(f"{sha256!r} is not a sha256 digest: the stack pins the export's digest beside its name")
    if not SUBJECT.match(env["OWNER_SUBJECT"]):
        raise RunFailed("the identity results' owner_subject is not a Zitadel user id")
    if not EMAIL.match(env.get("OWNER_EMAIL", "")):
        raise RunFailed("the owner's address (contract email_secret) is empty or not one address: nothing set")
    spec = move()
    credentials = vended(lambda_client, vendor_function(contract()), spec["vend_alias"], run_id)
    if not credentials.get("writer"):
        raise RunFailed(f"the vendor gave {spec['vend_alias']} no credential on {spec['prefix']}")
    store = store_factory(credentials)
    bucket, key = credentials["bucket"], f"{spec['prefix']}{name}.bin"
    try:
        ciphertext = store.get_object(Bucket=bucket, Key=key)["Body"].read()
    except Exception as error:
        if type(error).__name__ == "NoSuchKey" or "NoSuchKey" in str(error):
            raise RunFailed(f"no {key}: the host job bronze_ledger_export writes it, and a set deletes it") from None
        raise
    digest = hashlib.sha256(ciphertext).hexdigest()
    if digest != sha256:
        raise RunFailed(f"{key} has sha256 {digest}, not the pinned {sha256}: nothing set")
    encoded = decrypted(ciphertext, kms_client, spec)
    set_owner(env["ZITADEL_URL"], env["ISSUER_HOST"], env["ADMIN_TOKEN"], env["OWNER_SUBJECT"], encoded, env["OWNER_EMAIL"],
              urlopen)
    store.delete_object(Bucket=bucket, Key=key)
    return key


if __name__ == "__main__":
    import os

    import boto3

    if len(sys.argv) != 4 or sys.argv[1] != "set":
        sys.exit(f"usage: {sys.argv[0]} set <date>-owner-password <ciphertext sha256>")
    _region = contract()["region"]
    _run = datetime.datetime.now(datetime.timezone.utc).strftime("owner-password-%Y%m%dT%H%M%SZ")
    _key = run(sys.argv[2], sys.argv[3], os.environ, boto3.client("lambda", region_name=_region),
               boto3.client("kms", region_name=_region), _run)
    print(f"owner password: set from {_key}; deleted it")
