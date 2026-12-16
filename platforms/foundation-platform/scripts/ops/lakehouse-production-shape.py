#!/usr/bin/env python3
"""Capture the production lakehouse's table shapes into the committed shape ledger (root ADR-0259).

Read-only: the REST catalog for every table of every namespace a contract names, and each table's
manifests for the column sets its live data files hold, read by the release's publisher with the
lakehouse read-only key (`lakehouse-file-shapes`, root ADR-0565; it asked Trino's `$files` before, 1,390
statements a day). Writes, per table, whether its current snapshot holds rows, its columns now, and
every other set of columns a live data file was written with. No row value leaves the catalog, so the
ledger is safe for the public repository.

Runs on the data host, where the host publishes the ledger (root ADR-0476): the publisher is the
admitted one of the current release (scripts/ops/admitted-writer-runtime.sh), and the unit's
environment holds the catalog's read-only token and the lakehouse read-only key pair
(config/runtime-secrets.contract.json, foundation-shape-ledger-check.service).
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import urllib.parse
import urllib.request
from datetime import datetime, timezone
from pathlib import Path

AREA = Path(__file__).resolve().parents[2]
CONTRACTS = AREA / "infra/lakehouse/contracts/industrial_complex_lakehouse_contracts.json"
LEDGER = AREA / "infra/lakehouse/contracts/lakehouse-production-shape.json"
SCHEMA_VERSION = "foundation-platform.lakehouse_production_shape.v1"

# Iceberg primitive types in the contracts' logical vocabulary (platform_contracts.spark_sql_type).
# Anything else is kept as `iceberg:<type>`, which no contract type equals, so the gate refuses it.
PRIMITIVES = {"string": "string", "binary": "binary", "boolean": "boolean", "int": "int", "long": "long",
              "double": "double", "date": "date", "timestamptz": "timestamp"}


def logical_type(iceberg_type: object) -> str:
    if isinstance(iceberg_type, str):
        if iceberg_type.startswith("decimal("):
            return iceberg_type.replace(" ", "")
        return PRIMITIVES.get(iceberg_type, f"iceberg:{iceberg_type}")
    if isinstance(iceberg_type, dict) and iceberg_type.get("type") == "list":
        return f"array<{logical_type(iceberg_type['element'])}>"
    return f"iceberg:{json.dumps(iceberg_type, sort_keys=True)}"


def nested_ids(iceberg_type: object) -> list[int]:
    """The field ids inside a nested type: a list's element, a map's key and value, a struct's fields."""
    if not isinstance(iceberg_type, dict):
        return []
    children = {"list": [("element-id", "element")], "map": [("key-id", "key"), ("value-id", "value")]}.get(
        iceberg_type.get("type"), [])
    found = []
    for id_key, type_key in children:
        found += [iceberg_type[id_key], *nested_ids(iceberg_type[type_key])]
    for field in iceberg_type.get("fields", []) if iceberg_type.get("type") == "struct" else []:
        found += [field["id"], *nested_ids(field["type"])]
    return found


# The write layout the deploy's lakehouse migration brings a table to (platform_contracts.write_order_drift),
# as Spark shows it: `SHOW TBLPROPERTIES` and `DESCRIBE TABLE`. The deploy reads it to hold only the tables
# the migration would change (release_changes.planned_tables, W83b).
LAYOUT_PROPERTIES = ("write.distribution-mode", "write.merge.distribution-mode")


def partition_field(field: dict, names: dict[int, str]) -> str:
    """One partition field as Spark's DESCRIBE TABLE prints it: `col`, `bucket(16, col)`,
    `truncate(4, col)`; another transform as Iceberg names it, which no contract field equals."""
    column, transform = names.get(field["source-id"], str(field["source-id"])), field["transform"]
    if transform == "identity":
        return column
    for kind in ("bucket", "truncate"):
        if transform.startswith(f"{kind}[") and transform.endswith("]"):
            return f"{kind}({transform[len(kind) + 1:-1]}, {column})"
    return f"{transform}({column})"


def table_layout(metadata: dict) -> dict:
    """The table's write layout now: its distribution properties, its sort order as Spark's `sort-order`
    property, and its current partition spec's fields."""
    names = {field["id"]: field["name"] for schema in metadata["schemas"] for field in schema["fields"]}
    properties = metadata.get("properties") or {}
    layout: dict = {key: properties[key] for key in LAYOUT_PROPERTIES if key in properties}
    orders = {order["order-id"]: order for order in metadata.get("sort-orders", [])}
    order = orders.get(metadata.get("default-sort-order-id"), {"fields": []})
    if order["fields"]:
        layout["sort-order"] = ", ".join(
            f"{partition_field({'source-id': f['source-id'], 'transform': f['transform']}, names)} "
            f"{f['direction'].upper()} {f['null-order'].upper().replace('-', ' ')}" for f in order["fields"])
    specs = {spec["spec-id"]: spec for spec in metadata.get("partition-specs", [])}
    spec = specs.get(metadata.get("default-spec-id"), {"fields": []})
    layout["partitions"] = [partition_field(field, names) for field in spec["fields"]]
    return layout


