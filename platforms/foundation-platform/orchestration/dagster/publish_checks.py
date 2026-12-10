"""Publish checks: a published dataset is audited before its readers take it (root ADR-0432).

Every check here is declared `blocking: true` (severity ERROR) in its asset's definition
(`asset_checks`, asset_checks.py); this file holds only the kinds. In a Dagster run that materializes the asset,
a failing check stops every asset downstream of it in that run: the bad release is never published
(dagster.io/docs/guides/test/asset-checks, "Blocking downstream materialization"). While Airflow still
runs the job (ADR-0333 stage 0, airlift observe), airlift's sensor starts the checks after it observes
the materialization, so the failure is recorded on the asset and names what failed, and blocks from the
day the lane's job moves to Dagster.

Each check reads only what its rule needs, through Trino, and selects current rows the one way the
contracts define them (infra/lakehouse/contracts, platform_contracts.current_row_latest): the newest row
per key, a removal marker meaning the key has no current row. No check restates a table, key or media
kind: they come from the pipeline graph, the lakehouse contract and the producer's module.

The checks, each one an incident of 2026-11-04:
- `current_key_unique` on silver.land_use_zone_area: one current row per (layer_code, zone_feature_id).
  Duplicated current keys reached the zoning tiles and the parcel zoning kind.
- `rounds_carry_their_media` on gold.parcel_public_auction (the photo Silver had rows while the served rounds showed
  none) read the Spark table; since the lane's takeover (B5 of the Basin move, W136) it is the producer's own
  result check over the media it read (onbid_kind_stage.rs), not one here.
"""

import json
import sys

from dagster import AssetCheckResult, AssetCheckSeverity, MetadataValue

import observe_assets
import unit_price_checks
from asset_checks import Kind

JOBS_DIRECTORY = observe_assets.job_specs.PLATFORM_ROOT / "infra" / "lakehouse" / "spark" / "jobs"
if str(JOBS_DIRECTORY) not in sys.path:
    sys.path.insert(0, str(JOBS_DIRECTORY))

import platform_contracts  # noqa: E402

# The examples a failing check records, so the failure names what to fix without a second query.
# acceptance-gates: not a gate — how many examples a failure shows, not what it accepts.
SAMPLE_LIMIT = 5


def _qualified(table):
    namespace, name = table.split(".", 1)
    return f"{unit_price_checks.TRINO_CATALOG}.{namespace}.{name}"


def _sql_name(column):
    if not column.replace("_", "").isalnum():
        raise ValueError(f"not a contract column name: {column!r}")
    return column


def current_rows_sql(table, columns):
    """SELECT of `columns` from `table`'s current rows, as its lakehouse contract defines them.

    The rule platform_contracts.current_rows applies in Spark, as the contract artifact renders it
    once for every SQL reader (platform_contracts.current_rows_sql, root ADR-0564 §4): the contract's
    predicate, the newest row per `current_row_latest.key` by `newest_first` (nulls last), every tied
    row kept (a check counts ties; it does not refuse them as a reader does), then rows whose removal
    column says REMOVED dropped. A table read by edition has no translation yet: refused, never guessed.
    """
    contract = platform_contracts.load_lakehouse_contract(table)
    if platform_contracts.row_versions(contract)["kind"] == "editions":
        raise ValueError(f"{table}: an edition table has no Trino translation yet")
    selected = [_sql_name(column) for column in columns]
    if platform_contracts.current_row_latest(contract) is None:
        if platform_contracts.current_row_predicate(contract) is not None:
            raise ValueError(f"{table}: a current-row predicate alone has no Trino translation yet")
        return f"SELECT {', '.join(selected)} FROM {_qualified(table)}"
    return platform_contracts.current_rows_sql(contract, _qualified(table), selected)


def key_unique_sql(table):
    """(current rows, current keys, up to SAMPLE_LIMIT duplicated keys as JSON) of `table`."""
    latest = platform_contracts.current_row_latest(platform_contracts.load_lakehouse_contract(table))
    if latest is None:
        raise ValueError(f"{table}: its contract declares no current-row key")
    key = [_sql_name(column) for column in latest.key]
    listed = ", ".join(key)
    pairs = ", ".join(f"KEY '{column}' VALUE {column}" for column in key)
    return (
        f"WITH current_rows AS ({current_rows_sql(table, key)}), "
        f"counted AS (SELECT {listed}, count(*) AS copies FROM current_rows GROUP BY {listed}) "
        "SELECT sum(copies), count(*), "
        f"json_format(CAST(slice(array_agg(json_parse(json_object({pairs}))) FILTER (WHERE copies > 1), 1, "
        f"{SAMPLE_LIMIT}) AS JSON)) FROM counted"
    )


def key_unique_result(table, row, severity=AssetCheckSeverity.ERROR):
    rows, keys, sample = row
    rows, keys = int(rows or 0), int(keys or 0)
    return AssetCheckResult(
        passed=rows == keys,
        severity=severity,
        metadata={"table": table, "current_rows": rows, "current_keys": keys,
                  "duplicate_rows": rows - keys, "duplicated_keys_sample": MetadataValue.json(_json(sample))},
    )


def _json(text):
    return json.loads(text) if text else []


def current_key_unique(context, check):
    table = check.node["table_name"]
    (row,) = unit_price_checks.trino_rows(key_unique_sql(table))
    return key_unique_result(table, row, check.severity)


KINDS = {
    "current_key_unique": Kind("One current row per current-row key of the lakehouse contract.", current_key_unique),
}
