"""Prod's acceptance task (acceptance.tf): the A1 tests that need prod, root ADR-0624 decisions 4-4 and 4-7.

python -I -c <loader; this file> <step> [args]: the shared part (common.py) comes as the module `common`. Steps:
health; lake-mints <count> [workers] [namespace.table] (T13, common); lake-migrate <namespace.table> (T17);
lake-compare <basin namespace.table> <lakekeeper namespace.table> [시도 code] (T17 of a rebuild, W109e); lake-probe-drop;
lake-rebuild-drop <namespace.table> (rebuild-table.sh's drop of a declared table, without purge, for the
reconciler to make it again). The tables the steps make live in ACCEPTANCE_NAMESPACE only, never in a namespace the
warehouse declares, and
lake-probe-drop removes that namespace with every table and file in it right after, so the reconciler finds no drift.

It runs in the release's code-location image (orchestration/dagster/Dockerfile.aws), whose user writes only /tmp:
WORK is its scratch. Its Python takes DuckDB by hash, the wheel of the DuckDB the publisher bundles, and loads the
DuckDB extension files the image carries, by path, as the publisher's duckdb_extensions::load does: nothing is
downloaded at run time (root ADR-0559 section 6). Its execution role is the reconciler's, the one role that reads
the warehouse credential (coordinator 2026-11-28, option b); T17 reads Basin READ_ONLY with that credential's token.
"""

import json
import os
import platform
import subprocess
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

from common import (
    CATALOG,
    SCOPE,
    SECRETS,
    TOKEN_URL,
    call,
    check,
    emit,
    my_token,
    prefix,
    root,
    run,
    step_health,
    step_lake_mints,
    warehouse,
    warehouse_id,
)

WORK = os.environ["WORK"]
SITE = f"{WORK}/site"
ACCEPTANCE_NAMESPACE = os.environ["ACCEPTANCE_NAMESPACE"]
# The release image's own paths (Dockerfile.aws): the extension files the publisher loads, their contract, and the
# table contracts.
RELEASE_EXTENSIONS = "/opt/foundation-platform/release/duckdb-extensions"
EXTENSIONS_CONTRACT = "/opt/foundation-platform/current/infra/lakehouse/contracts/duckdb-extensions.contract.json"
TABLE_CONTRACTS = "/opt/foundation-platform/current/infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json"
# The abi3 wheel for linux aarch64 of DuckDB v2.0.0, the version duckdb-extensions.contract.json pins (PyPI,
# 2026-11-28); it has no dependency.
REQUIREMENTS = "duckdb==2.0.0 --hash=sha256:e38daf0acbad9de7ce892d402b68409519291ee16af3c2cba85ace3b085c7eaa\n"


def duckdb_connect():
    """A DuckDB connection with httpfs, avro and iceberg loaded from the image's files, automatic install and load off,
    each held to its contract's build."""
    if not os.path.isdir(SITE):
        os.makedirs(WORK, exist_ok=True)
        with open(f"{WORK}/requirements.txt", "w", encoding="utf-8") as file:
            file.write(REQUIREMENTS)
        subprocess.run([sys.executable, "-m", "pip", "install", "--quiet", "--disable-pip-version-check", "--no-cache-dir",
                        "--require-hashes", "--only-binary=:all:", "--no-deps", "--target", SITE,
                        "-r", f"{WORK}/requirements.txt"], check=True, stdout=subprocess.DEVNULL,
                       env={**os.environ, "HOME": WORK, "PIP_CACHE_DIR": f"{WORK}/cache"})
    sys.path.insert(0, SITE)
    import duckdb
    con = duckdb.connect()
    os.makedirs(f"{WORK}/duckdb_tmp", exist_ok=True)
    con.execute(f"SET home_directory='{WORK}'; SET temp_directory='{WORK}/duckdb_tmp'; SET enable_progress_bar=false; "
                "SET autoinstall_known_extensions=false; SET autoload_known_extensions=false")
    with open(EXTENSIONS_CONTRACT, encoding="utf-8") as file:
        contract = json.load(file)
    library = con.execute("SELECT library_version FROM pragma_version()").fetchall()[0][0]
    if not check("DuckDB is the version the image's extensions are built for", contract["duckdb_version"], library):
        sys.exit(1)
    machine = f"{platform.system().lower()}-{platform.machine()}"
    for name in contract["load_order"]:
        if name == "spatial":
            continue
        distribution = contract["distributions"][name]
        con.execute(f"LOAD '{RELEASE_EXTENSIONS}/{distribution['platforms'][machine]['file']['name']}'")
        version = con.execute("SELECT extension_version FROM duckdb_extensions() WHERE extension_name = ? AND loaded",
                              [name]).fetchall()
        if not check(f"extension {name} is the pinned build", distribution["extension_version"],
                     version[0][0] if version else None):
            sys.exit(1)
    return con