def table_shape(metadata: dict, file_shapes: list[list[int]]) -> dict:
    """A table's shape by Iceberg field id: every field it ever had, the current schema's columns in
    their order, and every other set of columns a live data file holds (`file_shapes`)."""
    current = metadata.get("current-snapshot-id")
    snapshots = {snapshot["snapshot-id"]: snapshot for snapshot in metadata.get("snapshots", [])}
    # `snapshots[-1]` is not the current snapshot; only current-snapshot-id names it.
    rows = int(snapshots[current]["summary"].get("total-records", "0")) if current in snapshots else 0
    schemas = sorted(metadata["schemas"], key=lambda schema: schema["schema-id"])
    fields: dict[int, list] = {}
    for schema in schemas:
        for field in schema["fields"]:
            entry = [field["id"], field["name"], logical_type(field["type"]), not field["required"]]
            if fields.setdefault(field["id"], entry) != entry:
                # A renamed or retyped field: name it rather than record a shape that never existed.
                raise ValueError(f"field {field['id']} changed from {fields[field['id']]} to {entry}")
    by_id = {schema["schema-id"]: schema for schema in schemas}
    columns = [field["id"] for field in by_id[metadata["current-schema-id"]]["fields"]]
    # The live files, not the schemas: a backfill that rewrote every file leaves no file of the
    # schema before it, and a schema no file was written under is no shape a reader meets.
    # A file records sizes by leaf: a list column by its element's id. Name each by its column.
    column_of = {field["id"]: field["id"] for schema in schemas for field in schema["fields"]}
    for schema in schemas:
        for field in schema["fields"]:
            column_of.update(dict.fromkeys(nested_ids(field["type"]), field["id"]))
    unknown = sorted({leaf for ids in file_shapes for leaf in ids} - set(column_of))
    if unknown:
        raise ValueError(f"live data files hold field ids no schema names: {unknown}")
    shapes = {tuple(sorted({column_of[leaf] for leaf in ids})) for ids in file_shapes}
    earlier = sorted(list(ids) for ids in shapes if list(ids) != sorted(columns))
    return {"has_rows": rows > 0, "fields": sorted(fields.values()),
            "columns": columns, "earlier": earlier, "layout": table_layout(metadata)}


ADMITTED_RUNTIME = AREA / "scripts/ops/admitted-writer-runtime.sh"


# The variable naming the file the publisher answers in (answers_file.rs); its stdout is its log, never an answer.
ANSWERS_ENV = "FOUNDATION_PLATFORM_ANSWERS_FILE"


def run_publisher(lines: list[str], channel: dict[str, str]) -> None:
    """The current release's admitted publisher's `lakehouse-file-shapes` asked `lines`, with `channel` (the
    answers file, ANSWERS_ENV) in its environment."""
    subprocess.run(
        ["bash", "-c", 'source "$1" --current && exec "${PUBLISHER_BIN}" lakehouse-file-shapes', "-",
         str(ADMITTED_RUNTIME)],
        input="".join(f"{line}\n" for line in lines), capture_output=True, text=True, check=True, timeout=900,
        env={**os.environ, **channel})


def file_answers(asked: dict[str, str | None], run=run_publisher) -> dict[str, dict]:
    """Table -> what its live data files hold (`shapes`, and `bounds` of the key asked with it), one
    publisher run for every table: `asked` is table -> its cluster key or None."""
    if not asked:
        return {}
    lines = [f"{table} {key}" if key else table for table, key in asked.items()]
    with tempfile.TemporaryDirectory(prefix="lakehouse-file-shapes-") as scratch:
        path = Path(scratch) / "answers.jsonl"
        run(lines, {ANSWERS_ENV: str(path)})
        answered = path.read_text(encoding="utf-8")
    found = {answer["table"]: answer for answer in map(json.loads, filter(None, answered.splitlines()))}
    missing = sorted(set(asked) - set(found))
    if missing:
        raise RuntimeError(f"the publisher did not answer for {missing}")
    return found


def last_data_commit(metadata: dict) -> tuple[dict, str] | None:
    """(summary, operation) of the table's newest commit that is not a `replace` (compaction) and has a
    parent (not its first), from its metadata's snapshot list: what Trino's `$snapshots` held."""
    commits = [snapshot for snapshot in metadata.get("snapshots") or []
               if snapshot.get("parent-snapshot-id") is not None
               and (snapshot.get("summary") or {}).get("operation") != "replace"]
    if not commits:
        return None
    newest = max(commits, key=lambda snapshot: snapshot["timestamp-ms"])
    summary = dict(newest.get("summary") or {})
    return summary, summary.get("operation")


