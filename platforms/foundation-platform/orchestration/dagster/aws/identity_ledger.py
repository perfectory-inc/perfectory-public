"""The identity ledger's move to AWS, its first half on AWS (owner D2 2026-12-08, root ADR-0644 2026-12-09 addendum).

The host's job bronze_ledger_export dumps the identity database's ledger once (scripts/ops/identity-ledger-export.sh):
`<LEDGER_EXPORTS><date>-identity-ledger.dump`, `pg_dump --data-only --format=custom` of the tables in `TABLES`, and
`<same>.counts.json`, each table's rows counted before and after the dump (they matched, or nothing was written). The
staff sessions and revoked token ids stay behind: they belong to the old Zitadel's tokens.

`fetch` copies the export infra/aws/identity-ledger.tf names into the one-off task's volume, checked, for the restore
container (pg_restore and psql, which this image lacks) to restore, count and re-link. It reads through the ledger
import's alias of the credential vendor, whose grant is read-only on the exports (infra/aws/collect.tf vendor_lanes).

The restore runs what the dump holds as the identity migrator, the tables' owner, and the exports' prefix is written
with the host's lakehouse writer key, which other host jobs hold too. So the dump passes only when its sha256 is the
one the stack pins beside its name (read from the export and reviewed in the window's change): any other bytes fail
here. The counts are not pinned: changed counts only make the restore's comparison fail.
"""

import datetime
import hashlib
import json
import pathlib
import re
import sys

from collect_lane import LEDGER_EXPORTS, LEDGER_IMPORT, RunFailed, contract, object_store, vended, vendor_function

# The ledger's tables, in the order their references need (staff_role names a staff member, a grant record a principal).
TABLES = ("staff", "staff_role", "service_principal", "service_capability_grant_record", "outbox_event")
NAME = re.compile(r"^[0-9]{4}-[0-9]{2}-[0-9]{2}-identity-ledger$")
SHA256 = re.compile(r"^[0-9a-f]{64}$")
DUMP = "identity-ledger.dump"
COUNTS = "counts.json"


def checked_counts(document):
    """The export's counts, as the restore compares them: every table once, each a whole number, one staff member (the
    owner, whom the restore re-links to the new Zitadel; owner D2: one staff subject)."""
    counts = document.get("tables") if isinstance(document, dict) else None
    if not isinstance(counts, dict) or set(counts) != set(TABLES):
        raise RunFailed(f"the export's counts name {sorted(counts or {})}, not the ledger's tables {sorted(TABLES)}")
    for table in TABLES:
        if type(counts[table]) is not int or counts[table] < 0:
            raise RunFailed(f"the export's count of {table} is {counts[table]!r}, not a whole number")
    if counts["staff"] != 1:
        raise RunFailed(f"the export holds {counts['staff']} staff members; the move re-links exactly one, the owner")
    return {table: counts[table] for table in TABLES}


def fetch(name, sha256, into, lambda_client, run_id, store_factory=object_store):
    """The export `name`, whose dump's digest is `sha256`, into directory `into` (`DUMP`, and `COUNTS` as {table: rows}
    in `TABLES` order). Returns the counts; RunFailed on a malformed name, digest or export, on a dump that is not the
    pinned one, or when the export is not there."""
    if not NAME.match(name):
        raise RunFailed(f"{name!r} is not an identity ledger export's name (<date>-identity-ledger)")
    if not SHA256.match(sha256):
        raise RunFailed(f"{sha256!r} is not a sha256 digest: the stack pins the dump's digest beside its name")
    credentials = vended(lambda_client, vendor_function(contract()), LEDGER_IMPORT, run_id)
    reader = credentials.get("reader")
    if not reader:
        raise RunFailed(f"the vendor gave {LEDGER_IMPORT} no read credential on {LEDGER_EXPORTS}")
    store = store_factory({**credentials, "writer": reader})
    bucket = credentials["bucket"]

    def read(key):
        try:
            return store.get_object(Bucket=bucket, Key=key)["Body"].read()
        except Exception as error:
            if type(error).__name__ == "NoSuchKey" or "NoSuchKey" in str(error):
                raise RunFailed(f"no {key}: the host job bronze_ledger_export writes it") from None
            raise

    counts = checked_counts(json.loads(read(f"{LEDGER_EXPORTS}{name}.counts.json")))
    dump = read(f"{LEDGER_EXPORTS}{name}.dump")
    digest = hashlib.sha256(dump).hexdigest()
    if digest != sha256:
        raise RunFailed(f"{LEDGER_EXPORTS}{name}.dump has sha256 {digest}, not the pinned {sha256}: nothing restored")
    if not dump.startswith(b"PGDMP"):
        raise RunFailed(f"{LEDGER_EXPORTS}{name}.dump is not a pg_dump custom-format archive")
    into = pathlib.Path(into)
    (into / DUMP).write_bytes(dump)
    (into / COUNTS).write_text(json.dumps(counts), encoding="utf-8")
    return counts


if __name__ == "__main__":
    import boto3

    if len(sys.argv) != 5 or sys.argv[1] != "fetch":
        sys.exit(f"usage: {sys.argv[0]} fetch <date>-identity-ledger <dump sha256> <directory>")
    _run = datetime.datetime.now(datetime.timezone.utc).strftime("identity-ledger-%Y%m%dT%H%M%SZ")
    _counts = fetch(sys.argv[2], sys.argv[3], sys.argv[4], boto3.client("lambda", region_name=contract()["region"]), _run)
    print(f"identity-ledger: fetched {sys.argv[2]}: " + " ".join(f"{table}={rows}" for table, rows in _counts.items()))
