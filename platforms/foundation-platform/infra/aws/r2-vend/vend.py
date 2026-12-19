"""The credential vendor (root ADR-0623 §2): the one way an AWS job reaches the lakehouse, the way Lake Formation
or Unity Catalog vend scoped credentials.

This function alone reads the minting token (its own execution role, infra/aws/collect.tf; the token's slot
refuses every other reader). A lane's run invokes it through that lane's alias, which its task role alone may
invoke: the lane is the alias, never the request body (§2-2). One call, `credentials`, with the run's id: R2
temporary credentials, object read-write on the lane's write prefixes (its Bronze and media prefixes and its own
state prefix, infra/aws/collect.tf) and, for a lane that reads another source's objects, object read-only on its
read prefixes, for the platform's one lifetime (CREDENTIAL_TTL_SECONDS). An alias that only reads (the Worker
deploys' smoke in CI, root ADR-0637) gets no writer.

Only the object half is here (coordinator 2026-11-27): no lane reads a table, so there is no `pin` and no catalog
token. Which tables a lane may read, and at which snapshot, waits for the catalog decision (root ADR-0624).

A tile lane (root ADR-0618 2026-12-09 addendum 5) also gets a pair on the tile derivatives bucket (TILE_DERIVATIVES_BUCKET):
read-write and read-only, each on its `tile_prefixes` alone (its unit's releases and its prefix cache), as
`tile_derivatives`. Two pairs, because the publisher holds the release's reader apart from its writer.

A lane that names `whole_buckets` (the production checks' r2-list alone, contract checks.r2_list.whole_buckets) also
gets a read-only credential on each of those other buckets whole, as `whole_buckets`: never a writer there.

A by-PNU bake lane whose packs still answer from a table on Basin (root ADR-0564 §6-5, 2026-12-10 addendum) is also
minted read-only on that one table's prefix, and told its table, snapshot and metadata file as `basin`: the Lakekeeper
stack's resolver writes them to the parameter BASIN_PARAMETER (infra/aws-lakekeeper/basin.tf), the only one of that
stack's parameters this function reads, and only for a lane the package marks `basin_reads`. That goes at A9.

A scope that is empty is refused, never widened to the bucket (§2-3). Before the owner has placed the token the
answer is `{"inert": "<secret>"}`. Each call writes one log line, the lane, the run, the call and the expiry,
never a value (§2-7).
"""

import datetime
import json
import os
import pathlib

import r2_credentials

CALLS = ("credentials",)
# Basin's tables (naming.contract.json r2_data_catalog), until A9.
BASIN_PREFIX = "__r2_data_catalog/"
# The lanes, in the function's own package (infra/aws/collect.tf): data that grows with every lane, past what Lambda's
# 4 KB of environment holds.
LANES_FILE = pathlib.Path(__file__).with_name("lanes.json")


def lanes_of(path=LANES_FILE):
    """{lane: {write_prefixes, read_prefixes, tile_prefixes}} as the package holds them."""
    return json.loads(path.read_text(encoding="utf-8"))


class Refused(Exception):
    """An invocation this function does not serve."""


def secret(client, name):
    """The secret's value, or None while it has none."""
    try:
        return client.get_secret_value(SecretId=name)["SecretString"].strip()
    except client.exceptions.ResourceNotFoundException:
        return None


def lane_of(invoked_function_arn, lanes, asked=None):
    """The lane an invocation is for: the alias it came through (`arn:...:function:<name>:<alias>`)."""
    parts = (invoked_function_arn or "").split(":")
    alias = parts[7] if len(parts) == 8 else None
    if not alias or alias == "$LATEST" or alias not in lanes:
        raise Refused("invoked without a lane's alias")
    if asked not in (None, alias):
        raise Refused(f"the alias is {alias}, the request names {asked}")
    return alias


def minting(mint_value):
    """(account id, minting token), or None while it is not placed; and what is missing."""
    if not mint_value:
        return None, "r2-mint-token"
    account, separator, token = mint_value.partition(":")
    if not separator or not account or not token:
        return None, "r2-mint-token (not <account id>:<token>)"
    return (account, token), None


def served_basin_tables(client, name):
    """{lane: its served Basin table} as the resolver wrote them; empty when there is no parameter (Basin off) or none
    was written yet."""
    if not name:
        return {}
    try:
        return json.loads(client.get_parameter(Name=name)["Parameter"]["Value"])
    except client.exceptions.ParameterNotFound:
        return {}


