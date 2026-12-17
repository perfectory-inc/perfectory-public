"""Spark-facing lakehouse contract loader.

The canonical contract is owned by Rust `catalog-domain`. This module reads the
exported artifact that is tested against those Rust constants so Spark jobs do
not maintain their own independent column and partition contracts.
"""

from __future__ import annotations

import json
import os
import re
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path
from typing import Any


CONTRACTS_SCHEMA_VERSION = "foundation-platform.lakehouse_contracts.v1"
CONTRACTS_PATH_ENV = "FOUNDATION_PLATFORM_LAKEHOUSE_CONTRACTS_PATH"
DEFAULT_CONTRACTS_PATH = (
    Path(__file__).resolve().parents[2]
    / "contracts"
    / "industrial_complex_lakehouse_contracts.json"
)

PNU_CONTRACT_PATH = Path(__file__).resolve().parents[2] / "contracts" / "pnu.contract.json"


def pnu_pattern() -> str:
    """What a PNU is (pnu.contract.json, SSOT item 3), unanchored: `re.fullmatch` takes it as it is,
    a Spark `rlike` or a Trino `regexp_like` as `^(?:…)$`."""
    return json.loads(PNU_CONTRACT_PATH.read_text(encoding="utf-8"))["pattern"]

def load_lakehouse_artifact() -> dict[str, Any]:
    path = Path(os.getenv(CONTRACTS_PATH_ENV, str(DEFAULT_CONTRACTS_PATH)))
    artifact = json.loads(path.read_text(encoding="utf-8"))
    schema_version = artifact.get("schema_version")
    if schema_version != CONTRACTS_SCHEMA_VERSION:
        raise ValueError(
            f"unsupported lakehouse contract schema_version {schema_version!r}; "
            f"expected {CONTRACTS_SCHEMA_VERSION!r}"
        )
    return artifact


def load_lakehouse_contract(table_name: str) -> dict[str, Any]:
    artifact = load_lakehouse_artifact()

    contracts = artifact.get("contracts")
    if not isinstance(contracts, dict):
        raise ValueError("lakehouse contract artifact must contain a contracts object")

    contract = contracts.get(table_name)
    if not isinstance(contract, dict):
        raise ValueError(f"lakehouse contract artifact is missing {table_name}")
    current_row_predicate(contract)
    current_row_latest(contract)
    return contract


def load_unit(table_name: str) -> dict[str, Any]:
    """Return what one load of ``table_name`` carries.

    The re-run guard used to assume every table identified its loads by `source_record_id`. On
    2026-09-01 the six live tables used three different things — an object key, a collection run,
    and nothing at all — so read as one shape, five of the six recorded no identity the guard
    could use (root ADR-0069). It is read from the contract rather than guessed, and a table that
    does not declare it is an error here rather than a silent default.
    """
    contract = load_lakehouse_contract(table_name)
    declared = contract.get("load")
    if not isinstance(declared, dict) or not declared.get("unit"):
        raise ValueError(f"{table_name} does not declare what one load carries")
    return declared


def load_identity_column(table_name: str) -> str | None:
    """Return the column the guard compares for ``table_name``, or ``None`` when derived."""
    declared = load_unit(table_name)
    if declared["unit"] == "derived":
        return None
    column = declared.get("column")
    if not isinstance(column, str) or not column:
        raise ValueError(f"{table_name} declares a load unit with no column to read")
    return column


def load_identity_from_value(table_name: str, value: str) -> str:
    """Reduce one row's lineage value to the identity a load is counted in.

    `silver.industrial_complex` writes `foundation-platform:bronze:{key}#{code}`, which is one
    value per row. Compared whole it reports 1,442 objects for one archive, and a batch may carry
    at most 64 — so switching the guard on there would refuse the load rather than protect it.
    """
    declared = load_unit(table_name)
    if declared["unit"] != "object":
        return value
    prefix = declared.get("object_prefix")
    if prefix:
        if not value.startswith(prefix):
            raise ValueError(
                f"{table_name} lineage value does not start with its declared prefix: {value!r}"
            )
        value = value[len(prefix) :]
    separator = declared.get("object_suffix_separator")
    if separator:
        head, found, _tail = value.rpartition(separator)
        if not found:
            raise ValueError(
                f"{table_name} lineage value has no {separator!r} to cut at: {value!r}"
            )
        value = head
    return value


