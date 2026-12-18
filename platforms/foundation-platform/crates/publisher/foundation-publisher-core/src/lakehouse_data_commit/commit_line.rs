//! The line every data commit prints, Silver and Gold alike, so a table's rows are read from the
//! run log without a catalog read (the Gold builds' `current_records=` line, now for every lane).

use std::collections::HashMap;

use iceberg::spec::Snapshot;
use lakehouse_infrastructure::iceberg_rest_catalog::CURRENT_RECORDS_KEY;

/// The materialization metadata entry of a table's rows after the run's last commit.
const CURRENT_RECORDS: &str = "current_records";

/// The materialization metadata entries of what the last commit wrote (root ADR-0314 §4): the share
/// of the table's bytes it added and, when it says how many keys it changed, the share of the table's
/// rows those are. Shown on every commit, not judged: a write that rewrites far more than it changed
/// shows as the first far above the second. They replace a bound no one measured (the acceptance
/// gate `write_amplification`, at most 10 times the key share, read by a host job that no longer
/// runs; 2026-12-18).
const ADDED_BYTES_SHARE: &str = "added_bytes_share";
const KEYS_CHANGED_SHARE: &str = "keys_changed_share";

/// The materialization metadata entry of the newest snapshot of a table that changed its rows in
/// the run: a lane on the table asset model takes it as the table's data version (Dagster asset
/// redesign, owner 2026-12-17), so a table the run did not change keeps its version.
pub(super) const SNAPSHOT_ID: &str = "snapshot_id";

/// Prints `lakehouse-commit <table>: snapshot <id> added_records=<n> current_records=<n>`, and
/// records the table's snapshot and rows for its Dagster materialization (`pipes::record`, W121g).
pub(super) fn report(table_name: &str, snapshot: &Snapshot, added_records: u64) {
    let rows = current_records(&snapshot.summary().additional_properties);
    crate::pipes::record(
        table_name,
        std::iter::once((
            SNAPSHOT_ID.to_owned(),
            serde_json::json!(snapshot.snapshot_id().to_string()),
        ))
        .chain(rows.map(|rows| (CURRENT_RECORDS.to_owned(), serde_json::json!(rows))))
        .chain(write_shares(&snapshot.summary().additional_properties)),
    );
    let current = rows.map_or_else(|| "unknown".to_owned(), |records| records.to_string());
    println!(
        "lakehouse-commit {table_name}: snapshot {} added_records={added_records} current_records={current}",
        snapshot.snapshot_id(),
    );
}

/// [`ADDED_BYTES_SHARE`] and [`KEYS_CHANGED_SHARE`] of a commit's summary, each when its parts are
/// there (Iceberg's `added-files-size` and `total-files-size`; `foundation.keys-changed` and the rows).
#[allow(clippy::cast_precision_loss)] // byte and row counts far below 2^52
pub(super) fn write_shares(
    summary: &HashMap<String, String>,
) -> impl Iterator<Item = (String, serde_json::Value)> {
    let read = |key: &str| summary.get(key).and_then(|value| value.parse::<u64>().ok());
    // Iceberg leaves out a size that is zero.
    let added = read("total-files-size")
        .filter(|total| *total > 0)
        .map(|total| read("added-files-size").unwrap_or(0) as f64 / total as f64);
    let keys = read(super::KEYS_CHANGED_PROPERTY)
        .zip(current_records(summary).filter(|rows| *rows > 0))
        .map(|(keys, rows)| keys as f64 / rows as f64);
    [(ADDED_BYTES_SHARE, added), (KEYS_CHANGED_SHARE, keys)]
        .into_iter()
        .filter_map(|(name, share)| share.map(|share| (name.to_owned(), serde_json::json!(share))))
}

/// The rows a table holds after a commit, from the commit's summary: a table of appended row
/// versions records its current rows (`foundation.current-records`, root ADR-0564 §5), any other
/// holds its `total-records` less its `total-position-deletes`. A position delete a compaction left
/// pointing at no live file is still subtracted (`IcebergRestCatalog::load_snapshot_record_count`
/// reads those from the manifests), so the line can undercount a table a merge once wrote to.
pub(super) fn current_records(summary: &HashMap<String, String>) -> Option<u64> {
    let read = |key: &str| summary.get(key).and_then(|value| value.parse::<u64>().ok());
    read(CURRENT_RECORDS_KEY)
        .or_else(|| read("total-records")?.checked_sub(read("total-position-deletes").unwrap_or(0)))
}