def vend(lane_name, call_name, lanes, bucket, ttl_seconds, mint_value, now=None, call=None, tile_bucket=None,
         basin_tables=None):
    """The answer for one call of lane `lane_name`; `basin_tables` the resolver's, for a lane marked `basin_reads`."""
    if call_name not in CALLS:
        raise Refused(f"no call {call_name!r}: this vendor serves objects only (root ADR-0624 decides tables)")
    lane = lanes[lane_name]
    write_prefixes, read_prefixes = lane.get("write_prefixes") or [], lane.get("read_prefixes") or []
    basin = (basin_tables or {}).get(lane_name) if lane.get("basin_reads") else None
    if basin is not None:
        if not basin.get("prefix", "").startswith(BASIN_PREFIX):
            raise Refused(f"{lane_name}'s served Basin table is not under {BASIN_PREFIX}")
        read_prefixes = [*read_prefixes, basin["prefix"]]
    if not write_prefixes and not read_prefixes:
        raise Refused(f"{lane_name} has no prefix")
    if lane.get("read_tables"):
        raise Refused(f"{lane_name} names tables: the table half waits for the catalog decision (root ADR-0624)")
    held, missing = minting(mint_value)
    if held is None:
        return {"inert": missing}
    account, token = held
    call = call or r2_credentials.cloudflare
    parent = r2_credentials.token_id(token, account, call)
    issued = now or datetime.datetime.now(datetime.timezone.utc)
    expiration = (issued + datetime.timedelta(seconds=ttl_seconds)).strftime("%Y-%m-%dT%H:%M:%SZ")
    writer = (r2_credentials.mint(token, account, bucket, "object-read-write", write_prefixes, ttl_seconds, call, parent)
              if write_prefixes else None)
    reader = (r2_credentials.mint(token, account, bucket, "object-read-only", read_prefixes, ttl_seconds, call, parent)
              if read_prefixes else None)
    answer = {"account_id": account, "bucket": bucket, "expiration": expiration,
              "writer": None if writer is None else {**writer, "expiration": expiration},
              "reader": None if reader is None else {**reader, "expiration": expiration}}
    if basin is not None:
        answer["basin"] = {key: basin[key] for key in ("table", "snapshot", "metadata_location")}
    tile_prefixes = lane.get("tile_prefixes") or []
    if tile_prefixes:
        if not tile_bucket:
            raise Refused(f"{lane_name} names tile prefixes and this function has no tile derivatives bucket")
        answer["tile_derivatives"] = {"bucket": tile_bucket, **{
            role: {**r2_credentials.mint(token, account, tile_bucket, permission, tile_prefixes, ttl_seconds, call, parent),
                   "expiration": expiration}
            for role, permission in (("writer", "object-read-write"), ("reader", "object-read-only"))}}
    whole_buckets = lane.get("whole_buckets") or []
    if whole_buckets:
        answer["whole_buckets"] = {name: {**r2_credentials.mint(token, account, name, "object-read-only", [], ttl_seconds,
                                                                call, parent, whole_bucket=True), "expiration": expiration}
                                   for name in whole_buckets}
    return answer


def handler(event, context):
    import boto3

    lanes = lanes_of()
    call_name, run_id = event.get("call"), event.get("run_id")
    record = {"call": call_name, "run_id": run_id}
    try:
        lane = lane_of(getattr(context, "invoked_function_arn", ""), lanes, event.get("lane"))
        record["lane"] = lane
        if not isinstance(run_id, str) or not run_id:
            raise Refused("no run id")
        client = boto3.client("secretsmanager")
        basin_tables = (served_basin_tables(boto3.client("ssm"), os.environ.get("BASIN_PARAMETER"))
                        if lanes[lane].get("basin_reads") else None)
        answer = vend(lane, call_name, lanes, os.environ["BUCKET"], int(os.environ["CREDENTIAL_TTL_SECONDS"]),
                      secret(client, os.environ["MINT_SECRET"]), tile_bucket=os.environ.get("TILE_DERIVATIVES_BUCKET"),
                      basin_tables=basin_tables)
        record.update({key: answer[key] for key in ("inert", "expiration") if key in answer})
        return answer
    except (Refused, r2_credentials.MintError) as error:
        # The message names the lane, the HTTP status and Cloudflare's codes, never a value.
        record["refused"] = str(error)
        return {"refused": str(error)}
    finally:
        print(json.dumps({"vend": record}, sort_keys=True))
