"""Prod's acceptance task (acceptance.tf): the A1 tests that need prod, root ADR-0624 decisions 4-4 and 4-7.

python -I -c <loader; this file> <step> [args]: the shared part (common.py) comes as the module `common`. Steps:
health; lake-mints <count> [workers] [namespace.table] (T13, common); lake-migrate <namespace.table> (T17);
lake-migrate-history <namespace.table> (a migrated-state table with its history);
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

import datetime
import json
import os
import platform
import re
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
LAKEKEEPER_CONTRACT = "/opt/foundation-platform/current/config/lakekeeper-prod.contract.json"
# The abi3 wheel for linux aarch64 of DuckDB v2.0.0, the version duckdb-extensions.contract.json pins (PyPI,
# 2026-11-28); it has no dependency.
REQUIREMENTS = "duckdb==2.0.0 --hash=sha256:e38daf0acbad9de7ce892d402b68409519291ee16af3c2cba85ace3b085c7eaa\n"


def container_memory_bytes():
    """The task's memory limit (cgroup v2, then v1, then the ECS task metadata endpoint's `Limits.Memory`), or None
    outside a container. A Fargate container's own cgroup states no limit (the task's is on the cgroup above it), so
    there the endpoint is where the limit is, as the lanes read it (process_memory.rs, W129 2026-12-05)."""
    for path in ("/sys/fs/cgroup/memory.max", "/sys/fs/cgroup/memory/memory.limit_in_bytes"):
        try:
            with open(path, encoding="utf-8") as file:
                text = file.read().strip()
        except OSError:
            continue
        if text.isdigit() and int(text) < 1 << 50:
            return int(text)
    base = os.environ.get("ECS_CONTAINER_METADATA_URI_V4")
    if not base:
        return None
    try:
        with urllib.request.urlopen(f"{base}/task", timeout=2) as response:
            memory = (json.load(response).get("Limits") or {}).get("Memory")
    except (OSError, ValueError):
        return None
    return int(memory) << 20 if memory else None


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
    # Under the task's memory, so a large T17 spills to temp_directory instead of being killed: lake-diff-current of an
    # 887,188-row table ended in exit 137 at DuckDB's default limit (W121g, 2026-12-09).
    limit = container_memory_bytes()
    if limit:
        con.execute(f"SET memory_limit='{int(limit * 0.6) >> 20}MiB'; SET preserve_insertion_order=false")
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


def attach_both(con, writable=False):
    """Basin READ_ONLY with the warehouse credential's token and this catalog with the operator's client, READ_ONLY
    unless `writable` (a migration's copy); (ok, run)."""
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
            ("ATTACH Lakekeeper" + ("" if writable else " READ_ONLY"),
             f"ATTACH '{warehouse()['bucket']}' AS lk (TYPE ICEBERG, ENDPOINT '{CATALOG}/catalog', SECRET lk"
             + (")" if writable else ", READ_ONLY)"))):
        status, _ = run(sql)
        if not check(label, 200, status):
            return False, run
    return True, run


def basin_metadata(source):
    """Basin's metadata of `source` (namespace.table) through its REST API; None (and a failed check) when it fails."""
    namespace, name = source.split(".")
    basin_uri, basin_warehouse, basin_token = basin()
    try:
        config = basin_get(basin_uri, basin_token, f"/v1/config?warehouse={urllib.parse.quote(basin_warehouse)}")
        basin_prefix = {**(config.get("defaults") or {}), **(config.get("overrides") or {})}.get("prefix")
        base = f"/v1/{basin_prefix}" if basin_prefix else "/v1"
        return basin_get(basin_uri, basin_token, f"{base}/namespaces/{namespace}/tables/{name}")["metadata"]
    except urllib.error.HTTPError as error:
        check("Basin load-table", 200, error.code)
        return None


def same(name, expected, actual, **extra):
    """`check` of two values that are equal, lists and tuples among them: `check` reads a list, a tuple or a set it is
    given as the values allowed, so a list is compared here and emitted as both sides."""
    return check(name, True, expected == actual, expected_value=expected, actual_value=actual, **extra)