def jsonl_transport_columns(dataset_name: str) -> tuple[str, ...]:
    """Return the columns a JSONL producer must supply for ``dataset_name``.

    The list is exported from the Rust lakehouse contract, so a job never keeps its own copy of
    an input column list that can drift away from the table it feeds.
    """

    transports = load_lakehouse_artifact().get("jsonl_transports")
    if not isinstance(transports, dict):
        raise ValueError("lakehouse contract artifact must contain a jsonl_transports object")

    transport = transports.get(dataset_name)
    if not isinstance(transport, dict):
        raise ValueError(f"lakehouse contract artifact is missing jsonl transport {dataset_name}")

    names = transport.get("columns")
    if not isinstance(names, list) or not names:
        raise ValueError(f"jsonl transport {dataset_name} has no columns")
    return tuple(names)


def value_domain(table_name: str, column_name: str) -> tuple[str, ...]:
    """Return the wire values ``column_name`` of ``table_name`` admits."""

    domains = load_lakehouse_artifact().get("value_domains")
    if not isinstance(domains, dict):
        raise ValueError("lakehouse contract artifact must contain a value_domains object")

    table_domains = domains.get(table_name)
    if not isinstance(table_domains, dict):
        raise ValueError(f"lakehouse contract artifact is missing value domains for {table_name}")

    values = table_domains.get(column_name)
    if not isinstance(values, list) or not values:
        raise ValueError(f"value domain {table_name}.{column_name} is empty")
    return tuple(values)


GEOMETRY_SRID_GATE = re.compile(r"^geometry_srid\s*=\s*(\d+)$")


def declared_geometry_srid(contract: dict[str, Any]) -> int:
    """Return the spatial reference id ``contract`` declares in its quality gates.

    Silver geometry tables carry the CRS their source published and declare it per table (root
    ADR-0042): parcel boundaries are 4326 because V-World serves GeoJSON, industrial-complex
    boundaries are 5186 because the provider ships Korea 2000 Central Belt in metres. A job that
    hardcoded either would be a second place the answer lives, and the one that drifts is the job.
    """

    gates = contract.get("quality_gates")
    if not isinstance(gates, list):
        raise ValueError(f"lakehouse contract {contract.get('table_name')} has no quality_gates")

    matches = [
        int(match.group(1))
        for gate in gates
        if isinstance(gate, str)
        for match in [GEOMETRY_SRID_GATE.fullmatch(gate.strip())]
        if match is not None
    ]
    if len(matches) != 1:
        raise ValueError(
            f"lakehouse contract {contract.get('table_name')} must declare exactly one "
            f"'geometry_srid = <n>' quality gate; found {len(matches)}"
        )
    return matches[0]


_FRACTION = r"(0(?:\.\d+)?|1(?:\.0+)?)"
ORDINARY_LAND_PNU_NULL_SHARE_GATE = re.compile(
    rf"^ordinary_land_pnu_null_share\s*<=\s*{_FRACTION}\s+and\s+increase\s*<=\s*{_FRACTION}$"
)


@dataclass(frozen=True)
class OrdinaryLandPnuNullShareBounds:
    """The two bounds a hub-register load must meet: the share itself, and its rise."""

    ceiling: float
    increase: float


