"""A ledger's move to AWS by dump and restore, its first half on AWS (config/ledger-dumps.contract.json, W130): the
identity ledger (owner D2 2026-12-08, root ADR-0644 2026-12-09 addendum) and the audit chain (W130 P3 with W136).

The host's job bronze_ledger_export dumped each ledger once, in its window, before it retired with the host (W136):
`<LEDGER_EXPORTS><date>-<ledger>.dump`, `pg_dump --data-only --format=custom` of the contract's tables, and
`<same>.counts.json`, each table's rows and the contract's facts, taken before and after the dump (they matched, or
nothing was written).

`fetch` copies the export a stack names into a one-off task's volume, checked, for the restore container (pg_restore and
psql, which this image lacks) to restore and compare: `<ledger>.dump`, `counts.json` ({table: rows}) and
`facts.json` ({fact: value}). It reads through the ledger import's alias of the credential vendor, whose grant is
read-only on the exports (infra/aws/collect.tf vendor_lanes).

The restore runs what the dump holds as the tables' owner, and the exports' prefix is written with the host's lakehouse
writer key, which other host jobs hold too. So the dump passes only when its sha256 is the one the stack pins beside its
name (read from the export and reviewed in the window's change): any other bytes fail here. Counts and facts are not
pinned: changed ones only make the restore's comparison fail.
"""

import datetime
import hashlib
import json
import pathlib
import re
import sys

from foundation_dagster.collect_lane import LEDGER_EXPORTS, LEDGER_IMPORT, PLATFORM_ROOT, RunFailed, contract, object_store, vended, vendor_function

LEDGER_DUMPS = PLATFORM_ROOT / "config" / "ledger-dumps.contract.json"
SHA256 = re.compile(r"^[0-9a-f]{64}$")
COUNTS = "counts.json"
FACTS = "facts.json"


def ledgers():
    """The contract's ledgers, by name."""
    return json.loads(LEDGER_DUMPS.read_text(encoding="utf-8"))["dumps"]


def checked(ledger, document):
    """The export's counts and facts, as the restore compares them: every table of the ledger once, each a whole number
    (the exact ones the contract fixes), and every fact once. An export of the identity ledger's first form
    (`tables` at the top, 2026-12-09) has no facts."""
    spec = ledgers()[ledger]
    counted = document.get("counted", document) if isinstance(document, dict) else None
    counts = counted.get("tables") if isinstance(counted, dict) else None
    facts = counted.get("facts", {}) if isinstance(counted, dict) else None
    tables = tuple(spec["tables"])
    if not isinstance(counts, dict) or set(counts) != set(tables):
        raise RunFailed(f"the export's counts name {sorted(counts or {})}, not {ledger}'s tables {sorted(tables)}")
    for table in tables:
        if type(counts[table]) is not int or counts[table] < 0:
            raise RunFailed(f"the export's count of {table} is {counts[table]!r}, not a whole number")
    for table, rows in spec["exact_counts"].items():
        if counts[table] != rows:
            raise RunFailed(f"the export holds {counts[table]} rows of {table}, not {rows}: {spec['exact_counts_reason']}")
    if not isinstance(facts, dict) or set(facts) != set(spec["facts"]):
        raise RunFailed(f"the export's facts name {sorted(facts or {})}, not {ledger}'s {sorted(spec['facts'])}")
    return {table: counts[table] for table in tables}, facts


def fetch(ledger, name, sha256, into, lambda_client, run_id, store_factory=object_store):
    """The export `name` of ledger `ledger`, whose dump's digest is `sha256`, into directory `into`. Returns its counts
    ({table: rows} in the contract's order); RunFailed on an unknown ledger, a malformed name, digest or export, a dump
    that is not the pinned one, or an export not there."""
    if ledger not in ledgers():
        raise RunFailed(f"{ledger!r} is not a ledger of {LEDGER_DUMPS.name}")
    if not re.fullmatch(rf"[0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}}-{re.escape(ledger)}", name):
        raise RunFailed(f"{name!r} is not an export's name of {ledger} (<date>-{ledger})")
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
                raise RunFailed(f"no {key}: the host job bronze_ledger_export that wrote the exports retired (W136)") from None
            raise

    counts, facts = checked(ledger, json.loads(read(f"{LEDGER_EXPORTS}{name}.counts.json")))
    dump = read(f"{LEDGER_EXPORTS}{name}.dump")
    digest = hashlib.sha256(dump).hexdigest()
    if digest != sha256:
        raise RunFailed(f"{LEDGER_EXPORTS}{name}.dump has sha256 {digest}, not the pinned {sha256}: nothing restored")
    if not dump.startswith(b"PGDMP"):
        raise RunFailed(f"{LEDGER_EXPORTS}{name}.dump is not a pg_dump custom-format archive")
    into = pathlib.Path(into)
    (into / f"{ledger}.dump").write_bytes(dump)
    (into / COUNTS).write_text(json.dumps(counts), encoding="utf-8")
    (into / FACTS).write_text(json.dumps(facts), encoding="utf-8")
    return counts


if __name__ == "__main__":
    import boto3

    if len(sys.argv) != 6 or sys.argv[1] != "fetch":
        sys.exit(f"usage: {sys.argv[0]} fetch <ledger> <date>-<ledger> <dump sha256> <directory>")
    _ledger = sys.argv[2]
    _run = datetime.datetime.now(datetime.timezone.utc).strftime(f"{_ledger}-%Y%m%dT%H%M%SZ")
    _counts = fetch(_ledger, sys.argv[3], sys.argv[4], sys.argv[5],
                    boto3.client("lambda", region_name=contract()["region"]), _run)
    print(f"{_ledger}: fetched {sys.argv[3]}: " + " ".join(f"{table}={rows}" for table, rows in _counts.items()))