def step_lake_migrate_history(target):
    """A migrated-state table (lakekeeper-prod.contract.json migrated_state; coordinator 2026-12-04, A: identity is
    state, its served ids never change) copied from Basin with its history into the declared table the reconciler
    made: Basin's snapshots replayed oldest first (by sequence number, so a tag's snapshot whose main descendants were
    expired is a state too), each a commit of the rows it added. Basin's tables are append-only: an append or a replace
    (compaction) that keeps the rows. A state's added rows are
    - the first state: all its rows;
    - an append on the state before it: the rows of the files it added (DuckDB's filename column);
    - a replace with as many rows as the state before: none, when both states hash equal;
    - any other: its rows except all of the state before's.
    Every state is checked: the added rows are as many as Basin's summary says, and the copy, after its commit, has the
    state's rows and their hash (the hash of a set of rows is the sum of its rows' hashes: a state's is the one before
    plus its added rows'). It resumes: a copy that holds rows must equal a state, and the replay goes on after it.
    Last, T17 at both heads: rows, row hash, each column's count and hash, the id set and every key's id."""
    with open(LAKEKEEPER_CONTRACT, encoding="utf-8") as file:
        migrated = json.load(file).get("migrated_state", {}).get("tables", {})
    if not check("the table is migrated state", True, target in migrated, table=target):
        return
    spec = migrated[target]
    source = spec["basin"]
    meta = basin_metadata(source)
    if meta is None:
        return
    with open(TABLE_CONTRACTS, encoding="utf-8") as file:
        declared = [column["name"] for column in json.load(file)["contracts"][target]["columns"]]
    schema = next(item for item in meta["schemas"] if item["schema-id"] == meta["current-schema-id"])
    names = [field["name"] for field in schema["fields"]]
    if not same("Basin's columns are the contract's", sorted(declared), sorted(names)):
        return
    states = sorted(meta["snapshots"], key=lambda snapshot: snapshot["sequence-number"])
    con = duckdb_connect()
    con.execute("SET preserve_insertion_order=false")
    os.environ["SHOW_ERROR_MESSAGES"] = "true"
    ok, run = attach_both(con, writable=True)
    if not ok:
        return
    columns = ", ".join(f'"{column}"' for column in names)
    copy = f"lk.{target}"

    def at(snapshot):
        return f"basin.{source} AT (VERSION => {snapshot})"

    def signed(relation, label, **extra):
        """(rows, hash) of a relation, or None (and a failed check)."""
        status, rows = run(f"SELECT count(*), sum(hash({columns}))::VARCHAR FROM {relation} s")
        if not check(label, 200, status, **extra):
            return None
        return rows[0][0], int(rows[0][1] or 0)

    def head():
        status, rows = run(f"SELECT snapshot_id FROM iceberg_snapshots({copy}) ORDER BY sequence_number DESC LIMIT 1")
        return status, rows[0][0] if rows else None

    def total(state):
        return int(state["summary"]["total-records"])

    status, copied_head = head()
    if not check(f"the copy {target} exists", 200, status):
        return
    done, running = -1, 0
    if copied_head is not None:
        copied = signed(copy, "the copy's rows")
        matching = [index for index, state in enumerate(states) if copied and total(state) == copied[0]]
        if not check("the copy holds one of Basin's states", True, bool(matching), copy_rows=copied and copied[0]):
            return
        done = matching[-1]
        basin_side = signed(f"(SELECT {columns} FROM {at(states[done]['snapshot-id'])})", "Basin at the copy's state")
        if not same("the copy equals Basin's state (resume)", basin_side, copied, basin_snapshot=states[done]["snapshot-id"]):
            return
        running = copied[1]
    for index in range(done + 1, len(states)):
        state, before = states[index], states[index - 1] if index else None
        snapshot = state["snapshot-id"]
        added = total(state) - (total(before) if before else 0)
        if before is None:
            delta, way = f"(SELECT {columns} FROM {at(snapshot)})", "first"
        elif state["summary"].get("operation") == "append" and state.get("parent-snapshot-id") == before["snapshot-id"]:
            status, rows = run(f"SELECT DISTINCT filename FROM {at(before['snapshot-id'])}")
            status_new, rows_new = run(f"SELECT DISTINCT filename FROM {at(snapshot)}")
            if not same("Basin's files of both states", [200, 200], [status, status_new], basin_snapshot=snapshot):
                return
            files = sorted({row[0] for row in rows_new} - {row[0] for row in rows})
            listed = ", ".join("'" + file.replace("'", "''") + "'" for file in files) or "NULL"
            delta, way = f"(SELECT {columns} FROM {at(snapshot)} WHERE filename IN ({listed}))", f"{len(files)} files"
        elif added == 0:
            delta, way = None, "same rows"
        else:
            delta = f"(SELECT {columns} FROM {at(snapshot)} EXCEPT ALL SELECT {columns} FROM {at(before['snapshot-id'])})"
            way = "rows except the state before's"
        if delta is None:
            # A compaction: Basin's state must hash as the state before it; nothing is committed.
            basin_side = signed(f"(SELECT {columns} FROM {at(snapshot)})", "Basin's state", basin_snapshot=snapshot)
            if not same("a replace keeps the rows", (total(state), running), basin_side, basin_snapshot=snapshot):
                return
            emit(note="state", basin_snapshot=snapshot, copy_snapshot=head()[1], rows=total(state), way=way)
            continue
        delta_side = signed(delta, "Basin's added rows", basin_snapshot=snapshot)
        if not delta_side or not check("Basin's added rows are its summary's", added, delta_side[0], basin_snapshot=snapshot,
                                       way=way):
            return
        running += delta_side[1]
        if added:
            started = time.time()
            status, _ = run(f"INSERT INTO {copy} ({columns}) SELECT {columns} FROM {delta} s")
            if not check("commit of the state's added rows", 200, status, basin_snapshot=snapshot,
                         seconds=round(time.time() - started, 1)):
                return
        copied = signed(copy, "the copy's rows")
        if not same("the copy equals Basin's state", (total(state), running), copied, basin_snapshot=snapshot):
            return
        emit(note="state", basin_snapshot=snapshot, copy_snapshot=head()[1], rows=total(state), way=way)

    # T17 at both heads (the migration's evidence): Basin's own head, not the running sum.
    ids, key = spec["id"], ", ".join(f'"{column}"' for column in spec["key"])

    def profile(relation):
        # Streamed, no DISTINCT (53 million rows on the task's 1 GB): the id column's count and hash are its multiset
        # (so its set), and the sum of each row's (key, id) hash is every key's id.
        parts = ["count(*)::VARCHAR", f"sum(hash({columns}))::VARCHAR", f'count("{ids}")::VARCHAR',
                 f'sum(hash("{ids}"))::VARCHAR', f'sum(hash({key}, "{ids}"))::VARCHAR']
        parts += [f'concat(count("{name}"), \':\', sum(hash("{name}")))' for name in names]
        status, rows = run(f"SELECT {', '.join(parts)} FROM {relation} s")
        return status, rows[0] if rows else None

    sides = {}
    for side, relation in (("basin", f"(SELECT {columns} FROM {at(states[-1]['snapshot-id'])})"), ("copy", copy)):
        status, sides[side] = profile(relation)
        if not check(f"T17 profile of the {side} head", 200, status):
            return
    basin_side, copied = sides["basin"], sides["copy"]
    emit(note="T17 migrated sides", basin_rows=basin_side[0], copy_rows=copied[0], states=len(states))
    check("T17 equal row counts", basin_side[0], copied[0])
    check("T17 equal hash of every row", basin_side[1], copied[1])
    same("T17 equal id sets", basin_side[2:4], copied[2:4])
    check("T17 every key has its id", basin_side[4], copied[4])
    differ = [name for index, name in enumerate(names) if basin_side[5 + index] != copied[5 + index]]
    check("T17 equal count and hash per column", 0, len(differ), differ=differ, columns=len(names))