def declared_ordinary_land_pnu_null_share_bounds(
    contract: dict[str, Any],
) -> OrdinaryLandPnuNullShareBounds | None:
    """The ordinary-land PNU NULL-share bounds a load must meet, or None if undeclared.

    Declared on hub-register tables as one gate,
    `ordinary_land_pnu_null_share <= <ceiling> and increase <= <rise>`;
    `pnu_null_share_guard` enforces both against the candidate and the table's current snapshot.
    """

    gates = contract.get("quality_gates")
    if not isinstance(gates, list):
        raise ValueError(f"lakehouse contract {contract.get('table_name')} has no quality_gates")
    declared = [gate for gate in gates if isinstance(gate, str)
                and gate.strip().startswith("ordinary_land_pnu_null_share")]
    if not declared:
        return None
    matches = [ORDINARY_LAND_PNU_NULL_SHARE_GATE.fullmatch(gate.strip()) for gate in declared]
    if len(declared) != 1 or matches[0] is None:
        raise ValueError(
            f"lakehouse contract {contract.get('table_name')} must declare at most one "
            "'ordinary_land_pnu_null_share <= <fraction> and increase <= <fraction>' gate "
            f"(fractions in [0, 1]); got {declared}"
        )
    return OrdinaryLandPnuNullShareBounds(
        ceiling=float(matches[0].group(1)), increase=float(matches[0].group(2))
    )


def column_names(contract: dict[str, Any]) -> tuple[str, ...]:
    return tuple(column["name"] for column in columns(contract))


def required_column_names(contract: dict[str, Any]) -> tuple[str, ...]:
    return tuple(column["name"] for column in columns(contract) if column["required"])


def required_string_column_names(contract: dict[str, Any]) -> tuple[str, ...]:
    return tuple(
        column["name"]
        for column in columns(contract)
        if column["required"] and column["logical_type"] == "string"
    )


def string_column_names(contract: dict[str, Any]) -> tuple[str, ...]:
    """Return every string column, required or not.

    An optional string column may be null, but it may never be the empty string: null says the
    source did not state a value and ``""`` says it stated nothing, which is the same claim with the
    absence hidden. Jobs gate every string column on emptiness and only the required ones on
    nullity (root ADR-0035).
    """

    return tuple(
        column["name"]
        for column in columns(contract)
        if column["logical_type"] == "string"
    )


def current_row_predicate(contract: dict[str, Any]) -> str | None:
    if "current_row_predicate" not in contract:
        raise ValueError(
            f"lakehouse contract {contract.get('table_name')} is missing "
            "the current_row_predicate key"
        )

    value = contract["current_row_predicate"]
    if value is None:
        return None
    if not isinstance(value, str) or not value.strip():
        raise ValueError(
            f"lakehouse contract {contract.get('table_name')} "
            "current_row_predicate must be null or a nonblank string"
        )
    return value


@dataclass(frozen=True)
class CurrentRowLatest:
    """The current row of a key in an append-only table: the newest by ``newest_first``."""

    key: tuple[str, ...]
    newest_first: tuple[str, ...]
    # The column whose value REMOVED marks the key as gone from its source (root ADR-0275).
    removal_column: str | None = None
    # Whether every row tying on `newest_first` is current: a key's version is a set of rows.
    keep_ties: bool = False


# A removal marker's value in its table's `removal_column`; any other value, null included, is a row.
REMOVED = "removed"

ROW_VERSION_KINDS = ("replaced", "latest_per_key", "editions", "events", "unwritten")


