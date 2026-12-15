"""Prod's acceptance task (acceptance.tf): the A1 tests that need prod, root ADR-0624 decisions 4-4 and 4-7.

python -I -c <loader; this file> <step> [args]: the shared part (common.py) comes as the module `common`. Steps:
health; lake-mints <count> [workers] [namespace.table] (T13, common); lake-migrate <namespace.table> (T17);
lake-migrate-history <namespace.table> (a migrated-state table with its history);
lake-compare <basin namespace.table> <lakekeeper namespace.table> [시도 code] (T17 of a rebuild, W109e); lake-probe-drop;
lake-takeover-accounting <basin namespace.table> <lakekeeper namespace.table> (each one-side key of the 실거래 takeover
by its cause, W129);
lake-release-sets [moved|namespace.table,...] [skip] (the releases each catalog holds of each table, T17's first check);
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
    basin,
    basin_get,
    basin_load,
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
import measure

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
    loaded = basin_load(source)
    return None if loaded is None else loaded["metadata"]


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


JSON_KINDS = {dict: "object", list: "array", str: "string", bool: "boolean", int: "number", float: "number",
              type(None): "null"}
# A member that names its array element (a round's 공매조건번호, an item's 관리번호, a file's sha256): the element's
# identity, by which the two sides' elements of one array are paired.
ELEMENT_KEY = re.compile(r"(_no|_nsq|_id|_number|_seq|sha256)$")
# Every path: a document's paths are its schema's, a few hundred at most (the 공매 kind's 262, W136 12-10).
PATHS_SHOWN = 1000
# A member holding a code or a count, never a name or an address: its paired elements' old→new values are shown, the
# five most frequent, so a systematic change (a form) is told from mixed ones (the data moving).
CODE_MEMBER = re.compile(r"(_cd|_code|_yn|_nft|_count)$")


def json_leaves(value, path, into):
    """A document as its paths, each with what it holds: (kind, value) of every node at the path, arrays collapsed to
    `[]` (the method of #2264's (a), takeover/fields.rs: a path and the kind of its value). A container's value is
    None, so only its kind and its leaves count."""
    kind = JSON_KINDS[type(value)]
    if isinstance(value, dict):
        into.setdefault(path, []).append((kind, None))
        for name, field in value.items():
            json_leaves(field, f"{path}.{name}", into)
    elif isinstance(value, list):
        into.setdefault(path, []).append((kind, None))
        for item in value:
            json_leaves(item, f"{path}[]", into)
    else:
        into.setdefault(path, []).append((kind, json.dumps(value, ensure_ascii=False)))
    return into


def json_elements(value, path, into):
    """Each array's object elements by identity (their ELEMENT_KEY members); an identity two elements of one array
    share, or none, pairs nothing."""
    if isinstance(value, dict):
        for name, field in value.items():
            json_elements(field, f"{path}.{name}", into)
    elif isinstance(value, list):
        for item in value:
            if isinstance(item, dict):
                identity = json.dumps({name: field for name, field in item.items()
                                       if ELEMENT_KEY.search(name) and not isinstance(field, (dict, list))},
                                      sort_keys=True, ensure_ascii=False)
                held = into.setdefault(f"{path}[]", {})
                held[identity] = None if identity == "{}" or identity in held else item
            json_elements(item, f"{path}[]", into)
    return into


class PathDifferences:
    """What the differing documents of a takeover differ in, by path (coordinator 12-10, W136): per path, the rows
    whose values there differ, the rows whose kinds there differ, the rows only one side holds it in, and, among the
    array elements both sides hold under one identity, how many differ there. A path every row differs in while
    its elements, paired, agree is the data moving (rounds closed and opened); one paired elements differ in, or
    whose kinds differ, is the form. Kinds only, never a value (documents carry parcels and names)."""

    def __init__(self):
        self.rows = 0
        self.rows_same_elements = 0
        self.rows_order_only = 0
        self.paired = {}
        self.paths = {}

    def entry(self, path):
        return self.paths.setdefault(path, {"rows_differ": 0, "kinds_differ": 0, "old_only": 0, "new_only": 0,
                                            "paired_differ": 0, "samples": [], "transitions": {}})

    def add(self, before, after):
        old, new = json.loads(before), json.loads(after)
        self.rows += 1
        old_leaves, new_leaves = json_leaves(old, "$", {}), json_leaves(new, "$", {})
        differed = False
        for path in old_leaves.keys() | new_leaves.keys():
            left, right = old_leaves.get(path), new_leaves.get(path)
            entry = None
            if left is None or right is None:
                entry = self.entry(path)
                entry["old_only" if right is None else "new_only"] += 1
            elif sorted(left, key=repr) != sorted(right, key=repr):
                entry = self.entry(path)
                entry["rows_differ"] += 1
                if {kind for kind, _ in left} != {kind for kind, _ in right}:
                    entry["kinds_differ"] += 1
            if entry is None:
                continue
            differed = True
            if len(entry["samples"]) < 3 and (left is None or right is None
                                               or {kind for kind, _ in left} != {kind for kind, _ in right}):
                entry["samples"].append({"old": sorted({kind for kind, _ in left or []}),
                                         "new": sorted({kind for kind, _ in right or []})})
        if not differed:
            self.rows_order_only += 1
        old_elements, new_elements = json_elements(old, "$", {}), json_elements(new, "$", {})
        same = old_elements.keys() == new_elements.keys()
        for array in old_elements.keys() | new_elements.keys():
            left, right = old_elements.get(array, {}), new_elements.get(array, {})
            same = same and left.keys() == right.keys()
            counted = self.paired.setdefault(array, {"old": 0, "new": 0, "paired": 0, "paired_differ": 0})
            counted["old"] += len(left)
            counted["new"] += len(right)
            for identity in left.keys() & right.keys():
                if left[identity] is None or right[identity] is None:
                    continue
                counted["paired"] += 1
                if left[identity] == right[identity]:
                    continue
                counted["paired_differ"] += 1
                inner_old = json_leaves(left[identity], array, {})
                inner_new = json_leaves(right[identity], array, {})
                for path in inner_old.keys() | inner_new.keys():
                    before, after = inner_old.get(path, []), inner_new.get(path, [])
                    if sorted(before, key=repr) != sorted(after, key=repr):
                        entry = self.entry(path)
                        entry["paired_differ"] += 1
                        if CODE_MEMBER.search(path) and len(before) <= 1 and len(after) <= 1:
                            change = (f"{before[0][1] if before else 'absent'}"[:40] + " -> "
                                      + f"{after[0][1] if after else 'absent'}"[:40])
                            entry["transitions"][change] = entry["transitions"].get(change, 0) + 1
        self.rows_same_elements += same

    def emit(self, column):
        # The form first: a path paired elements differ in, whose kinds differ or that one side lacks; then the data.
        shown = sorted(self.paths.items(), key=lambda item: (
            -(item[1]["paired_differ"] + item[1]["kinds_differ"] + item[1]["old_only"] + item[1]["new_only"]),
            -item[1]["rows_differ"], item[0]))
        emit(note="T17 takeover, the paths the differing documents differ in", column=column, rows=self.rows,
             rows_same_elements=self.rows_same_elements, rows_order_only=self.rows_order_only, paired=self.paired,
             paths=len(self.paths), shown=[{"path": path, **entry, "transitions": sorted(
                 entry["transitions"].items(), key=lambda item: (-item[1], item[0]))[:5]}
                 for path, entry in shown[:PATHS_SHOWN]])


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
    paths = {column: PathDifferences() for column in compared if column.endswith("_json")}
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
                    if before != after and column in paths and isinstance(before, str) and isinstance(after, str):
                        paths[column].add(before, after)
    emit(note="T17 takeover, the 시도 by key", parts=len(parts), **found,
         differ={column: count for column, count in differ.items() if count})
    for column, measured in paths.items():
        if measured.rows:
            measured.emit(column)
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


def current_hashed(contract, table, names, condition, carry=()):
    """A table's current rows by its contract (current_rows_sql, `condition` below the rule) as its key and one hash of
    `names`, so the newest-version window holds no compared column (an 887,188-row table with its geometry ran the
    task out of memory, W121g); read whole when its rule needs a predicate; its rows when it keeps no versions. The
    `carry` columns (a release) come along after the others, not in the hash."""
    latest = contract.get("current_row_latest") or {}
    key, newest = latest.get("key") or [], latest.get("newest_first") or []
    template = contract.get("current_rows_sql")
    carry = [column for column in carry if column not in key]
    row_hash = "md5(concat_ws(chr(31), " + ", ".join(
        f"coalesce(CAST({name} AS VARCHAR), chr(30))" for name in names) + "))"
    if not template or not newest:
        listed = [*key, "foundation_row_hash", *carry]
        return f"SELECT {', '.join([*key, f'{row_hash} AS foundation_row_hash', *carry])} FROM {table} WHERE {condition}", \
            listed
    if contract.get("current_row_predicate") or not key:
        listed = list(dict.fromkeys([*names, *carry]))
        return template.replace("{columns}", ", ".join(listed)).replace("{source}", table).replace("{filter}", condition), listed
    kept = list(dict.fromkeys([*key, *newest, *([latest["removal_column"]] if latest.get("removal_column") else []), *carry]))
    listed = list(dict.fromkeys([*key, "foundation_row_hash", *carry]))
    return template.replace("{columns}", ", ".join(listed)).replace(
        "{source}", f"(SELECT {', '.join(kept)}, {row_hash} AS foundation_row_hash FROM {table})").replace(
        "{filter}", condition), listed


def lane_content_columns():
    """Each table's content columns where its lane's contract states them (`compare.content_columns` beside the lane's
    `table`): a change of the row, not the release's own stamps (root ADR-0275)."""
    found, directory = {}, os.path.dirname(TABLE_CONTRACTS)
    for name in sorted(name for name in os.listdir(directory) if name.endswith(".json")):
        with open(os.path.join(directory, name), encoding="utf-8") as file:
            stack = [document := json.load(file)]
        while stack:
            item = stack.pop()
            if isinstance(item, dict):
                compare = item.get("compare")
                if isinstance(item.get("table"), str) and isinstance(compare, dict) and compare.get("content_columns"):
                    found[item["table"]] = list(compare["content_columns"])
                stack.extend(item.values())
            elif isinstance(item, list):
                stack.extend(item)
        if name.startswith("hub-lane-family-"):  # a family entry's are derived: its named columns, pnu, raw_columns
            for lane, entry in document["lanes"].items():  # (hub_lane_family.rs source_document)
                found[f"silver.{lane.replace('-', '_')}"] = [*(c for c in entry["columns"] if c != "mgmt_key"), "pnu", "raw_columns"]
    return found


T17_BATCH_COLUMNS = ("table", "releases_old_only", "releases_new_only", "upto", "old_rows", "new_rows", "keys_old_only",
                     "keys_new_only", "rows_old_only", "rows_new_only", "shared_keys_hash_differs", "verdict")
# What names a release of a table: its vintage, or for a release lane's table (a lane contract's silver_refresh: the
# hub months, the land vintages) the load's source snapshot (`vworldkr-land-ownership:20261025`). T17 compares rows only
# where both catalogs hold the same releases (coordinator 2026-12-10, msg_044ffaa665e8): Lakekeeper's
# silver.land_ownership held 20250831 alone while Basin held 20261025 too, and the batch reported a Gold DIFF that was
# a missing load. Elsewhere source_snapshot_id names no release: a flow table's collection or load batch (Basin's
# Spark loads wrote `20261019T050328Z+c1`) or a Gold build's Silver snapshot, which differ by catalog; those tables are
# compared by Bronze object (lake-compare), not here.
RELEASE_COLUMNS = ("vintage", "source_snapshot_id")
LANE_CONTRACTS = "/opt/foundation-platform/current/infra/lakehouse/contracts"


def release_lane_tables(directory=LANE_CONTRACTS):
    """The tables a release lane writes: every lane contract's silver_refresh table."""
    tables = set()
    for name in sorted(os.listdir(directory)):
        if name.endswith("-source-objects.json"):
            with open(os.path.join(directory, name), encoding="utf-8") as file:
                refresh = json.load(file).get("silver_refresh")
            if refresh:
                tables.add(refresh["table"])
    return frozenset(tables)


def release_column(contract, held, table, lanes):
    """The column naming `table`'s releases on both sides: its vintage (the contract's first newest_first column),
    else source_snapshot_id when a release lane writes it (`lanes`, release_lane_tables); None for any other table."""
    newest = ((contract or {}).get("current_row_latest") or {}).get("newest_first") or []
    named = [*newest[:1], *(["source_snapshot_id"] if table in lanes else [])]
    return next((column for column in named
                 if column in RELEASE_COLUMNS and (column == "vintage" or table in lanes)
                 and column in held["old"] and column in held["new"]), None)


def release_gap(ask, contract, table, held, lanes):
    """(the release column, the releases Basin holds and Lakekeeper does not, the releases only Lakekeeper holds), or
    None for a table without a release column. A release only Lakekeeper holds is a lane that kept loading after the
    move; one only Basin holds is a load Lakekeeper missed."""
    column = release_column(contract, held, table, lanes)
    if column is None:
        return None
    releases = {side: {item[0] for item in ask(f"SELECT DISTINCT {column}::VARCHAR FROM {catalog}.{table}",
                                                f"{side} side's releases")}
                for side, catalog in (("old", "basin"), ("new", "lk"))}
    return (column, sorted(releases["old"] - releases["new"], key=str),
            sorted(releases["new"] - releases["old"], key=str))


# T17 by hash aggregates (coordinator 2026-12-11, msg_e34bd8c43fa9: the data-diff method): each side's current rows are
# counted and their row hashes summed, order-free, per edition and per cell of their key's hash; rows are compared only
# in the cells whose aggregates differ. Nothing holds a whole table: land_ownership's 81.9M rows a side ran the old
# compare (both sides as temp tables, then EXCEPT ALL) out of its 16.8 GiB of temp disk.
T17_CHUNK_ROWS = 20_000_000  # rows of a side one aggregate pass reads
T17_CELLS = 1024  # cells of a chunk's keys, each one aggregate


LEGAL_DONG_SQL = "/opt/foundation-platform/current/crates/publisher/foundation-publisher-silver/src/legal_dong_code_change_stage"
CODE_CHANGES = "lk.silver.legal_dong_code_change"
DONG_NAMES = "lk.silver.legal_dong_code"  # the official 법정동 list; its newest snapshot names each code


def t17_renumbering(ask, contract, table, held, condition):
    """(Basin's side of `table` with each PNU column under the code Lakekeeper's side holds for the same place and the
    first one's source code as t17_source_code, the codes so moved, that column), or None for a table without a PNU column (`pnu`, `*_pnu`). The official code change table renumbers,
    read as every DuckDB stage reads it (legal_dong_code_change_stage: pair_rows.sql, then renumbered_into.sql with
    the codes of Lakekeeper's current rows, under `condition`, as the served ones: its removed rows still hold the
    codes a renumbering left, and a served code is never translated): a 1:1 change only, so 29 and 46 move to 12 (root
    ADR-0372, coordinator 2026-12-12 msg_4b03551dcdc9) and a split or merged dong stays and is a difference."""
    columns = [c for c in held["old"] if (c == "pnu" or c.endswith("_pnu")) and c in held["new"]]
    if not columns:
        return None
    ask(f"CREATE OR REPLACE TEMP TABLE code_changes AS SELECT kind, old_code, new_code, level, effective_date, source "
        f"FROM {CODE_CHANGES} WHERE kind IN ('pair', 'supersession')", "the code change table")
    with open(f"{LEGAL_DONG_SQL}/pair_rows.sql", encoding="utf-8") as file:
        ask(file.read(), "the pairs in force")
    newest = ((contract.get("current_row_latest") or {}).get("newest_first") or [None])[0]
    rule = contract if contract.get("current_rows_sql") and newest in held["new"] else {**contract, "current_rows_sql": None}
    current, _ = current_hashed(rule, f"lk.{table}", columns, condition)
    ask("CREATE OR REPLACE TEMP TABLE served_codes AS " + " UNION ".join(
        f"SELECT DISTINCT substr({c}, 1, 10) AS code FROM ({current}) WHERE {c} IS NOT NULL" for c in columns),
        "the codes of Lakekeeper's current rows")
    with open(f"{LEGAL_DONG_SQL}/renumbered_into.sql", encoding="utf-8") as file:
        ask(file.read(), "the renumbering")
    moved = ask("SELECT count(*) FROM renumbering WHERE src IN ("
                + " UNION ".join(f"SELECT DISTINCT substr({c}, 1, 10) FROM basin.{table}" for c in columns) + ")",
                "Basin's codes renumbered")[0][0]
    ask(f"CREATE OR REPLACE TEMP TABLE t17_names AS SELECT region_cd, any_value(full_name) AS full_name FROM {DONG_NAMES} "
        f"WHERE snapshot_date = (SELECT max(snapshot_date) FROM {DONG_NAMES}) GROUP BY region_cd", "the official dong names")
    joins = " ".join(f"LEFT JOIN renumbering r{i} ON substr(o.{c}, 1, 10) = r{i}.src" for i, c in enumerate(columns))
    replaced = ", ".join(f"coalesce(r{i}.dst || substr(o.{c}, 11), o.{c}) AS {c}" for i, c in enumerate(columns))
    return (f"(SELECT o.* REPLACE ({replaced}), substr(o.{columns[0]}, 1, 10) AS t17_source_code "
            f"FROM basin.{table} o {joins}) renumbered", moved, columns[0])


def t17_relation(rule, source, names, condition, scope, edition):
    """(a side's current rows of the chunk `scope` = (chunks, chunk, part) of `source` as a relation, the compared
    columns): the key and the row hash, or the content columns when the rule needs a predicate; `edition` carried beside."""
    chunks, chunk, part = scope
    below = condition + (f" AND {part} % {chunks} = {chunk}" if chunks > 1 else "")
    sql, listed = current_hashed(rule, source, names, below, [edition] if edition else [])
    return f"({sql})", [column for column in listed if column != edition]


def t17_cell(compared, key, chunks):
    """The cell of a row within its chunk: from its key's hash (the chunk took its remainder), else its whole row's."""
    if key and all(column in compared for column in key):
        return f"(hash({', '.join(key)}) // {chunks}) % {T17_CELLS}"
    return f"hash({', '.join(compared)}) % {T17_CELLS}"


def t17_aggregates(ask, relations, table, names, condition, chunks, part, edition, key):
    """{"rows": each side's current rows, "differ": {chunk: [cells whose count or hash sum differ in any edition]}}."""
    rows, differ = {"old": 0, "new": 0}, {}
    for chunk in range(chunks):
        sums = {}
        for side, (rule, source) in relations.items():
            relation, compared = t17_relation(rule, source, names, condition, (chunks, chunk, part), edition)
            found = ask(f"SELECT {t17_cell(compared, key, chunks)}, {edition or 'NULL'}::VARCHAR, count(*), "
                        f"sum(hash({', '.join(compared)}))::VARCHAR FROM {relation} s GROUP BY ALL", f"{side} side's sums")
            sums[side] = {(cell, release): (count, total) for cell, release, count, total in found}
            rows[side] += sum(count for count, _ in sums[side].values())
        cells = sorted({cell for cell, release in sums["old"].keys() | sums["new"].keys()
                        if sums["old"].get((cell, release)) != sums["new"].get((cell, release))})
        if cells:
            differ[chunk] = cells
    return {"rows": rows, "differ": differ}


def t17_content(rule, source, columns, below):
    """A side's current rows of `source` under `below` as `columns` (its rows when it keeps no versions)."""
    newest = (rule.get("current_row_latest") or {}).get("newest_first") or []
    if rule.get("current_rows_sql") and newest:
        return rule["current_rows_sql"].replace("{columns}", ", ".join(columns)).replace("{source}", source).replace(
            "{filter}", below)
    return f"SELECT {', '.join(columns)} FROM {source} WHERE {below}"


def t17_columns(ask, relations, names, condition, scope, key, row, limit, renumbered_by):
    """What differs in the chunk's keys both sides hold whose rows differ (t17_old, t17_new), as data-diff tools report it
    (coordinator 2026-12-15, msg_fbe2cb3017fa): columns_differ, the keys whose values of a column differ, by column. Where
    the code change table moved Basin's codes (`renumbered_by`, t17_renumbering), each differing value of a row is held to
    it, the rows paired by the key and every column that agrees: a code explained is the start of the row's own old and
    new 10-digit codes, a name explained is the official name of its new code (t17_names). values_unexplained and
    rows_unaligned count the rest, with up to `limit` of them (sample_unexplained: key, column, old, new)."""
    k = ", ".join(key)
    ask(f"CREATE OR REPLACE TEMP TABLE t17_keys AS SELECT DISTINCT {k} FROM "
        f"(SELECT * FROM t17_old EXCEPT ALL SELECT * FROM t17_new) INTERSECT SELECT {k} FROM t17_new", "the differing keys")
    if not ask("SELECT count(*) FROM t17_keys", "the differing keys")[0][0]:
        return
    content = [c for c in names if c not in key]
    chunks, chunk, part = scope
    below = condition + (f" AND {part} % {chunks} = {chunk}" if chunks > 1 else "")
    for side, (rule, source) in relations.items():
        extra = ["t17_source_code"] if side == "old" and renumbered_by else []
        ask(f"CREATE OR REPLACE TEMP TABLE t17_c{side} AS SELECT * FROM "
            f"({t17_content(rule, source, [*key, *content, *extra], below)}) s SEMI JOIN t17_keys USING ({k})",
            f"{side} side's differing rows")
    lists = {side: f"(SELECT {k}, " + ", ".join(f"list_sort(list({c}::VARCHAR)) AS {c}" for c in content)
             + f" FROM t17_c{side} GROUP BY {k})" for side in ("old", "new")}
    found = ask("SELECT " + ", ".join(f"count(*) FILTER (WHERE o.{c} IS DISTINCT FROM n.{c})" for c in content)
                + f" FROM {lists['old']} o JOIN {lists['new']} n USING ({k})", "the columns that differ")[0]
    differ = [c for c, count in zip(content, found) if count]
    counts = row.setdefault("columns_differ", {})
    for c, count in zip(content, found):
        if count:
            counts[c] = counts.get(c, 0) + count
    if renumbered_by is None or not differ:
        return
    same = [*key, *(c for c in content if c not in differ)]
    numbered = {side: f"(SELECT *, row_number() OVER (PARTITION BY {', '.join(same)} ORDER BY {', '.join(differ)}) AS t17_rn FROM t17_c{side})"
                for side in ("old", "new")}
    on = " AND ".join([*(f"o.{c} IS NOT DISTINCT FROM n.{c}" for c in same), "o.t17_rn = n.t17_rn"])
    ask(f"CREATE OR REPLACE TEMP TABLE t17_pairs AS SELECT {', '.join(f'o.{c}' for c in key)}, o.t17_source_code, "
        f"substr(n.{renumbered_by}, 1, 10) AS t17_new_code, "
        + ", ".join(f"o.{c}::VARCHAR AS o_{c}, n.{c}::VARCHAR AS n_{c}" for c in differ)
        + f" FROM {numbered['old']} o JOIN {numbered['new']} n ON {on}", "the paired rows")
    paired = ask("SELECT count(*) FROM t17_pairs", "the paired rows")[0][0]
    sizes = [ask(f"SELECT count(*) FROM t17_c{side}", side)[0][0] for side in ("old", "new")]
    row["rows_unaligned"] = row.get("rows_unaligned", 0) + sum(sizes) - 2 * paired
    unexplained = " UNION ALL ".join(
        f"SELECT {k}, '{c}' AS t17_column, o_{c} AS t17_old, n_{c} AS t17_new FROM t17_pairs p "
        f"LEFT JOIN t17_names m ON m.region_cd = p.t17_new_code WHERE o_{c} IS DISTINCT FROM n_{c} AND NOT coalesce("
        f"(length(o_{c}) = length(n_{c}) AND o_{c} = substr(t17_source_code, 1, length(o_{c})) "
        f"AND n_{c} = substr(t17_new_code, 1, length(n_{c}))) OR n_{c} = m.full_name, false)" for c in differ)
    row["values_unexplained"] = row.get("values_unexplained", 0) + ask(
        f"SELECT count(*) FROM ({unexplained})", "the values the table does not explain")[0][0]
    held = row.get("sample_unexplained") or []
    if len(held) < int(limit):
        rows = ask(f"SELECT * FROM ({unexplained}) ORDER BY ALL LIMIT {int(limit) - len(held)}", "unexplained samples")
        row["sample_unexplained"] = held + [[None if value is None else str(value) for value in item] for item in rows]
    ask("DROP TABLE IF EXISTS t17_cold; DROP TABLE IF EXISTS t17_cnew; DROP TABLE IF EXISTS t17_pairs", "the differing rows")


def t17_drill(ask, relations, names, condition, scope, cells, key, row, limit, renumbered_by):
    """Adds the rows and keys of the chunk's differing `cells` one side holds and the other does not to `row`, with up to
    `limit` keys of each side's (sample_old_only, sample_new_only), and what differs in the keys both hold (t17_columns);
    only those cells' rows are held."""
    chunks = scope[0]
    for side, (rule, source) in relations.items():
        relation, compared = t17_relation(rule, source, names, condition, scope, None)
        ask(f"CREATE OR REPLACE TEMP TABLE t17_{side} AS SELECT {', '.join(compared)} FROM {relation} s "
            f"WHERE {t17_cell(compared, key, chunks)} IN ({', '.join(str(cell) for cell in cells)})", f"{side} side's cells")
    keyed = bool(key) and all(column in compared for column in key)
    only = {f"{a}_only": f"(SELECT * FROM t17_{a} EXCEPT ALL SELECT * FROM t17_{b})" for a, b in (("old", "new"), ("new", "old"))}
    counts = {"rows_old_only": only["old_only"], "rows_new_only": only["new_only"]}
    k = ", ".join(key)
    if keyed:
        counts.update(keys_old_only=f"(SELECT {k} FROM t17_old EXCEPT SELECT {k} FROM t17_new)",
                      keys_new_only=f"(SELECT {k} FROM t17_new EXCEPT SELECT {k} FROM t17_old)",
                      shared_keys_hash_differs=f"(SELECT DISTINCT {k} FROM {only['old_only']} INTERSECT SELECT {k} FROM t17_new)")
    for name, relation in counts.items():
        row[name] += ask(f"SELECT count(*) FROM {relation}", name)[0][0]
    for side, relation in only.items():
        held = row.get(f"sample_{side}") or []
        if len(held) < int(limit):
            rows = ask(f"SELECT DISTINCT {k if keyed else '*'} FROM {relation} ORDER BY ALL LIMIT {int(limit) - len(held)}", side)
            row[f"sample_{side}"] = held + [[None if value is None else str(value) for value in item] for item in rows]
    if keyed:
        t17_columns(ask, relations, names, condition, scope, key, row, limit, renumbered_by)
    ask("DROP TABLE IF EXISTS t17_old; DROP TABLE IF EXISTS t17_new", "the cells' tables")


class T17Unreadable(Exception):
    """What kept the batch from comparing a table: that table's verdict."""


def t17_one(run, contract, table, declared, limit):
    """One row of the batch result: both sides' current rows at the newest release both hold (if none, as when one lane
    is a release behind, each side's current rows "across releases"), by key and row hash (the content columns: the lane's,
    else every column both hold but the key, version, removal and the load's and the build's own), and up to `limit`
    keys of each side's rows the other does not hold. The rows are compared by hash aggregates (t17_aggregates) and
    held only in the cells whose aggregates differ (t17_drill)."""
    row = {**dict.fromkeys(T17_BATCH_COLUMNS), "table": table}

    def ask(sql, what):
        status, rows = run(sql)
        if status != 200:
            raise T17Unreadable(f"{what}: {status}")
        return rows

    try:
        if contract is None:
            raise T17Unreadable("no contract")
        held = {s: [i[0] for i in ask(f"DESCRIBE {c}.{table}", f"{s} side unreadable")] for s, c in (("old", "basin"), ("new", "lk"))}
        # The releases first: rows compared across a release one side lacks would report a missed load as a DIFF.
        gap = release_gap(ask, contract, table, held, release_lane_tables())
        if gap is not None:
            column, missing, ahead = gap
            row["releases_old_only"], row["releases_new_only"] = len(missing), len(ahead)
            if missing:
                raise T17Unreadable(f"Lakekeeper lacks {len(missing)} {column} release(s) Basin holds: "
                                    + ", ".join(str(item) for item in missing[:int(limit)]))
        latest = contract.get("current_row_latest") or {}
        key, newest = latest.get("key") or [], latest.get("newest_first") or []
        own = {*key, *newest, latest.get("removal_column"), *BUILD_WRITTEN, *LOAD_WRITTEN}
        names = declared or [c for c in held["new"] if c in held["old"] and c not in own and not c.endswith("snapshot_id")]
        missing = [c for c in [*key, *names] if c not in held["old"] or c not in held["new"]]
        if missing:
            raise T17Unreadable(f"columns not on both sides: {', '.join(missing)}")
        condition = "TRUE"
        if contract.get("current_rows_sql") and newest and newest[0] not in BUILD_WRITTEN:
            heads = [ask(f"SELECT max({newest[0]})::VARCHAR FROM {c}.{table}", f"newest of {c}")[0][0] for c in ("basin", "lk")]
            if None in heads:
                raise T17Unreadable(f"{'old' if heads[0] is None else 'new'} side is empty")
            row["upto"] = min(heads)
            condition = f"{newest[0]} <= '{row['upto'].replace(chr(39), chr(39) * 2)}'"
        edition = gap[0] if gap is not None and all(gap[0] in held[s] for s in held) else None
        # A table above T17_CHUNK_ROWS is read a chunk of its keys at a time, the filter below the current-row rule (a
        # key's versions share its hash, so the rule still sees them all); a rule that needs a predicate is read whole.
        sizes = [ask(f"SELECT count(*) FROM {c}.{table}", f"rows of {c}")[0][0] for c in ("basin", "lk")]
        chunks = 1 if contract.get("current_row_predicate") else max(1, -(-max(sizes) // T17_CHUNK_ROWS))
        part = f"hash({', '.join(key or names)})"
        sources = {"old": f"basin.{table}", "new": f"lk.{table}"}
        renumbered = t17_renumbering(ask, contract, table, held, condition)
        renumbered_by = None
        if renumbered:
            sources["old"], row["renumbered_codes"], renumbered_by = renumbered
        for _attempt in ("at the common release", "current against current"):
            relations = {}
            for side in ("old", "new"):  # a side keeping no versions (Basin gold) is its rows
                rule = contract if not newest or newest[0] in held[side] else {**contract, "current_rows_sql": None}
                relations[side] = (rule, sources[side])
            found = t17_aggregates(ask, relations, table, names, condition, chunks, part, edition, key)
            row["old_rows"], row["new_rows"] = found["rows"]["old"], found["rows"]["new"]
            if row["upto"] is None or row["upto"].startswith("no common") or 0 not in (row["old_rows"], row["new_rows"]):
                break
            row["upto"], condition = f"no common release: old {heads[0]}, new {heads[1]}", "TRUE"
        compared = t17_relation(*relations["new"], names, condition, (chunks, 0, part), None)[1]
        keyed = bool(key) and all(column in compared for column in key)
        row["cells_differ"] = sum(len(cells) for cells in found["differ"].values())
        for name in ("rows_old_only", "rows_new_only", *(("keys_old_only", "keys_new_only", "shared_keys_hash_differs")
                                                         if keyed else ())):
            row[name] = 0
        for chunk, cells in sorted(found["differ"].items()):
            t17_drill(ask, relations, names, condition, (chunks, chunk, part), cells, key, row, limit, renumbered_by)
    except T17Unreadable as stop:
        row["verdict"] = str(stop)
        return row
    finally:
        run("DROP TABLE IF EXISTS t17_old; DROP TABLE IF EXISTS t17_new")
    across = " across releases" if str(row["upto"]).startswith("no common") else ""
    # Rows that differ pass only where the code change table explains every difference (coordinator 2026-12-15): no key
    # on one side, and each differing value of every paired row the table's mapping of its old one.
    explained = (row.get("renumbered_codes") is not None and not row.get("keys_old_only") and not row.get("keys_new_only")
                 and row.get("columns_differ") and not row.get("values_unexplained") and not row.get("rows_unaligned"))
    differs = row["rows_old_only"] or row["rows_new_only"]
    row["verdict"] = ("PASS by the code change table" if differs and explained else "DIFF" if differs else "PASS") + across
    return row


def listed_tables(run, tables, skip):
    """`tables`: `moved` (every table both catalogs hold) or a comma-separated list, less `skip`; None when the
    catalogs cannot list them."""
    names = tables.split(",")
    if tables == "moved":
        status, rows = run(" INTERSECT ".join(f"SELECT table_schema || '.' || table_name FROM information_schema.tables "
                                              f"WHERE table_catalog = '{catalog}'" for catalog in ("basin", "lk")) + " ORDER BY 1")
        if not check("tables both catalogs hold", 200, status):
            return None
        names = [item[0] for item in rows]
    return [name for name in names if name not in set(skip.split(","))]


def step_lake_release_sets(tables="moved", skip=""):
    """T17's release check alone, over every moved table (coordinator 2026-12-10, msg_044ffaa665e8): per table, the
    releases Basin holds that Lakekeeper lacks and those only Lakekeeper holds (release_gap). A table with no release
    column (release_column: a flow table, a Gold build) has none and is compared by object (lake-compare). A line per
    table, then one result table; it fails while Lakekeeper lacks a release of any table."""
    plain = [*([] if tables == "moved" else tables.split(",")), *filter(None, skip.split(","))]
    if not all(re.fullmatch(r"[a-z_][a-z0-9_]*\.[a-z_][a-z0-9_]*", name) for name in plain):
        check("tables are namespace.table names", "plain names", [tables, skip])
        return
    with open(TABLE_CONTRACTS, encoding="utf-8") as file:
        contracts = json.load(file)["contracts"]
    con = duckdb_connect()
    ok, run = attach_both(con)
    if not ok:
        return
    names = listed_tables(run, tables, skip)
    if names is None:
        return
    lanes = release_lane_tables()
    result = []
    for name in names:
        row = {"table": name, "column": None, "old_only": None, "new_only": None, "missing": None}
        try:
            held = {}
            for side, catalog in (("old", "basin"), ("new", "lk")):
                status, rows = run(f"DESCRIBE {catalog}.{name}")
                if status != 200:
                    raise T17Unreadable(f"{side} side unreadable: {status}")
                held[side] = [item[0] for item in rows]

            def ask(sql, what):
                status, rows = run(sql)
                if status != 200:
                    raise T17Unreadable(f"{what}: {status}")
                return rows

            gap = release_gap(ask, contracts.get(name), name, held, lanes)
            if gap is not None:
                row["column"], missing, ahead = gap
                row.update(old_only=len(missing), new_only=len(ahead), missing=[str(item) for item in missing[:10]])
        except T17Unreadable as stop:
            row["missing"] = str(stop)
        emit(note="release sets row", **row)
        result.append(row)
    columns = ("table", "column", "old_only", "new_only", "missing")
    emit(note="release sets result", columns=list(columns), rows=[[row[c] for c in columns] for row in result])
    lacking = [row["table"] for row in result if row["old_only"] or isinstance(row["missing"], str)]
    check("Lakekeeper holds every release Basin holds", 0, len(lacking), lacking=lacking)


def step_lake_diff_batch(tables="moved", skip="", limit="5"):
    """T17 of every remaining moved table in one task (coordinator, 2026-12-10; lake-diff-rows and lake-diff-current
    folded in): `tables` is `moved` (both catalogs hold it) or a comma-separated list, less `skip`, each compared by
    t17_one at the lesser head of its first newest_first column. A line per table as it ends, then one result table."""
    plain = [*([] if tables == "moved" else tables.split(",")), *filter(None, skip.split(","))]
    if not limit.isdigit() or not all(re.fullmatch(r"[a-z_][a-z0-9_]*\.[a-z_][a-z0-9_]*", name) for name in plain):
        check("tables are namespace.table names and the limit a number", "plain names, digits", [tables, skip, limit])
        return
    with open(TABLE_CONTRACTS, encoding="utf-8") as file:
        contracts = json.load(file)["contracts"]
    declared = lane_content_columns()
    con = duckdb_connect()
    os.environ["SHOW_ERROR_MESSAGES"] = "true"
    ok, run = attach_both(con)
    if not ok:
        return
    names = listed_tables(run, tables, skip)
    if names is None:
        return
    emit(note="T17 batch tables", count=len(names), tables=names)
    result = []
    for name in names:
        started = time.monotonic()
        row = t17_one(run, contracts.get(name), name, declared.get(name), limit)
        emit(note="T17 batch row", seconds=round(time.monotonic() - started), **row)
        result.append(row)
    emit(note="T17 batch result", columns=list(T17_BATCH_COLUMNS), rows=[[row.get(c) for c in T17_BATCH_COLUMNS] for row in result])
    failing = [row["table"] for row in result if not row["verdict"].startswith("PASS")]
    check("T17 batch: every table PASS", 0, len(failing), failing=failing)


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


def measured(steps, *args):
    """A read-only measurement of measure.py on a session of both catalogs (measure.lake_session)."""
    session = measure.lake_session(duckdb_connect, attach_both, TABLE_CONTRACTS)
    if session is not None:
        steps(session, *args)


STEPS = {
    "health": lambda: step_health(),
    "lake-parcel-coverage": lambda: measured(measure.step_lake_parcel_coverage),
    "lake-place-inference-shape": lambda: measured(measure.step_lake_place_inference_shape),
    "lake-table-history": lambda table, group=None: measured(measure.step_lake_table_history, table, group),
    "lake-court-unit-area": lambda: measured(measure.step_lake_court_unit_area),
    "lake-mints": lambda count, workers="50", table="silver.w109_smoke": step_lake_mints(count, workers, table),
    "lake-migrate": lambda source: step_lake_migrate(source),
    "lake-migrate-history": lambda target: step_lake_migrate_history(target),
    "lake-compare": lambda old, new, sido=None: step_lake_compare(old, new, sido),
    "lake-takeover-accounting": lambda old, new: measured(measure.step_lake_takeover_accounting, old, new,
                                                          t17_renumbering, current_rows),
    "lake-diff-batch": lambda tables="moved", skip="", limit="5": step_lake_diff_batch(tables, skip, limit),
    "lake-release-sets": lambda tables="moved", skip="": step_lake_release_sets(tables, skip),
    "lake-rebuild-drop": lambda table: step_lake_rebuild_drop(table),
    "lake-probe-drop": lambda: step_lake_probe_drop(),
}

sys.exit(run(STEPS, sys.argv[1:]))