# A load writes these, not the source (industrial_land_sale_notice_stage LOAD_COLUMNS): ingested_at_utc is when the
# row was appended, and source_record_id is the Bronze key, which the Bronze epoch changed after the old catalog's
# rows were written (root ADR-0626 §8 N2: the switch rebuilds them, they are not rewritten).
LOAD_WRITTEN = ("source_record_id", "ingested_at_utc")


# A compare's one-시도 scope (rules: one 시도 plus result checks, never national, unless the table is national by
# nature): the first of these columns the table has, the 시도 code equal or the code's first two digits.
SCOPE_COLUMNS = (("sido_code", "{column} = '{sido}'"), ("pnu", "{column} LIKE '{sido}%'"),
                 ("new_pnu", "{column} LIKE '{sido}%'"), ("legal_dong_code", "{column} LIKE '{sido}%'"),
                 ("region_cd", "{column} LIKE '{sido}%'"),
                 # The place-id release's region: the 시도 of a parcel id's first row (place_id_release_stage); the
                 # admin unit's rows name no 시도 and fall outside every 시도.
                 ("scope", "{column} = '{sido}'"))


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


# A versions build writes these, not its inputs: the row's version and state, the digest of the bytes it wrote (root
# ADR-0099, which two engines need not write alike) and the commit's stamps. Every `*_snapshot_id` names a snapshot of
# the catalog the build read, never the same id in two catalogs; the compare reports them as evidence of the inputs.
# The place-id release's release_id is the run's stamp too (`<unit>-versions-<seq>`, place_id_versions_build.rs).
BUILD_WRITTEN = ("version_seq", "row_state", "row_digest", "published_at_utc", "release_id")
# The most rows of one side a compare holds at once in the task's 8 GB: a part above it is read in key-hash buckets
# (the place-id tables' scope is the 시도 itself, one part of 5 million rows).
PART_ROWS = 1_000_000
RFC3339 = re.compile(r"(\d{4}-\d{2}-\d{2})[Tt ](\d{2}:\d{2}:\d{2})(?:\.(\d+))?([Zz]|[+-]\d{2}:\d{2})")
EXACT_INTEGER = 2.0 ** 53


def json_canonical(text):
    """A `*_json` cell as the value it says (foundation_publisher_core::json_values, the takeover verdict's reading): a
    null member absent, a whole number its integer, an instant its UTC time with as many fraction digits as it needs,
    members sorted. Two engines' writings of one value are one text; a cell that is not JSON stays its text."""
    if text is None:
        return None
    try:
        value = json.loads(text)
    except ValueError:
        return ("not json", text)

    def canonical(item):
        if isinstance(item, dict):
            return {name: canonical(field) for name, field in item.items() if field is not None}
        if isinstance(item, list):
            return [canonical(field) for field in item]
        if isinstance(item, float) and item.is_integer() and abs(item) <= EXACT_INTEGER:
            return int(item)
        if isinstance(item, str):
            return instant(item)
        return item

    return json.dumps(canonical(value), sort_keys=True, ensure_ascii=False, separators=(",", ":"))


def instant(text):
    """An RFC 3339 instant in UTC as chrono's AutoSi writes it; any other text as it is."""
    match = RFC3339.fullmatch(text)
    if match is None:
        return text
    day, clock, fraction, offset = match.groups()
    try:
        at = datetime.datetime.fromisoformat(f"{day}T{clock}{'+00:00' if offset in 'Zz' else offset}")
    except ValueError:
        return text
    at = at.astimezone(datetime.timezone.utc)
    nanos = int((fraction or "0")[:9].ljust(9, "0"))
    digits = "" if nanos == 0 else f".{nanos // 1_000_000:03}" if nanos % 1_000_000 == 0 else \
        f".{nanos // 1000:06}" if nanos % 1000 == 0 else f".{nanos:09}"
    return at.strftime("%Y-%m-%dT%H:%M:%S") + digits + "Z"


def current_rows(contract, table, columns, where):
    """The table's current rows by its contract's one SQL rule (current_rows_sql, root ADR-0564 §4) when it holds
    versions, else the table."""
    if "version_seq" not in columns:
        return f"(SELECT * FROM {table} {where or ''})"
    condition = where[len("WHERE "):] if where else "TRUE"
    return "(" + contract["current_rows_sql"].format(columns="*", source=table, filter=condition) + ")"