def row_versions(contract: dict[str, Any]) -> dict[str, Any]:
    """How the table's rows pile up (root ADR-0286): required on every contract, and naming only the
    table's own columns. ``latest_per_key`` details are ``current_row_latest``."""

    table = contract.get("table_name")
    value = contract.get("row_versions")
    if not isinstance(value, dict) or value.get("kind") not in ROW_VERSION_KINDS:
        raise ValueError(f"lakehouse contract {table} must declare row_versions as one of {ROW_VERSION_KINDS}")
    names = {column["name"] for column in columns(contract)}
    kind = value["kind"]
    named = {
        "replaced": list(value.get("key") or []),
        "editions": [value.get("edition_column"), *(value.get("newest_first") or [None]), *(value.get("per") or [])],
    }.get(kind, [])
    if any(not isinstance(name, str) or name not in names for name in named):
        raise ValueError(f"lakehouse contract {table} row_versions must name its own columns: {named}")
    if (kind == "latest_per_key") != (current_row_latest(contract) is not None):
        raise ValueError(f"lakehouse contract {table}: current_row_latest belongs to latest_per_key alone")
    if kind == "editions" and value.get("read") not in ("newest", "pinned"):
        raise ValueError(f"lakehouse contract {table} row_versions.read must be newest or pinned")
    if "twin" in value and (kind != "replaced" or not isinstance(value["twin"], str)):
        raise ValueError(f"lakehouse contract {table}: only a replaced table names its versions twin")
    if "replaces" in value and (kind != "latest_per_key" or not isinstance(value["replaces"], str)):
        raise ValueError(f"lakehouse contract {table}: only a table of appended row versions names the Gold it versions")
    return value


# What a replaced Gold's table of appended row versions is named before its component switches to the
# Lakekeeper catalog; after it, its contract's `twin` names it (root ADR-0626 rule 7). The Python twin of
# the Rust `gold_versions_table::versions_table_name`; only `versions_table_name` writes it.
# names-are-declared-once: the one pre-switch form of a versions table's name.
_PRE_SWITCH_SUFFIX = "_versions"


def versions_table_name(replaced: str, twin: str | None) -> str:
    """The name of `replaced`'s table of appended row versions: `twin` once its component switched, else the
    pre-switch form (the Rust `versions_table_name`)."""

    return twin or replaced + _PRE_SWITCH_SUFFIX


def versions_pairs(contracts: dict[str, dict[str, Any]] | None = None) -> dict[str, str]:
    """{replaced Gold: its table of appended row versions} of every pair the contracts declare (the Rust
    `gold_versions_pairs`): every pairing question asks this, never the name's suffix."""

    contracts = load_lakehouse_artifact()["contracts"] if contracts is None else contracts
    # Each table of appended row versions names the Gold it versions (`row_versions.replaces`), also when it took
    # that Gold's own name and the Gold is no table of its own any more.
    return {contract["row_versions"]["replaces"]: name for name, contract in contracts.items()
            if (contract.get("row_versions") or {}).get("replaces")}


def versions_of(replaced: str, contracts: dict[str, dict[str, Any]] | None = None) -> str | None:
    """The table of appended row versions of the replaced Gold `replaced`, or None."""

    return versions_pairs(contracts).get(replaced)


def replaced_of(versions: str, contracts: dict[str, dict[str, Any]] | None = None) -> str | None:
    """The replaced Gold of the table of appended row versions `versions`, or None."""

    return next((replaced for replaced, twin in versions_pairs(contracts).items() if twin == versions), None)


# What a write does to the table's main: add rows, replace the rows it covers, commit no rows to
# record a snapshot property, or rewrite the same rows (a schema migration's backfill).
WRITE_INTENTS = ("append", "replace", "record", "rewrite")


class WriteRefused(ValueError):
    """The table's contract does not allow this write (root ADR-0286)."""


# A Gold's change record, `gold.<t>__changes` (root ADR-0191, ADR-0347 §4): the keys each commit of
# `gold.<t>` changed, one appended step per commit. It has no table contract of its own; its shape is
# fixed by the Gold it records, so it is declared here once.
CHANGE_RECORD_SUFFIX = "__changes"


def change_record_versions(table: str) -> dict[str, Any]:
    """`row_versions` of a Gold's change record: `Events`, one row per changed key and step."""

    # The shape is the record's own, whatever the Gold: a proof table records its steps the same way.
    if not table.startswith("gold."):
        raise ValueError(f"{table}: only a Gold table has a change record")
    return {"kind": "events", "canonical_reader": None}


_RFC3339 = re.compile(r"(\d{4}-\d{2}-\d{2}[T ]\d{2}:\d{2}:\d{2})(?:\.(\d+))?(Z|z|[+-]\d{2}:\d{2})?")