def acceptance_namespace():
    target = ACCEPTANCE_NAMESPACE
    if not target or target in warehouse()["namespaces"]:
        check("the acceptance namespace is set and is not a declared one", "an undeclared namespace", target)
        sys.exit(1)
    return target


def basin():
    """Basin (the Cloudflare R2 Data Catalog of the warehouse's bucket) through the warehouse credential's token: an
    Admin Read & Write token of the account, which Basin accepts (coordinator 2026-11-28, option b). Read only:
    DuckDB attaches it READ_ONLY and the REST calls here are GETs."""
    parts = os.environ.get("R2_CREDENTIAL", "").split(":")
    if len(parts) != 4 or not all(parts):
        check("R2 credential has its four parts", 4, sum(1 for part in parts if part))
        sys.exit(1)
    SECRETS.extend(part for part in parts if len(part) >= 8)
    account, token = parts[0], parts[3]
    if not token.replace("-", "").replace("_", "").isalnum():
        check("the Basin token is one plain word", True, False)
        sys.exit(1)
    bucket = warehouse()["bucket"]
    return f"https://catalog.cloudflarestorage.com/{account}/{bucket}", f"{account}_{bucket}", token


def basin_get(uri, token, path):
    request = urllib.request.Request(uri + path, headers={
        "Authorization": f"Bearer {token}", "Accept": "application/json", "User-Agent": "iceberg-rest-client"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return json.load(response)


def step_lake_migrate(source):
    """T17: the migration method of root ADR-0624 A1 on one Basin table. Its shape (schema, partition spec, sort order)
    comes from Basin, and an empty table of that shape is made in the acceptance namespace (at a switch the reconciler
    makes it from the table's contract). DuckDB attaches Basin READ_ONLY and this catalog, pins Basin's head and copies
    it with INSERT ... SELECT. Then both sides must have equal row counts, unique keys (the contract's key and
    newest_first, its quality gate) and equal hashes per column and per row."""
    target = acceptance_namespace()
    namespace, name = source.split(".")
    with open(TABLE_CONTRACTS, encoding="utf-8") as file:
        contract = json.load(file)["contracts"][source]
    latest = contract.get("current_row_latest") or {}
    key = [*latest.get("key", []), *latest.get("newest_first", [])]
    basin_uri, basin_warehouse, basin_token = basin()
    os.environ["SHOW_ERROR_MESSAGES"] = "true"
    try:
        config = basin_get(basin_uri, basin_token, f"/v1/config?warehouse={urllib.parse.quote(basin_warehouse)}")
        basin_prefix = {**(config.get("defaults") or {}), **(config.get("overrides") or {})}.get("prefix")
        base = f"/v1/{basin_prefix}" if basin_prefix else "/v1"
        meta = basin_get(basin_uri, basin_token, f"{base}/namespaces/{namespace}/tables/{name}")["metadata"]
    except urllib.error.HTTPError as error:
        check("Basin load-table", 200, error.code)
        return
    schema = next(item for item in meta["schemas"] if item["schema-id"] == meta["current-schema-id"])
    spec = next(item for item in meta["partition-specs"] if item["spec-id"] == meta["default-spec-id"])
    order = next((item for item in meta.get("sort-orders", []) if item["order-id"] == meta.get("default-sort-order-id")), None)
    emit(note="Basin table", table=source, fields=len(schema["fields"]), partition_fields=len(spec["fields"]),
         sort_fields=len((order or {}).get("fields", [])), key=key)

    jwt = my_token()
    pre = prefix(jwt)
    status, kind, _ = call("POST", f"/catalog/v1/{pre}/namespaces", jwt, {"namespace": [target]})
    check(f"namespace {target}", [200, "exists"], "exists" if status == 409 else status, error=kind)
    request = {"name": name, "schema": schema, "partition-spec": spec}
    if order:
        request["write-order"] = order
    status, kind, body = call("POST", f"/catalog/v1/{pre}/namespaces/{target}/tables", jwt, request)
    if not check(f"create {target}.{name} in Basin's shape", 200, status, error=kind):
        return
    check(f"the location of {target}.{name}", f"{root()}/{target}/{name}", body["metadata"]["location"].rstrip("/"))

    con = duckdb_connect()
    client_id, client_secret = os.environ["CLIENT_ID"], os.environ["CLIENT_SECRET"]
    if not (client_id.isalnum() and client_secret.isalnum()):
        check("client credentials are alphanumeric", True, False)
        return

    def run(sql, holds_secret=False):
        try:
            return 200, con.execute(sql).fetchall()
        except Exception as error:
            if holds_secret:  # DuckDB's message for a failed statement can repeat it: the type only
                return type(error).__name__, None
            message = str(error)
            for secret in SECRETS:  # before cutting, so no part of a secret survives the cut
                message = message.replace(secret, "<redacted>")
            return f"{type(error).__name__}: {message[:240]}", None

    # The secrets go into SQL text: never let a statement's text reach a traceback or a printed line.
    for label, sql in (
            ("Basin", f"CREATE SECRET basin (TYPE ICEBERG, TOKEN '{basin_token}')"),
            ("Lakekeeper", f"CREATE SECRET lk (TYPE ICEBERG, CLIENT_ID '{client_id}', CLIENT_SECRET '{client_secret}', "
                           f"OAUTH2_SERVER_URI '{TOKEN_URL}', OAUTH2_SCOPE '{SCOPE}')")):
        status, _ = run(sql, holds_secret=True)
        if not check(f"CREATE SECRET for {label}", 200, status):
            return
    status, _ = run(f"ATTACH '{basin_warehouse}' AS basin (TYPE ICEBERG, ENDPOINT '{basin_uri}', SECRET basin, READ_ONLY)")
    if not check("ATTACH Basin READ_ONLY", 200, status):
        return
    status, result = run("SELECT readonly FROM duckdb_databases() WHERE database_name = 'basin'")
    check("DuckDB holds Basin read-only", True, result[0][0] if result else status)
    status, _ = run(f"ATTACH '{warehouse()['bucket']}' AS lk (TYPE ICEBERG, ENDPOINT '{CATALOG}/catalog', SECRET lk)")
    if not check("ATTACH Lakekeeper with the OAuth2 secret", 200, status):
        return
    status, snapshots = run(f"SELECT snapshot_id FROM iceberg_snapshots(basin.{namespace}.{name}) ORDER BY timestamp_ms DESC LIMIT 1")
    if not check("Basin's head snapshot", 200, status if snapshots else "none"):
        return
    snapshot = snapshots[0][0]
    columns = ", ".join(f'"{field["name"]}"' for field in schema["fields"])
    # Basin's head, the snapshot this run listed a moment before: read in this run only, nothing has to keep it.
    pinned = f"(SELECT * FROM basin.{namespace}.{name} AT (VERSION => {snapshot}))"
    copy = f"lk.{target}.{name}"
    started = time.time()
    status, _ = run(f"INSERT INTO {copy} ({columns}) SELECT {columns} FROM {pinned} s")
    if not check("INSERT ... SELECT from Basin into Lakekeeper", 200, status, seconds=round(time.time() - started, 1),
                 basin_snapshot=snapshot):
        return

    def profile(relation):
        keyed = ", ".join(f'"{column}"' for column in key)
        parts = ["count(*)::VARCHAR", f"sum(hash({columns}))::VARCHAR"]
        parts += [f'concat(count("{field["name"]}"), \':\', sum(hash("{field["name"]}")))' for field in schema["fields"]]
        status, rows = run(f"SELECT {', '.join(parts)} FROM {relation} s")
        if status != 200:
            return status, None
        distinct = run(f"SELECT count(*) FROM (SELECT DISTINCT {keyed} FROM {relation} s)")[1] if key else None
        values = rows[0]
        return 200, {"rows": values[0], "row_hash": values[1], "distinct_keys": str(distinct[0][0]) if distinct else None,
                     "columns": {field["name"]: values[2 + index] for index, field in enumerate(schema["fields"])}}

    status, basin_side = profile(pinned)
    check("profile of Basin's side", 200, status)
    status, copied = profile(copy)
    check("profile of the copy", 200, status)
    if not (basin_side and copied):
        return
    emit(note="T17 sides", basin_rows=basin_side["rows"], copy_rows=copied["rows"], key=key)
    check("T17 equal row counts", basin_side["rows"], copied["rows"])
    check("T17 keys unique in Basin", basin_side["rows"], basin_side["distinct_keys"])
    check("T17 keys unique in the copy", copied["rows"], copied["distinct_keys"])
    check("T17 equal hash of every row", basin_side["row_hash"], copied["row_hash"])
    differ = sorted(column for column, value in basin_side["columns"].items() if copied["columns"].get(column) != value)
    check("T17 equal count and hash per column", 0, len(differ), differ=differ, columns=len(basin_side["columns"]))


def attach_both(con):
    """Basin READ_ONLY with the warehouse credential's token and this catalog with the operator's client; (ok, run)."""
    basin_uri, basin_warehouse, basin_token = basin()
    client_id, client_secret = os.environ["CLIENT_ID"], os.environ["CLIENT_SECRET"]
    if not (client_id.isalnum() and client_secret.isalnum()):
        check("client credentials are alphanumeric", True, False)
        return False, None

    def run(sql, holds_secret=False):
        try:
            return 200, con.execute(sql).fetchall()
        except Exception as error:
            if holds_secret:
                return type(error).__name__, None
            message = str(error)
            for secret in SECRETS:
                message = message.replace(secret, "<redacted>")
            return f"{type(error).__name__}: {message[:240]}", None

    for label, sql in (
            ("Basin", f"CREATE SECRET basin (TYPE ICEBERG, TOKEN '{basin_token}')"),
            ("Lakekeeper", f"CREATE SECRET lk (TYPE ICEBERG, CLIENT_ID '{client_id}', CLIENT_SECRET '{client_secret}', "
                           f"OAUTH2_SERVER_URI '{TOKEN_URL}', OAUTH2_SCOPE '{SCOPE}')")):
        status, _ = run(sql, holds_secret=True)
        if not check(f"CREATE SECRET for {label}", 200, status):
            return False, run
    for label, sql in (
            ("ATTACH Basin READ_ONLY", f"ATTACH '{basin_warehouse}' AS basin (TYPE ICEBERG, ENDPOINT '{basin_uri}', SECRET basin, READ_ONLY)"),
            ("ATTACH Lakekeeper READ_ONLY", f"ATTACH '{warehouse()['bucket']}' AS lk (TYPE ICEBERG, ENDPOINT '{CATALOG}/catalog', SECRET lk, READ_ONLY)")):
        status, _ = run(sql)
        if not check(label, 200, status):
            return False, run
    return True, run


# A load writes these, not the source (industrial_land_sale_notice_stage LOAD_COLUMNS): ingested_at_utc is when the
# row was appended, and source_record_id is the Bronze key, which the Bronze epoch changed after the old catalog's
# rows were written (root ADR-0626 §8 N2: the switch rebuilds them, they are not rewritten).
LOAD_WRITTEN = ("source_record_id", "ingested_at_utc")


# A compare's one-시도 scope (rules: one 시도 plus result checks, never national, unless the table is national by
# nature): the first of these columns the table has, the 시도 code equal or the code's first two digits.
SCOPE_COLUMNS = (("sido_code", "{column} = '{sido}'"), ("pnu", "{column} LIKE '{sido}%'"),
                 ("new_pnu", "{column} LIKE '{sido}%'"), ("legal_dong_code", "{column} LIKE '{sido}%'"),
                 ("region_cd", "{column} LIKE '{sido}%'"))


def scope_filter(columns, sido):
    """The WHERE both sides of a compare read under (None for the whole table), or an error string."""
    if sido is None:
        return None
    if not (len(sido) == 2 and sido.isdigit()):
        return f"a 시도 code is two digits, got {sido!r}"
    for column, form in SCOPE_COLUMNS:
        if column in columns:
            return "WHERE " + form.format(column=column, sido=sido)
    return f"no 시도 column among {[column for column, _ in SCOPE_COLUMNS]}"


def step_lake_compare(old, new, sido=None):
    """T17 for a component rebuilt from Bronze by its own load (coordinator 2026-11-28, W109e), not copied: the old
    catalog's table (Basin, frozen at the switch) against the rebuilt one, both at their heads, in one DuckDB; with
    `sido`, both sides only under that 시도 (scope_filter), for a table that is not national by nature (W121d).

    - objects: each side's rows grouped by their Bronze object (source_record_id), each object signed by its row count
      and the hash of its rows without the load's own columns; the old side's objects must all be in the new one, and
      an object only the new side has must be newer than the old side's newest (collected after its last load), or be
      an old-side gap: a Bronze object of the ledger (every rebuilt object is one) that the old side never loaded, none
      of its rows being there (coordinator 2026-12-02: the ILIS notices' first two runs of 2026-11-12, which Basin
      never loaded). Such objects are listed and counted, not failed; one the old side loaded in part still fails.
      A table without source_snapshot_id has no newest: every rebuild-only object must be an old-side gap. A table
      without source_record_id (one its load derives from no Bronze object, as the steward's) is compared as rows:
      equal counts, equal hash of every row, equal count and hash per column;
    - keys: the contract's key and newest_first unique on each side, when the contract states one;
    - columns: count and hash of every column but the load's own, equal when the new side holds no newer object;
    - ingested_at_utc by presence: every row of the new side has one, when the table has the column."""
    with open(TABLE_CONTRACTS, encoding="utf-8") as file:
        contracts = json.load(file)["contracts"]
    contract = contracts[new]
    latest = contract.get("current_row_latest") or {}
    key = [*latest.get("key", []), *latest.get("newest_first", [])]
    columns = [column["name"] for column in contract["columns"]]
    compared = [column for column in columns if column not in LOAD_WRITTEN]
    where = scope_filter(columns, sido)
    if where is not None and not where.startswith("WHERE "):
        check("T17 scope", "a 시도 column", where)
        return
    con = duckdb_connect()
    os.environ["SHOW_ERROR_MESSAGES"] = "true"
    ok, run = attach_both(con)
    if not ok:
        return
    sides = {"old": f"(SELECT * FROM basin.{old} {where or ''})", "new": f"(SELECT * FROM lk.{new} {where or ''})"}
    signature = f"hash({', '.join(compared)})"
    by_object = "source_record_id" in columns
    has_snapshot = "source_snapshot_id" in columns
    has_ingested = "ingested_at_utc" in columns
    profiles = {}
    for side, relation in sides.items():
        parts = ["count(*)", f"count(DISTINCT ({', '.join(key)}))" if key else "NULL",
                 "count(ingested_at_utc)" if has_ingested else "NULL",
                 "max(source_snapshot_id)" if has_snapshot else "NULL", f"sum({signature})::VARCHAR"]
        status, rows = run(f"SELECT {', '.join(parts)} FROM {relation} s")
        if not check(f"profile of the {side} side ({relation})", 200, status):
            return
        status, per_column = run("SELECT " + ", ".join(f"concat(count({c}), ':', sum(hash({c})))" for c in compared)
                                 + f" FROM {relation} s")
        if not check(f"columns of the {side} side", 200, status):
            return
        objects = []
        if by_object:
            status, objects = run(f"SELECT source_record_id, count(*), sum({signature})::VARCHAR, "
                                  f"{'min(source_snapshot_id)' if has_snapshot else 'NULL'} FROM {relation} s GROUP BY 1")
            if not check(f"objects of the {side} side", 200, status):
                return
        rows, distinct, ingested, newest, row_hash = rows[0]
        profiles[side] = {"rows": rows, "distinct_keys": distinct, "ingested": ingested, "newest": newest,
                          "row_hash": row_hash, "columns": dict(zip(compared, per_column[0], strict=True)),
                          "objects": [(count, digest, snapshot, record) for record, count, digest, snapshot in objects]}
    old_side, new_side = profiles["old"], profiles["new"]
    emit(note="T17 rebuild sides", old=old, new=new, scope=where, old_rows=old_side["rows"], new_rows=new_side["rows"],
         old_objects=len(old_side["objects"]), new_objects=len(new_side["objects"]), key=key)
    unmatched = []
    if by_object:
        unmatched = list(new_side["objects"])
        missing = []
        for count, digest, snapshot, _ in old_side["objects"]:
            found = next((item for item in unmatched if item[0] == count and item[1] == digest), None)
            if found is None:
                missing.append({"rows": count, "snapshot": snapshot})
            else:
                unmatched.remove(found)
        check("T17 every object of the old side is in the rebuild, row for row", 0, len(missing), missing=missing[:10])
        later = [item for item in unmatched if has_snapshot and (old_side["newest"] is None or item[2] > old_side["newest"])]
        earlier = sorted((item for item in unmatched if item not in later), key=lambda item: item[2] or "")
        # An earlier object none of whose rows the old side holds was never loaded there: the old side's gap.
        seen_on_old = {}
        if earlier:
            records = ", ".join("'" + item[3].replace("'", "''") + "'" for item in earlier)
            status, seen = run(f"WITH old_rows AS (SELECT DISTINCT {signature} AS row_hash FROM {sides['old']} s) "
                               f"SELECT n.source_record_id, count(o.row_hash) FROM (SELECT source_record_id, {signature} AS row_hash "
                               f"FROM {sides['new']} s WHERE source_record_id IN ({records})) n "
                               "LEFT JOIN old_rows o USING (row_hash) GROUP BY 1")
            if not check("rows of the rebuild-only objects on the old side", 200, status):
                return
            seen_on_old = dict(seen)
        gap = [item for item in earlier if seen_on_old.get(item[3], 0) == 0]
        other = [item for item in earlier if item not in gap]
        emit(note="T17 old-side gap: ledger objects the old side never loaded", objects=len(gap),
             rows=sum(item[0] for item in gap), gap=[{"rows": count, "snapshot": snapshot} for count, _, snapshot, _ in gap[:20]])
        check("T17 an object only the rebuild holds was collected after the old side's last load, or the old side never "
              "loaded it", 0, len(other), rebuilt_only=len(unmatched), newest_old=old_side["newest"],
              earlier=[{"rows": count, "snapshot": snapshot, "rows_on_old": seen_on_old.get(record, 0)}
                       for count, _, snapshot, record in other[:20]])
    if key:
        check("T17 keys unique on the old side", old_side["rows"], old_side["distinct_keys"])
        check("T17 keys unique in the rebuild", new_side["rows"], new_side["distinct_keys"])
    if has_ingested:
        check("T17 every rebuilt row has ingested_at_utc", new_side["rows"], new_side["ingested"])
    differ = sorted(c for c in compared if old_side["columns"][c] != new_side["columns"][c])
    if not unmatched:
        check("T17 equal row counts", old_side["rows"], new_side["rows"])
        check("T17 equal hash of every row but the load's own columns", old_side["row_hash"], new_side["row_hash"])
        check("T17 equal count and hash per column but the load's own", 0, len(differ), differ=differ,
              columns=len(compared))
    else:
        # Which columns the unmatched objects differ in, by name: what a report says of them (W121g, 2026-12-04).
        emit(note="T17 columns whose count or hash differ", differ=differ, columns=len(compared))


def step_lake_probe_drop():
    """As the operator: the acceptance namespace and everything in it at once, its files purged (upstream concepts,
    v0.15.1: in a soft-deletion warehouse a recursive drop needs force, and removes every table below it at once,
    files only with purge). Then it must be gone, with nothing of it waiting for expiry."""
    target = acceptance_namespace()
    jwt = my_token()
    pre = prefix(jwt)
    os.environ["SHOW_ERROR_MESSAGES"] = "true"
    status, kind, _ = call("DELETE", f"/catalog/v1/{pre}/namespaces/{target}?recursive=true&force=true&purge=true", jwt)
    check(f"drop namespace {target} with everything in it, purged", [200, 204], status, error=kind)
    status, kind, _ = call("GET", f"/catalog/v1/{pre}/namespaces/{target}", jwt)
    check(f"namespace {target} is gone", 404, status, error=kind)
    wid = warehouse_id(jwt)
    status, kind, body = call("GET", f"/management/v1/warehouse/{wid}/deleted-tabulars", jwt)

    def namespace_of(item):
        value = item.get("namespace")
        return value[0] if isinstance(value, list) and value else value

    waiting = [item.get("name") for item in (body or {}).get("tabulars", []) if namespace_of(item) == target]
    check(f"nothing of {target} waits for expiry", 0, len(waiting), waiting=waiting, status=status)
    status, kind, body = call("POST", f"/management/v1/warehouse/{wid}/task/list", jwt, {})
    for task in (body or {}).get("tasks", [])[:20]:
        emit(note="task", **{key: task.get(key) for key in ("queue-name", "status", "entity-name", "scheduled-for")})


def step_lake_rebuild_drop(table):
    """As the operator, rebuild-table.sh's first step: the table's place and head as evidence, then a drop without purge
    (upstream concepts, v0.15.1: soft deletion keeps the table and its files until the warehouse's expiry, restorable),
    and it must be gone from the catalog and waiting for that expiry. The reconciler then makes it again under its name
    at a place of its own (the layout's {name}-{uuid})."""
    namespace, name = table.split(".", 1)
    jwt = my_token()
    path = f"/catalog/v1/{prefix(jwt)}/namespaces/{namespace}/tables/{name}"
    status, kind, body = call("GET", path, jwt)
    if not check(f"load {table}", 200, status, error=kind):
        return
    metadata = body.get("metadata") or {}
    head = metadata.get("current-snapshot-id")
    snapshot = next((item for item in metadata.get("snapshots") or [] if item.get("snapshot-id") == head), {})
    emit(note="rebuild evidence", table=table, metadata_location=body.get("metadata-location"),
         table_uuid=metadata.get("table-uuid"), location=metadata.get("location"), snapshot_id=head,
         summary=snapshot.get("summary") or {})
    status, kind, _ = call("DELETE", path, jwt)
    if not check(f"drop {table} without purge", [200, 204], status, error=kind):
        return
    status, kind, _ = call("GET", path, jwt)
    check(f"{table} is gone from the catalog", 404, status, error=kind)
    status, kind, body = call("GET", f"/management/v1/warehouse/{warehouse_id(jwt)}/deleted-tabulars", jwt)
    waiting = [item.get("id") for item in (body or {}).get("tabulars", []) if item.get("name") == name]
    check(f"{table} waits for its expiry, restorable", True, bool(waiting), status=status, waiting=waiting)


STEPS = {
    "health": lambda: step_health(),
    "lake-mints": lambda count, workers="50", table="silver.w109_smoke": step_lake_mints(count, workers, table),
    "lake-migrate": lambda source: step_lake_migrate(source),
    "lake-compare": lambda old, new, sido=None: step_lake_compare(old, new, sido),
    "lake-rebuild-drop": lambda table: step_lake_rebuild_drop(table),
    "lake-probe-drop": lambda: step_lake_probe_drop(),
}

sys.exit(run(STEPS, sys.argv[1:]))