def render(ledger: dict) -> str:
    """JSON with one line per field and per column list, so a refresh diffs by the field it changed."""
    def line(value: object) -> str:
        return json.dumps(value, ensure_ascii=False)

    def block(indent: str, items: list[str], close: str) -> str:
        return "\n".join(items).join(["[\n", f"\n{indent}{close}"]) if items else "[]"

    out = ["{"] + [f" {line(key)}: {line(value)}," for key, value in ledger.items() if key != "tables"]
    tables = []
    for name, table in ledger["tables"].items():
        body = [
            f"   \"has_rows\": {line(table['has_rows'])}",
            "   \"fields\": " + block("   ", [f"    {line(field)}," for field in table["fields"]], "]"),
            f"   \"columns\": {line(table['columns'])}",
            "   \"earlier\": " + block("   ", [f"    {line(ids)}," for ids in table["earlier"]], "]"),
        ] + ([f"   \"layout\": {line(table['layout'])}"] if "layout" in table else [])
        tables.append(f"  {line(name)}: {{\n" + ",\n".join(body) + "\n  }")
    rendered = "\n".join(out + [" \"tables\": {", ",\n".join(tables), " }", "}"]) + "\n"
    # Drop the trailing comma each list item carries; JSON allows none before a closing bracket.
    rendered = rendered.replace(",\n   ]", "\n   ]")
    if json.loads(rendered) != ledger:
        raise AssertionError("the rendered ledger does not read back as the captured one")
    return rendered


def capture(keys: dict[str, str] | None = None, run=run_publisher) -> dict:
    """The ledger of the production lakehouse now, from the catalog settings in the environment."""
    return capture_with_files(keys, run)[0]


def capture_with_files(keys: dict[str, str] | None = None, run=run_publisher) -> tuple[dict, dict, dict]:
    """(the ledger, table -> its files' answer, table -> its last data commit) of production now.

    `keys` is table -> the cluster key whose file bounds the layout check reads (shape-ledger-check.py):
    one publisher run answers the ledger and the check together, so no table is read twice."""
    uri = os.environ["FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_URI"].rstrip("/")
    warehouse = os.environ["FOUNDATION_PLATFORM_LAKEHOUSE_WAREHOUSE"]
    token = os.environ["FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_READER_TOKEN"]
    keys = keys or {}

    def get(url: str) -> dict:
        request = urllib.request.Request(url, headers={
            # Cloudflare refuses urllib's default User-Agent with 403.
            "Authorization": f"Bearer {token}", "User-Agent": "foundation-lakehouse-production-shape",
        })
        with urllib.request.urlopen(request, timeout=60) as response:
            return json.load(response)

    # The catalog's path prefix comes from /v1/config; without it every table reads as absent.
    prefix = get(f"{uri}/v1/config?warehouse={urllib.parse.quote(warehouse)}")["overrides"]["prefix"]
    contracts = json.loads(CONTRACTS.read_text(encoding="utf-8"))["contracts"]
    # Every table of every namespace a contract names, not only the contract tables: a pull request
    # that adds a contract for a table production already holds is gated by that table's shape.
    metadatas = {}
    for namespace in sorted({table_name.split(".", 1)[0] for table_name in contracts}):
        names, page = [], ""
        while True:
            listing = get(f"{uri}/v1/{prefix}/namespaces/{namespace}/tables" + (f"?pageToken={page}" if page else ""))
            names += [identifier["name"] for identifier in listing["identifiers"]]
            page = listing.get("next-page-token") or ""
            if not page:
                break
        for name in sorted(names):
            metadatas[f"{namespace}.{name}"] = get(f"{uri}/v1/{prefix}/namespaces/{namespace}/tables/{name}")["metadata"]
    # A table no write has committed to has no snapshot, so no file.
    written = {table: metadata for table, metadata in metadatas.items()
               if metadata.get("current-snapshot-id") not in (None, -1)}
    answers = file_answers({table: keys.get(table) for table in written}, run)
    tables = {table: table_shape(metadata, answers[table]["shapes"] if table in written else [])
              for table, metadata in metadatas.items()}
    commits = {table: last_data_commit(metadata) for table, metadata in written.items()}
    return {
        "schema_version": SCHEMA_VERSION,
        "decision": "docs/adr/0259-ci-migrates-the-production-table-shape.md",
        "captured_at": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "captured_by": "platforms/foundation-platform/scripts/ops/lakehouse-production-shape.py",
        "tables": tables,
    }, answers, commits


def main() -> int:
    # --output <path>: write elsewhere than the tree's ledger (the host's check writes to its state).
    output = Path(sys.argv[2]) if sys.argv[1:2] == ["--output"] else LEDGER
    ledger = capture()
    output.write_text(render(ledger), encoding="utf-8", newline="\n")
    print(f"lakehouse-production-shape: {len(ledger['tables'])} tables written to {output}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