def rfc3339_utc(value: Any) -> datetime | None:
    """An RFC 3339 time as a naive UTC datetime (the tables' timestamp form); None when it is not one.

    The Rust collectors write chrono's `to_rfc3339`, whose fraction has as many digits as it needs
    (up to nine). The Spark image's Python 3.10 `datetime.fromisoformat` reads only three or six
    digits and no `Z`, so the fraction is cut or padded to microseconds first. Without it the
    ILIS notice Silver load (2026-11-12 03:21Z) read 1 of 363 notice lines and dropped the rest.
    """

    if not value:
        return None
    match = _RFC3339.fullmatch(str(value).strip())
    if match is None:
        return None
    seconds, fraction, offset = match.groups()
    micros = (fraction or "")[:6].ljust(6, "0")
    zone = "+00:00" if offset in (None, "Z", "z") else offset
    try:
        parsed = datetime.fromisoformat(f"{seconds.replace(' ', 'T')}.{micros}{zone}")
    except ValueError:
        return None
    return parsed.astimezone(timezone.utc).replace(tzinfo=None)


def admit_write(contract_table: str, intent: str, *, target: str | None = None, branch: str | None = None) -> None:
    """Refuse a write the table's `row_versions` does not allow, before anything is written.

    Every Iceberg write in a job calls this first; a guard refuses a write that does not (root
    ADR-0286 stage 3). A `Replaced` table's load replaces what it covers and never appends; every
    other table only appends, since replacing it would drop the versions, editions or facts it
    keeps; an `Unwritten` table takes no write at all. A staging write (a branch other than
    `main`, or a target that is not the contract's table, such as a `_smoke` copy) is the load's
    own and not checked against the declaration. `record` (no rows) and `rewrite` (the same
    rows) change no row the declaration speaks about.
    """

    if intent not in WRITE_INTENTS:
        raise ValueError(f"write intent must be one of {WRITE_INTENTS}, not {intent!r}")
    if intent == "rewrite":
        # The same rows, whatever the declaration: asked before the contract is loaded, so a
        # migration of a table the artifact does not hold (a test's own) is not refused for that.
        return
    declared = row_versions(load_lakehouse_contract(contract_table)) if not contract_table.endswith(
        CHANGE_RECORD_SUFFIX) else change_record_versions(contract_table)
    kind = declared["kind"]
    if kind == "unwritten":
        raise WriteRefused(f"{contract_table} is Unwritten ({declared.get('reason')}): declare how its rows pile up first")
    staging = branch not in (None, "main") or (
        target is not None and target.replace("`", "").split(".")[-2:] != contract_table.split(".")
    )
    if staging or intent in ("record", "rewrite"):
        return
    if kind == "replaced" and intent == "append":
        raise WriteRefused(f"{contract_table} is Replaced: a load replaces the rows it covers, it does not append")
    if kind != "replaced" and intent == "replace":
        raise WriteRefused(f"{contract_table} keeps every row ({kind}): a load appends, it does not replace")


def current_row_latest(contract: dict[str, Any]) -> CurrentRowLatest | None:
    """The contract's newest-per-key rule (root ADR-0267), or ``None`` for an unversioned table."""

    table = contract.get("table_name")
    if "current_row_latest" not in contract:
        raise ValueError(f"lakehouse contract {table} is missing the current_row_latest key")
    value = contract["current_row_latest"]
    if value is None:
        return None
    if not isinstance(value, dict):
        raise ValueError(f"lakehouse contract {table} current_row_latest must be null or an object")
    names = {column["name"] for column in columns(contract)}
    parts: dict[str, tuple[str, ...]] = {}
    for part in ("key", "newest_first"):
        listed = value.get(part)
        if not isinstance(listed, list) or not listed or not all(
            isinstance(name, str) and name in names for name in listed
        ):
            raise ValueError(
                f"lakehouse contract {table} current_row_latest.{part} must list its own columns"
            )
        parts[part] = tuple(listed)
    removal = value.get("removal_column")
    if removal is not None and (not isinstance(removal, str) or removal not in names):
        raise ValueError(f"lakehouse contract {table} current_row_latest.removal_column must be one of its columns")
    keep_ties = value.get("keep_ties", False)
    if not isinstance(keep_ties, bool):
        raise ValueError(f"lakehouse contract {table} current_row_latest.keep_ties must be true or false")
    return CurrentRowLatest(key=parts["key"], newest_first=parts["newest_first"], removal_column=removal,
                            keep_ties=keep_ties)


