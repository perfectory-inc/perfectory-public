//! The line every data commit prints, Silver and Gold alike, so a table's rows are read from the
//! run log without a catalog read (the Gold builds' `current_records=` line, now for every lane).

use std::collections::HashMap;

use iceberg::spec::Snapshot;
use lakehouse_infrastructure::iceberg_rest_catalog::CURRENT_RECORDS_KEY;

/// The materialization metadata entry of a table's rows after the run's last commit.
const CURRENT_RECORDS: &str = "current_records";

/// Prints `lakehouse-commit <table>: snapshot <id> added_records=<n> current_records=<n>`, and
/// records the table's rows for its Dagster materialization (`pipes::record`): the tables that read
/// it compare their rows per 시도 with them, from the Dagster instance (`table_health.py`, W121g).
pub(super) fn report(table_name: &str, snapshot: &Snapshot, added_records: u64) {
    let rows = current_records(&snapshot.summary().additional_properties);
    if let Some(rows) = rows {
        crate::pipes::record(
            table_name,
            [
                (CURRENT_RECORDS.to_owned(), serde_json::json!(rows)),
                (
                    "snapshot_id".to_owned(),
                    serde_json::json!(snapshot.snapshot_id().to_string()),
                ),
            ],
        );
    }
    let current = rows.map_or_else(|| "unknown".to_owned(), |records| records.to_string());
    println!(
        "lakehouse-commit {table_name}: snapshot {} added_records={added_records} current_records={current}",
        snapshot.snapshot_id(),
    );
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