def step_lake_takeover(old, new, contract, sido, run):
    """T17 of a versions table moved by rebuilding it from its inputs (coordinator, W129): the old catalog's served
    rows (Basin, frozen at the switch: the Spark Gold the versions table replaces, or the versions table that already
    replaced it) against the rebuilt versions table's current rows, compared as values on the columns both hold but
    the build's own (BUILD_WRITTEN and every `*_snapshot_id`), each `*_json` cell by json_canonical.

    - result checks on the whole of both sides, by aggregates: current rows, unique keys and the key hash sum equal;
    - the 시도's rows by key, a 시군구 (the scope column's first five characters) at a time, a part above PART_ROWS in
      buckets of its key's hash: every key on both sides and every compared value equal. The differing keys are
      counted per column, never printed (they are parcels)."""
    key = contract["current_row_latest"]["key"]
    status, described = run(f"DESCRIBE basin.{old}")
    if not check(f"columns of basin.{old}", 200, status):
        return
    old_columns = [row[0] for row in described]
    new_columns = [column["name"] for column in contract["columns"]]
    compared = [column for column in new_columns if column in old_columns and column not in key
                and column not in BUILD_WRITTEN and not column.endswith("snapshot_id")]
    where = scope_filter(new_columns, sido)
    if where is not None and not where.startswith("WHERE "):
        check("T17 scope", "a 시도 column", where)
        return
    whole = {"old": current_rows(contract, f"basin.{old}", old_columns, None),
             "new": current_rows(contract, f"lk.{new}", new_columns, None)}
    totals = {}
    for side, relation in whole.items():
        inputs = "max(source_snapshot_id)" if "source_snapshot_id" in (old_columns if side == "old" else new_columns) else "NULL"
        status, rows = run(f"SELECT count(*), count(DISTINCT ({', '.join(key)})), sum(hash({', '.join(key)}))::VARCHAR, "
                           f"{inputs} FROM {relation} s")
        if not check(f"aggregates of the {side} side", 200, status):
            return
        totals[side] = rows[0]
    emit(note="T17 takeover sides", old=old, new=new, scope=where, key=key, compared=compared,
         old_rows=totals["old"][0], new_rows=totals["new"][0], old_inputs=totals["old"][3], new_inputs=totals["new"][3])
    check("T17 result: equal current rows, whole table", totals["old"][0], totals["new"][0])
    check("T17 result: keys unique on the old side", totals["old"][0], totals["old"][1])
    check("T17 result: keys unique on the new side", totals["new"][0], totals["new"][1])
    check("T17 result: equal key hash sum, whole table", totals["old"][2], totals["new"][2])
    part = next(column for column, _ in SCOPE_COLUMNS if column in new_columns) if where else key[0]

    def scoped(code, bucket=0, buckets=1):
        """Both sides' current rows of the 시도, of one part when `code` is given and of one bucket of its key's hash
        when there are several (the filters go below the current-row rule, so a part reads only its own rows; a key's
        versions share its hash, so the rule still sees them all)."""
        condition = where or ""
        if code is not None:
            condition = f"{condition} AND " if condition else "WHERE "
            condition += f"substr({part}, 1, 5) = '{code}'"
        if buckets > 1:
            condition += f" AND hash({', '.join(key)}) % {buckets} = {bucket}"
        return {"old": current_rows(contract, f"basin.{old}", old_columns, condition or None),
                "new": current_rows(contract, f"lk.{new}", new_columns, condition or None)}

    status, parts = run("SELECT code, max(n) FROM ("
                        + " UNION ALL ".join(f"SELECT substr({part}, 1, 5) AS code, count(*) AS n FROM {relation} s GROUP BY 1"
                                             for relation in scoped(None).values())
                        + ") GROUP BY code")
    if not check("T17 parts of the 시도", 200, status):
        return
    selected = ", ".join([*key, *compared])
    found = {"keys_old_only": 0, "keys_new_only": 0, "rows_equal": 0, "rows_differ": 0}
    differ = {column: 0 for column in compared}
    for code, rows_in_part in sorted(parts, key=lambda row: row[0] or ""):
        if code is None:
            check("T17 every row of the 시도 has its part", "a code", code)
            return
        buckets = max(1, -(-int(rows_in_part) // PART_ROWS))
        for bucket in range(buckets):
            sides = {}
            for side, relation in scoped(code, bucket, buckets).items():
                status, rows = run(f"SELECT {selected} FROM {relation} s")
                if not check(f"rows of the {side} side in a part", 200, status, part=code, bucket=bucket):
                    return
                sides[side] = {tuple(row[:len(key)]): tuple(json_canonical(value) if column.endswith("_json") else value
                                                            for column, value in zip(compared, row[len(key):], strict=True))
                               for row in rows}
                del rows
            old_rows, new_rows = sides["old"], sides["new"]
            found["keys_old_only"] += len(old_rows.keys() - new_rows.keys())
            found["keys_new_only"] += len(new_rows.keys() - old_rows.keys())
            for item in old_rows.keys() & new_rows.keys():
                if old_rows[item] == new_rows[item]:
                    found["rows_equal"] += 1
                    continue
                found["rows_differ"] += 1
                for column, before, after in zip(compared, old_rows[item], new_rows[item], strict=True):
                    differ[column] += before != after
    emit(note="T17 takeover, the 시도 by key", parts=len(parts), **found,
         differ={column: count for column, count in differ.items() if count})
    check("T17 every key of the 시도 on both sides", 0, found["keys_old_only"] + found["keys_new_only"])
    check("T17 every value of the 시도 equal", 0, found["rows_differ"], rows_equal=found["rows_equal"])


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
    - ingested_at_utc by presence: every row of the new side has one, when the table has the column.

    A versions table that replaces a served Gold (its contract's row_versions names it) is compared as a takeover
    instead (step_lake_takeover): it is rebuilt from its inputs, not loaded from Bronze objects."""
    with open(TABLE_CONTRACTS, encoding="utf-8") as file:
        contracts = json.load(file)["contracts"]
    contract = contracts[new]
    if (contract.get("row_versions") or {}).get("replaces"):
        con = duckdb_connect()
        os.environ["SHOW_ERROR_MESSAGES"] = "true"
        ok, run = attach_both(con)
        if ok:
            step_lake_takeover(old, new, contract, sido, run)
        return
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


def step_lake_diff_rows(old, new, columns, limit="20"):
    """T17's explanation, row by row (W121g, 2026-12-08): where step_lake_compare finds a count or a hash unequal,
    the rows only one side holds on `columns` (comma-separated, plain names; EXCEPT ALL, so a repeated row counts),
    each side's count and up to `limit` of them, in order. Both tables at their heads, read only."""
    names = [name.strip() for name in columns.split(",") if name.strip()]
    if not names or not all(re.fullmatch(r"[a-z_][a-z0-9_]*", name) for name in names):
        check("the columns to compare are plain names", "plain names", columns)
        return
    if not limit.isdigit():
        check("the limit is a number", "digits", limit)
        return
    con = duckdb_connect()
    os.environ["SHOW_ERROR_MESSAGES"] = "true"
    ok, run = attach_both(con)
    if not ok:
        return
    listed = ", ".join(names)
    for side, (one, other) in {"old_only": (f"basin.{old}", f"lk.{new}"),
                               "new_only": (f"lk.{new}", f"basin.{old}")}.items():
        only = f"(SELECT {listed} FROM {one} EXCEPT ALL SELECT {listed} FROM {other})"
        status, counted = run(f"SELECT count(*) FROM {only}")
        if not check(f"T17 rows {side}: counted", 200, status):
            return
        status, rows = run(f"SELECT {listed} FROM {only} ORDER BY ALL LIMIT {int(limit)}")
        if not check(f"T17 rows {side}: listed", 200, status):
            return
        emit(note=f"T17 rows {side}", columns=names, count=counted[0][0],
             rows=[[None if value is None else str(value) for value in row] for row in rows])


def step_lake_diff_current(old, new, columns, upto, limit="20", part="0"):
    """T17 of a table of row versions loaded release by release (W121g, 2026-12-08): each side's current rows (the
    contract's current_rows_sql: the newest version of each key, removals left out) of the versions up to `upto`
    (a value of the contract's first newest_first column, e.g. the old side's newest release), compared on `columns`
    as step_lake_diff_rows compares. Two sides that began at different releases keep different first versions of
    the same rows, so their versions differ where the state they make does not.

    With `part` above 0, a part at a time: the rows whose key's first column begins with the same `part` characters
    (2: a PNU's 시도). A key's versions share its first column, so the current-row rule still sees them all, and a
    part's filter is a range on that column, so a side sorted by it reads only the row groups the part holds. In one
    piece, silver.land_use_plan (402,659,127 rows on Basin) filled the task's 16.9 GiB spill disk, as did
    land_ownership (123,103,469) and land_transfer_history (131,850,695); land_characteristic (48,123,950) passed."""
    names = [name.strip() for name in columns.split(",") if name.strip()]
    if not names or not all(re.fullmatch(r"[a-z_][a-z0-9_]*", name) for name in names):
        check("the columns to compare are plain names", "plain names", columns)
        return
    if not re.fullmatch(r"[0-9A-Za-z_:.-]+", upto) or not limit.isdigit() or not part.isdigit():
        check("upto is a plain value, limit and part numbers", "plain", [upto, limit, part])
        return
    with open(TABLE_CONTRACTS, encoding="utf-8") as file:
        contract = json.load(file)["contracts"][new]
    latest = contract.get("current_row_latest") or {}
    template, newest = contract.get("current_rows_sql"), latest.get("newest_first")
    if not template or not newest:
        check(f"{new} keeps versions per key", "current_rows_sql", template)
        return
    con = duckdb_connect()
    os.environ["SHOW_ERROR_MESSAGES"] = "true"
    ok, run = attach_both(con)
    if not ok:
        return
    # Each row as its key and one hash of `columns` (W121g, 2026-12-09): the newest-version window then holds the key,
    # the version and removal columns and the hash, not every compared column (an 887,188-row table with its
    # geometry ran the task out of memory). A table whose current rows also need a predicate is read whole.
    key = latest.get("key") or []
    kept = list(dict.fromkeys([*key, *newest, *([latest["removal_column"]] if latest.get("removal_column") else [])]))
    row_hash = "md5(concat_ws(chr(31), " + ", ".join(
        f"coalesce(CAST({name} AS VARCHAR), chr(30))" for name in names) + "))"
    slim = not contract.get("current_row_predicate") and bool(key)
    listed = ", ".join([*key, "foundation_row_hash"] if slim else names)
    source = (lambda table: f"(SELECT {', '.join(kept)}, {row_hash} AS foundation_row_hash FROM {table})") if slim \
        else (lambda table: table)
    first, width = (key or names)[0], int(part)
    prefixes = [None]
    if width:
        status, found = run(f"SELECT DISTINCT left({first}, {width}) FROM basin.{old} "
                            f"UNION SELECT DISTINCT left({first}, {width}) FROM lk.{new}")
        if not check("T17 parts of the key's first column", 200, status):
            return
        prefixes = sorted((row[0] for row in found), key=lambda value: (value is None, value or ""))

    def bounded(begins):
        """The filter of one part: every row in one piece; the rows without a first key column; or a range on that
        column, which Parquet's row-group bounds can skip by, with the prefix itself, which is exact."""
        if not width:
            return ""
        if begins is None:
            return f" AND {first} IS NULL"
        low = begins.replace("'", "''")
        high = (begins[:-1] + chr(ord(begins[-1]) + 1)).replace("'", "''")
        return f" AND {first} >= '{low}' AND {first} < '{high}' AND left({first}, {width}) = '{low}'"

    found = {"old_only": [0, []], "new_only": [0, []]}
    for begins in prefixes:
        current = {side: template.replace("{columns}", listed).replace("{source}", source(table))
                   .replace("{filter}", f"{newest[0]} <= '{upto}'{bounded(begins)}")
                   for side, table in (("old", f"basin.{old}"), ("new", f"lk.{new}"))}
        for side, (one, other) in {"old_only": (current["old"], current["new"]),
                                   "new_only": (current["new"], current["old"])}.items():
            only = f"(SELECT * FROM ({one}) EXCEPT ALL SELECT * FROM ({other}))"
            status, counted = run(f"SELECT count(*) FROM {only}")
            if not check(f"T17 current rows {side}: counted", 200, status, part=begins):
                return
            found[side][0] += counted[0][0]
            wanted = int(limit) - len(found[side][1])
            if counted[0][0] and wanted > 0:
                status, rows = run(f"SELECT * FROM {only} ORDER BY ALL LIMIT {wanted}")
                if not check(f"T17 current rows {side}: listed", 200, status, part=begins):
                    return
                found[side][1] += [[None if value is None else str(value) for value in row] for row in rows]
    for side, (count, rows) in found.items():
        emit(note=f"T17 current rows {side}", columns=names, listed=listed, upto=upto, parts=len(prefixes),
             count=count, rows=rows)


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


# Today's parcels against the sources that describe them (coordinator 2026-12-09, the owner's priority; W129): the
# current polygons are each 시도's latest V-World edition of silver.parcel_boundary (valid_from_utc is the edition's
# first day, vworld_parcel_editions.rs); a source's current rows are its contract's current_rows_sql, each row dated
# by its edition column. Report name: (table, the SQL that dates a row).
COVERAGE_POLYGONS = "silver.parcel_boundary"
DATED_STRING = "coalesce(try_cast({column} AS DATE), try_strptime({column}, '%Y%m%d')::DATE)"
COVERAGE_SOURCES = {
    "land_register": ("silver.land_forest_ledger", DATED_STRING.format(column="data_reference_date")),
    "land_price": ("silver.land_individual_price", DATED_STRING.format(column="data_reference_date")),
    "land_characteristic": ("silver.land_characteristic", DATED_STRING.format(column="data_reference_date")),
    "land_use_plan": ("silver.land_use_plan", DATED_STRING.format(column="data_reference_date")),
    "building_register": ("silver.building_register_title", "CAST(valid_from_utc AS DATE)"),
}
# Why a PNU is on one side only, the first that holds:
# - area_missing: the other side has no row in its 시군구 at all (a collection gap, not a parcel's);
# - stale_row: the source's row is of an older edition than the source's latest in its 시군구 (a PNU the newer edition
#   no longer has, still current because no removal came);
# - edition_window: a recorded change of the PNU (parcel_number_change_history, parcel_lineage) falls between the two
#   sides' editions, so one side is before it and the other after;
# - reorganized_one_side: the PNU has a recorded change, outside that window: both editions should show it alike;
# - no_history: neither history names the PNU.
COVERAGE_CAUSE = """CASE
    WHEN u.side = 'polygon_only' AND NOT u.source_area THEN 'area_missing'
    WHEN u.side = 'source_only' AND NOT u.polygon_area THEN 'area_missing'
    WHEN u.side = 'source_only' AND u.row_edition < u.source_edition THEN 'stale_row'
    WHEN h.in_window THEN 'edition_window'
    WHEN h.pnu IS NOT NULL THEN 'reorganized_one_side'
    ELSE 'no_history' END"""


# A 법정동 code in force, as silver.legal_dong_code writes its status (legal_dong_code_snapshot_stage.rs EXISTS).
IN_FORCE = "존재"
# The rows of a source whose PNU's 법정동 code (its first ten digits) is not in force: `old_code` when the code list
# holds it abolished, `unlisted` when the list does not hold it; `as_is` of them name a current polygon as they are,
# `rewritten` once a recorded code change (a whole-code or prefix pair of equal length) rewrites the code.
COVERAGE_CODES = (
    "CREATE OR REPLACE TEMP TABLE coded AS SELECT substr(pnu, 1, 10) AS code, year({dated}) AS yr, count(*) AS n "
    "FROM {source} WHERE pnu IS NOT NULL AND (row_state IS NULL OR row_state <> 'removed') GROUP BY ALL",
    "CREATE OR REPLACE TEMP TABLE cur_coded AS SELECT substr(pnu, 1, 10) AS code, year(edition) AS yr, count(*) AS n "
    "FROM cur GROUP BY ALL",
    "CREATE OR REPLACE TEMP TABLE stale_code AS SELECT a.code, o.code IS NOT NULL AS listed FROM (SELECT DISTINCT code "
    "FROM coded) a LEFT JOIN official o ON o.code = a.code WHERE o.in_force IS NOT TRUE",
    "CREATE OR REPLACE TEMP TABLE code_map AS SELECT DISTINCT s.code, c.new_code || substr(s.code, length(c.old_code) "
    "+ 1) AS new_code FROM stale_code s JOIN code_change c ON starts_with(s.code, c.old_code) "
    "AND length(c.new_code) = length(c.old_code)",
    "CREATE OR REPLACE TEMP TABLE stale_rows AS SELECT r.pnu, {dated} AS edition, s.listed FROM {source} r "
    "JOIN stale_code s ON s.code = substr(r.pnu, 1, 10) WHERE r.row_state IS NULL OR r.row_state <> 'removed'",
)
COVERAGE_CODE_COUNTS = (
    "SELECT 'latest', NULL, sum(c.n), coalesce(sum(c.n) FILTER (WHERE s.listed), 0), "
    "coalesce(sum(c.n) FILTER (WHERE NOT s.listed), 0) FROM cur_coded c LEFT JOIN stale_code s ON s.code = c.code "
    "UNION ALL SELECT 'past', a.yr, sum(a.n - coalesce(c.n, 0)), "
    "coalesce(sum(a.n - coalesce(c.n, 0)) FILTER (WHERE s.listed), 0), "
    "coalesce(sum(a.n - coalesce(c.n, 0)) FILTER (WHERE NOT s.listed), 0) FROM coded a "
    "LEFT JOIN cur_coded c ON c.code = a.code AND c.yr IS NOT DISTINCT FROM a.yr "
    "LEFT JOIN stale_code s ON s.code = a.code GROUP BY a.yr")
COVERAGE_CODE_REACH = (
    "SELECT CASE WHEN EXISTS (SELECT 1 FROM cur c WHERE c.pnu = o.pnu AND c.edition IS NOT DISTINCT FROM o.edition) "
    "THEN 'latest' ELSE 'past' END AS part, year(o.edition) AS yr, count(*), "
    "count(*) FILTER (WHERE EXISTS (SELECT 1 FROM poly p WHERE p.pnu = o.pnu)), "
    "count(*) FILTER (WHERE EXISTS (SELECT 1 FROM code_map m JOIN poly p ON p.pnu = m.new_code || substr(o.pnu, 11) "
    "WHERE m.code = substr(o.pnu, 1, 10))) FROM stale_rows o GROUP BY ALL")


def coverage_codes(name, source, dated, step):
    """A source's rows by whether their PNU's 법정동 code is in force (COVERAGE_CODES): the latest edition's and each
    past year's rows, old_code and unlisted among them, and how many of those reach a current polygon."""
    for number, sql in enumerate(COVERAGE_CODES):
        if step(f"{name}: codes, step {number + 1}", sql.format(source=source, dated=dated)) is None:
            return None
    counts = step(f"{name}: codes, counted", COVERAGE_CODE_COUNTS)
    reach = step(f"{name}: codes, reach", COVERAGE_CODE_REACH)
    if counts is None or reach is None:
        return None
    codes = {"latest": {}, "past_by_year": {}}
    for part, year, rows, old_code, unlisted in counts:
        into = codes["latest"] if part == "latest" else codes["past_by_year"].setdefault(str(year), {})
        into.update(rows=rows, old_code=old_code, unlisted=unlisted)
    for part, year, stale, as_is, rewritten in reach:
        into = codes["latest"] if part == "latest" else codes["past_by_year"].setdefault(str(year), {})
        into["stale_reach"] = {"rows": into.get("stale_reach", {}).get("rows", 0) + stale,
                               "as_is": into.get("stale_reach", {}).get("as_is", 0) + as_is,
                               "rewritten": into.get("stale_reach", {}).get("rewritten", 0) + rewritten}
    codes["past_by_year"] = dict(sorted(codes["past_by_year"].items()))
    return codes


def step_lake_parcel_coverage():
    """How complete today's parcels are, read only: the current polygons against the land register (NA/29), the
    individual land price (NA/6), the land characteristics (NA/4), the land use plan (NA/14) and the building register
    (its title part's PNUs), each a count of PNUs on both sides, on the polygons only and on the source only, by 시도
    (the PNU's first two digits), the one-side PNUs by cause (COVERAGE_CAUSE); each side's edition dates; and two
    examples of every cause as their 시군구, editions and change, never a PNU. Each table is read on this catalog when
    it has rows here, else on Basin.

    These sources are not normalised (their pnu_resolution exemption: the PNU is used as given; coordinator
    2026-12-09), so each also counts its rows whose PNU's 법정동 code is not in force in the latest code list
    (COVERAGE_CODES), for its current rows (the latest edition) and its other rows (the past years, by the year of
    their edition), and of those how many reach a current polygon as they are and once the recorded code change
    (silver.legal_dong_code_change) rewrites their code."""
    with open(TABLE_CONTRACTS, encoding="utf-8") as file:
        contracts = json.load(file)["contracts"]
    con = duckdb_connect()
    con.execute("SET preserve_insertion_order=false")
    os.environ["SHOW_ERROR_MESSAGES"] = "true"
    ok, run = attach_both(con)
    if not ok:
        return

    def relation(table, required=True):
        for catalog in ("lk", "basin"):
            status, rows = run(f"SELECT count(*) FROM (SELECT 1 FROM {catalog}.{table} LIMIT 1)")
            if status == 200 and rows[0][0]:
                return f"{catalog}.{table}"
        if required:
            check(f"{table} has rows on a catalog", "lk or basin", None)
        else:
            emit(note=f"coverage: {table} has no rows on either catalog, its changes are left out")
        return None

    def step(label, sql):
        status, rows = run(sql)
        return rows if check(label, 200, status) else None

    polygons = relation(COVERAGE_POLYGONS)
    if not polygons:
        return
    changes = relation("silver.parcel_number_change_history", required=False)
    lineage = relation("silver.parcel_lineage", required=False)
    official = relation("silver.legal_dong_code")
    if not official:
        return
    code_changes = relation("silver.legal_dong_code_change", required=False)
    lineage_date = DATED_STRING.format(column="effective_date")
    recorded = [*([f"SELECT old_pnu AS pnu, changed_on AS changed, reason_code AS why FROM {changes} "
                   "WHERE quarantine_reason IS NULL AND old_pnu IS NOT NULL",
                   f"SELECT new_pnu, changed_on, reason_code FROM {changes} "
                   "WHERE quarantine_reason IS NULL AND new_pnu IS NOT NULL"] if changes else []),
                *([f"SELECT predecessor_pnu, {lineage_date}, relation FROM {lineage} WHERE predecessor_pnu IS NOT NULL",
                   f"SELECT successor_pnu, {lineage_date}, relation FROM {lineage} WHERE successor_pnu IS NOT NULL"]
                  if lineage else [])]
    for label, sql in (
            ("the polygons' editions", f"CREATE TEMP TABLE poly_edition AS SELECT sido_code, max(valid_from_utc) AS "
                                       f"edition FROM {polygons} GROUP BY sido_code"),
            ("the current polygons", f"CREATE TEMP TABLE poly AS SELECT DISTINCT p.pnu, CAST(e.edition AS DATE) AS "
                                     f"edition FROM {polygons} p JOIN poly_edition e ON p.sido_code = e.sido_code "
                                     f"AND p.valid_from_utc = e.edition WHERE p.pnu IS NOT NULL"),
            ("the polygons' 시군구", "CREATE TEMP TABLE poly_area AS SELECT DISTINCT substr(pnu, 1, 5) AS sigungu FROM poly"),
            ("the recorded changes", "CREATE TEMP TABLE hist (pnu VARCHAR, changed DATE, why VARCHAR)"),
            *((("the recorded changes, read", f"INSERT INTO hist {select}") for select in recorded)),
            ("the codes in force", f"CREATE TEMP TABLE official AS SELECT region_cd AS code, status = '{IN_FORCE}' AS "
                                   f"in_force FROM {official} WHERE snapshot_date = (SELECT max(snapshot_date) FROM "
                                   f"{official})"),
            ("the code changes", "CREATE TEMP TABLE code_change (old_code VARCHAR, new_code VARCHAR)"),
            *((("the code changes, read", f"INSERT INTO code_change SELECT DISTINCT old_code, new_code FROM "
                                         f"{code_changes} WHERE old_code IS NOT NULL AND new_code IS NOT NULL "
                                         "AND old_code <> new_code"),) if code_changes else ())):
        if step(label, sql) is None:
            return
    rows = step("the polygons' editions, listed", "SELECT sido_code, CAST(edition AS DATE)::VARCHAR, "
                "(SELECT count(*) FROM poly WHERE substr(pnu, 1, 2) = e.sido_code) FROM poly_edition e ORDER BY 1")
    if rows is None:
        return
    emit(note="coverage: polygons", table=polygons, by_sido={sido: {"edition": edition, "parcels": parcels}
                                                             for sido, edition, parcels in rows})
    for name, (table, dated) in COVERAGE_SOURCES.items():
        source = relation(table)
        template = contracts[table].get("current_rows_sql")
        if source is None or not check(f"{table} has a current-row rule", True, bool(template)):
            continue
        current = template.replace("{columns}", "*").replace("{source}", source).replace("{filter}", "TRUE")
        for label, sql in (
                (f"{name}: current rows", f"CREATE OR REPLACE TEMP TABLE cur AS SELECT pnu, {dated} AS edition "
                                          f"FROM ({current}) WHERE pnu IS NOT NULL"),
                (f"{name}: current PNUs", "CREATE OR REPLACE TEMP TABLE src AS SELECT pnu, max(edition) AS edition "
                                          "FROM cur GROUP BY pnu"),
                (f"{name}: editions by 시군구", "CREATE OR REPLACE TEMP TABLE src_area AS SELECT substr(pnu, 1, 5) AS "
                                             "sigungu, max(edition) AS edition FROM src GROUP BY 1"),
                (f"{name}: one side only", "CREATE OR REPLACE TEMP TABLE unmatched AS SELECT j.pnu, j.side, "
                 "substr(j.pnu, 1, 5) AS sigungu, CAST(pe.edition AS DATE) AS polygon_edition, sa.edition AS "
                 "source_edition, j.row_edition, pa.sigungu IS NOT NULL AS polygon_area, sa.sigungu IS NOT NULL AS "
                 "source_area FROM (SELECT coalesce(p.pnu, s.pnu) AS pnu, CASE WHEN s.pnu IS NULL THEN 'polygon_only' "
                 "ELSE 'source_only' END AS side, s.edition AS row_edition FROM poly p FULL JOIN src s ON p.pnu = s.pnu "
                 "WHERE p.pnu IS NULL OR s.pnu IS NULL) j "
                 "LEFT JOIN poly_edition pe ON pe.sido_code = substr(j.pnu, 1, 2) "
                 "LEFT JOIN poly_area pa ON pa.sigungu = substr(j.pnu, 1, 5) "
                 "LEFT JOIN src_area sa ON sa.sigungu = substr(j.pnu, 1, 5)"),
                (f"{name}: causes", "CREATE OR REPLACE TEMP TABLE caused AS SELECT u.*, " + COVERAGE_CAUSE + " AS cause, "
                 "h.changed, h.why FROM unmatched u LEFT JOIN (SELECT u2.pnu, bool_or(h2.changed > "
                 "least(u2.polygon_edition, u2.source_edition) AND h2.changed <= greatest(u2.polygon_edition, "
                 "u2.source_edition)) AS in_window, max(h2.changed) AS changed, arg_max(h2.why, h2.changed) AS why "
                 "FROM unmatched u2 JOIN hist h2 ON h2.pnu = u2.pnu GROUP BY u2.pnu) h ON h.pnu = u.pnu")):
            if step(label, sql) is None:
                return
        both = step(f"{name}: on both sides", "SELECT substr(p.pnu, 1, 2), count(*) FROM poly p JOIN src s "
                    "ON p.pnu = s.pnu GROUP BY 1")
        one = step(f"{name}: one side by cause", "SELECT substr(pnu, 1, 2), side, cause, count(*) FROM caused "
                   "GROUP BY ALL")
        editions = step(f"{name}: editions by 시도", "SELECT substr(sigungu, 1, 2), min(edition)::VARCHAR, "
                        "max(edition)::VARCHAR, mode(edition)::VARCHAR, count(*) FROM src_area GROUP BY 1")
        examples = step(f"{name}: examples", "SELECT side, cause, sigungu, polygon_edition::VARCHAR, "
                        "source_edition::VARCHAR, row_edition::VARCHAR, changed::VARCHAR, why FROM (SELECT *, "
                        "row_number() OVER (PARTITION BY side, cause ORDER BY hash(pnu)) AS n FROM caused) "
                        "WHERE n <= 2 ORDER BY side, cause")
        if None in (both, one, editions, examples):
            return
        codes = coverage_codes(name, source, dated, step)
        if codes is None:
            return
        by_sido = {}
        for sido, count in both:
            by_sido.setdefault(sido, {})["both"] = count
        for sido, side, cause, count in one:
            by_sido.setdefault(sido, {}).setdefault(side, {})[cause] = count
        emit(note=f"coverage: {name}", table=source, by_sido=dict(sorted(by_sido.items(), key=lambda item: item[0] or "")),
             editions={sido: {"min": low, "max": high, "most": most, "sigungu": count}
                       for sido, low, high, most, count in editions},
             examples=[dict(zip(("side", "cause", "sigungu", "polygon_edition", "source_edition", "row_edition",
                                 "changed", "why"), row, strict=True)) for row in examples], codes=codes)


STEPS = {
    "health": lambda: step_health(),
    "lake-parcel-coverage": lambda: step_lake_parcel_coverage(),
    "lake-mints": lambda count, workers="50", table="silver.w109_smoke": step_lake_mints(count, workers, table),
    "lake-migrate": lambda source: step_lake_migrate(source),
    "lake-migrate-history": lambda target: step_lake_migrate_history(target),
    "lake-compare": lambda old, new, sido=None: step_lake_compare(old, new, sido),
    "lake-diff-rows": lambda old, new, columns, limit="20": step_lake_diff_rows(old, new, columns, limit),
    "lake-diff-current": lambda old, new, columns, upto, limit="20", part="0": step_lake_diff_current(
        old, new, columns, upto, limit, part),
    "lake-rebuild-drop": lambda table: step_lake_rebuild_drop(table),
    "lake-probe-drop": lambda: step_lake_probe_drop(),
}

sys.exit(run(STEPS, sys.argv[1:]))