# The slots of a contract's `current_rows_sql` (lakehouse-domain `CURRENT_ROWS_*`).
CURRENT_ROWS_SLOTS = ("{columns}", "{source}", "{filter}")
_SQL_NAME = re.compile(r"[A-Za-z_][A-Za-z0-9_]*")


def current_rows_sql(contract: dict[str, Any], source: str, columns: list[str] | tuple[str, ...],
                     row_filter: str = "TRUE") -> str:
    """The query of ``contract``'s current rows of ``source``, projecting ``columns``.

    The text is the contract artifact's ``current_rows_sql``, rendered once by the Rust contract
    (root ADR-0564 §4): standard SQL that Trino, DuckDB and Spark SQL run alike, the SQL twin of
    ``current_rows``. Nothing is rendered here; a reader that built its own rank query read a second
    copy of the rule (2026-10-16: ``silver.industrial_complex`` read three times over without one).
    ``source`` is the caller's table reference, pinned by the caller. ``row_filter`` restricts which
    keys are read, never which versions of a key. The query keeps every row tied as newest: SQL
    cannot refuse a tie, so a reader that needs one row per key counts them.
    """

    table = contract.get("table_name")
    if current_row_latest(contract) is None:
        raise ValueError(f"lakehouse contract {table} keeps no versions per key: it has no current_rows_sql")
    text = contract.get("current_rows_sql")
    if not isinstance(text, str) or any(text.count(slot) != 1 for slot in CURRENT_ROWS_SLOTS):
        raise ValueError(f"lakehouse contract {table} carries no current_rows_sql with its three slots")
    if not columns or any(not _SQL_NAME.fullmatch(column) for column in columns):
        raise ValueError(f"not contract column names: {list(columns)!r}")
    return (text.replace("{columns}", ", ".join(columns)).replace("{source}", source)
            .replace("{filter}", row_filter))


def partition_spec(contract: dict[str, Any]) -> tuple[str, ...]:
    value = contract.get("partition_spec")
    if not isinstance(value, list):
        raise ValueError(
            f"lakehouse contract {contract.get('table_name')} has no partition_spec"
        )
    return tuple(value)


def partition_column_names(contract: dict[str, Any]) -> tuple[str, ...]:
    """Return the partition-spec entries that name a column directly.

    Iceberg partitions on transforms (``bucket(32, complex_id)``) as well as on plain columns; a
    local Parquet writer can only do the latter. Reading both off the one contract is what keeps a
    job from carrying its own copy of the partitioning, which is how the writer kept saying
    ``sido_code`` after the contract stopped requiring one.
    """

    names = column_names(contract)
    return tuple(entry for entry in partition_spec(contract) if entry in names)


def sort_order(contract: dict[str, Any]) -> tuple[str, ...]:
    value = contract.get("sort_order")
    if not isinstance(value, list):
        raise ValueError(f"lakehouse contract {contract.get('table_name')} has no sort_order")
    return tuple(value)


IDENTIFIER_PATTERN = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*$")
WRITE_DISTRIBUTION_MODES = ("hash", "range")
DISTRIBUTION_MODE_PROPERTY = "write.distribution-mode"
# Iceberg does not fall back to write.distribution-mode for a copy-on-write MERGE on a partitioned
# table: unset, it hash-clusters by partition, which with one source_snapshot_id value scatters
# every PNU over every file (root ADR-0307). The incremental Gold rebuild commits by MERGE.
MERGE_DISTRIBUTION_MODE_PROPERTY = "write.merge.distribution-mode"
# Iceberg's Spark table reports its sort order under this reserved property, one
# "<term> <ASC|DESC> <NULLS FIRST|NULLS LAST>" per field, comma separated.
SORT_ORDER_PROPERTY = "sort-order"


