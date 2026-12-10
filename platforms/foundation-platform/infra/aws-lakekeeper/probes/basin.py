"""The Basin table each by-PNU bake lane still serves (root ADR-0564 §6-5, 2026-12-10 addendum; coordinator option B).

A lane switching tables bakes its first whole generation from its Lakekeeper table while its packs answer from a
table on Basin, frozen since the move. Its content check attributes each document that changes to its Gold rows, so
the bake reads the served Basin table at the snapshot its packs reflect. Basin gives each table a path of its own ids
(naming.contract.json: `__r2_data_catalog/` is never addressed by path), and only its catalog maps a name to it.
This task holds that catalog's token (the warehouse credential, under the reconciler's execution role) and the bake
lanes never do: it resolves, and the credential vendor (infra/aws/r2-vend) mints each lane read-only on its own
table's prefix alone.

`served-tables`: for every bake lane (BASIN_LANES, generated from the contract by basin.tf: its served state's key
and the table it bakes now), its served state from R2. A lane whose packs answer from another table than its own, at
a snapshot Basin's table of that name holds, is written to the SSM parameter BASIN_PARAMETER as
{lane: {table, snapshot, prefix, metadata_location}}. Nothing is written when a check fails: a snapshot the served
table does not hold, or a table outside `__r2_data_catalog/`. A served table Basin no longer holds (load-table 404)
leaves its lane out and fails nothing: that lane's takeover cannot be explained and stops at its own bake (a run on
Lakekeeper that names no Basin table is refused, section_packs/takeover.rs), while every other lane is written and
the deploy goes on (2026-12-10: the sub-parcels and building-permits packs were baked from Spark tables Basin had
dropped since 11-26, and the apply of lakekeeper-prod failed on them).

The served state is the lane's own object, which the lane writes, so what it names is checked before any lane is
minted on it (least privilege: no lane reads another lane's table): a name is a Gold table's (`gold.<identifier>`),
it is no lane's own table, and no two lanes name the same one. The contract keeps no list of the old names (a renamed
versions table left none behind), so these checks are what holds; a lane that rewrote its state would still need an
apply of this stack before its entry changed. Basin is frozen, so a location cannot drift; this runs when its
task definition changes (the lanes or the code). It goes with Basin at A9 (root ADR-0624): CI fails while it is
declared after Basin is off (orchestration/tests/test_basin_served_reads.py).

Environment: the probes' own (common.py), R2_CREDENTIAL, BASIN_LANES, BASIN_PARAMETER, REGION.
"""

import functools
import json
import os
import re
import sys

import boto3

from common import FAILED, basin, basin_load, check, emit, run, warehouse

BASIN_PREFIX = "__r2_data_catalog/"
# A Gold table's name as the lane's served state may give it.
GOLD_TABLE = re.compile(r"gold\.[a-z][a-z0-9_]*")


def served_section_packs(objects, bucket, key):
    """The `section_packs` block of the lane's served manifest; None when the lane serves none yet."""
    try:
        body = objects.get_object(Bucket=bucket, Key=key)["Body"].read()
    except objects.exceptions.NoSuchKey:
        return None
    return json.loads(body).get("section_packs")


# A served table's load: one Basin no longer holds is noted, not failed (served_basin_table).
LOAD_SERVED = functools.partial(basin_load, absent_ok=True)


def served_basin_table(job, lane, packs, bucket, load=LOAD_SERVED):
    """The lane's entry when its packs answer from a Basin table other than its own, else None: also when Basin no
    longer holds that table, which `load` notes without failing (the lane's takeover stops at its bake)."""
    table, snapshot = packs["gold_table"], str(packs["reflected_gold_iceberg_snapshot_id"])
    if table == lane["table"]:
        emit(note="serves its own table", job=job, table=table)
        return None
    if not check("the served table is a Gold table's name", True,
                 isinstance(table, str) and GOLD_TABLE.fullmatch(table) is not None, job=job):
        return None
    failed = len(FAILED)
    loaded = load(table)
    if loaded is None:
        if len(FAILED) == failed:
            emit(note="left out: Basin no longer holds the table its packs serve, so its takeover cannot be explained",
                 job=job, table=table, snapshot=snapshot)
        return None
    metadata = loaded["metadata"]
    held = {str(entry["snapshot-id"]) for entry in metadata.get("snapshots") or []}
    if not check("the snapshot the packs reflect is Basin's", True, snapshot in held, job=job, table=table):
        return None
    root = f"s3://{bucket}/"
    location = metadata["location"].rstrip("/") + "/"
    if not check("the table lies under Basin's prefix", True, location.startswith(root + BASIN_PREFIX), job=job,
                 table=table):
        return None
    emit(note="serves a Basin table", job=job, table=table, snapshot=snapshot)
    return {"table": table, "snapshot": snapshot, "prefix": location[len(root):],
            "metadata_location": loaded["metadata-location"]}


def no_other_lanes(lanes, served):
    """Each served table is no lane's own and is named by one lane alone; a failed check for each one that is."""
    own = {lane["table"] for lane in lanes.values()}
    named = {}
    for job, entry in served.items():
        named.setdefault(entry["table"], []).append(job)
    for table, jobs in sorted(named.items()):
        check("the served table is no lane's own", False, table in own, table=table, jobs=jobs)
        check("one lane names the served table", 1, len(jobs), table=table, jobs=jobs)


def step_served_tables():
    basin()
    account, access_key, secret_key = os.environ["R2_CREDENTIAL"].split(":")[:3]
    objects = boto3.client("s3", endpoint_url=f"https://{account}.r2.cloudflarestorage.com", region_name="auto",
                           aws_access_key_id=access_key, aws_secret_access_key=secret_key)
    bucket = warehouse()["bucket"]
    lanes = json.loads(os.environ["BASIN_LANES"])
    served = {}
    for job, lane in sorted(lanes.items()):
        packs = served_section_packs(objects, bucket, lane["manifest"])
        if packs is None:
            emit(note="serves no section packs", job=job)
            continue
        entry = served_basin_table(job, lane, packs, bucket)
        if entry is not None:
            served[job] = entry
    no_other_lanes(lanes, served)
    if FAILED:
        return
    parameter = os.environ["BASIN_PARAMETER"]
    boto3.client("ssm", region_name=os.environ["REGION"]).put_parameter(
        Name=parameter, Value=json.dumps(served, sort_keys=True, separators=(",", ":")), Type="String",
        Tier="Intelligent-Tiering", Overwrite=True)
    emit(note="written", parameter=parameter, lanes=sorted(served))


if __name__ == "__main__":
    sys.exit(run({"served-tables": step_served_tables}, sys.argv[1:]))