def write_distribution_mode(contract: dict[str, Any]) -> str:
    """Return how a write spreads the table's rows over data files: ``hash`` or ``range``.

    ``range`` means the table's Iceberg sort order is the contract's ``sort_order`` and writes
    range-partition by it, so each data file holds one contiguous slice and a reader can skip
    files by the leading sort column's bounds (root ADR-0164).
    """

    value = contract.get("write_distribution")
    if value not in WRITE_DISTRIBUTION_MODES:
        raise ValueError(
            f"lakehouse contract {contract.get('table_name')} declares write_distribution "
            f"{value!r}; expected one of {list(WRITE_DISTRIBUTION_MODES)}"
        )
    if value == "range":
        for name in sort_order(contract):
            if IDENTIFIER_PATTERN.fullmatch(name) is None or name not in column_names(contract):
                raise ValueError(
                    f"lakehouse contract {contract.get('table_name')} is range distributed but its "
                    f"sort_order entry {name!r} is not one of its columns"
                )
        if not sort_order(contract):
            raise ValueError(
                f"lakehouse contract {contract.get('table_name')} is range distributed with no "
                "sort_order to range over"
            )
    return value


def write_order_drift(
    contract: dict[str, Any], properties: dict[str, str], partitions: tuple[str, ...] | None = None
) -> bool:
    """Whether a live table's write layout differs from what its contract declares.

    ``properties`` are the table's (``SHOW TBLPROPERTIES``) and ``partitions`` its current spec
    (``table_partition_fields``; ``None`` leaves the spec unchecked). Only a range-distributed
    contract is checked: a hash table's layout is whatever its writer asks for, as before ADR-0164.
    """

    if write_distribution_mode(contract) != "range":
        return False
    if partitions is not None and missing_partition_fields(contract, partitions):
        return True
    if any(properties.get(key) != "range" for key in (DISTRIBUTION_MODE_PROPERTY, MERGE_DISTRIBUTION_MODE_PROPERTY)):
        return True
    fields = [
        field.split() for field in properties.get(SORT_ORDER_PROPERTY, "").split(",") if field.strip()
    ]
    live = tuple((field[0].strip("`"), field[1] if len(field) > 1 else "") for field in fields)
    return live != tuple((name, "ASC") for name in sort_order(contract))


def missing_partition_fields(contract: dict[str, Any], partitions: tuple[str, ...]) -> tuple[str, ...]:
    """The contract's partition fields the live spec lacks. Never the other way: a field the live
    spec has and the contract does not is left alone, so evolving a spec only ever adds (root ADR-0316)."""

    live = {field.replace(" ", "") for field in partitions}
    return tuple(field for field in partition_spec(contract) if field.replace(" ", "") not in live)


def columns(contract: dict[str, Any]) -> list[dict[str, Any]]:
    value = contract.get("columns")
    if not isinstance(value, list) or not value:
        raise ValueError(f"lakehouse contract {contract.get('table_name')} has no columns")
    return value


def spark_sql_type(logical_type: str) -> str:
    match logical_type:
        case "array<string>":
            return "ARRAY<STRING>"
        case "string":
            return "STRING"
        case "binary":
            return "BINARY"
        case "boolean":
            return "BOOLEAN"
        case "int":
            return "INT"
        case "long":
            return "BIGINT"
        case "double":
            return "DOUBLE"
        case "date":
            return "DATE"
        case "timestamp":
            return "TIMESTAMP"
        case value if value.startswith("decimal(") and value.endswith(")"):
            return value.upper()
        case _:
            raise ValueError(f"unsupported lakehouse logical type: {logical_type}")
