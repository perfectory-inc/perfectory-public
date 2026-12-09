//! The one reader of `silver.parcel_lineage` (root ADR-0145 2026-12-09 addendum): what
//! [`current_lineage`] reads, and a guard that no reader takes the table any other way.

use std::path::Path;

use duckdb::Connection;

use super::{current_lineage, LINEAGE_TABLE};

/// Per edition pair and successor 시도 the newest derivation of the newest rules, and the stewards'
/// rows beside them.
#[test]
fn a_reader_takes_each_groups_newest_derivation_and_the_stewards_rows() -> anyhow::Result<()> {
    let connection = Connection::open_in_memory()?;
    connection.execute_batch(
        "CREATE TABLE lineage (predecessor_pnu VARCHAR, successor_pnu VARCHAR, evidence_kind VARCHAR, \
           from_snapshot_id VARCHAR, to_snapshot_id VARCHAR, rules_version VARCHAR, derived_at_utc TIMESTAMPTZ);
         INSERT INTO lineage VALUES
           -- 99 was derived again under v3: its v2 row is not read
           ('9999910100100010000', '9999920100100010000', 'code_pair', 'a', 'b', 'parcel-lineage.v2', to_timestamp(4070000900)),
           ('9999910100100010000', '9999920100100020000', 'code_pair', 'a', 'b', 'parcel-lineage.v3', to_timestamp(4070000000)),
           ('9999910100100030000', '9999920100100030000', 'steward', 'a', 'b', 'steward-v1', to_timestamp(4070000000)),
           -- the pair a → d has not been reached by v3 yet: its v2 row is read
           ('9999910100100040000', '9999940100100040000', 'code_pair', 'a', 'd', 'parcel-lineage.v2', to_timestamp(4070000000)),
           -- another pair of 99 is its own group
           ('9999920100100010000', '9999930100100010000', 'code_pair', 'b', 'c', 'parcel-lineage.v10', to_timestamp(4070000000)),
           ('9999920100100020000', '9999930100100020000', 'code_pair', 'b', 'c', 'parcel-lineage.v9', to_timestamp(4070000000)),
           -- the pair a → e was derived twice under v3 with other link methods: only the newest
           -- derivation is read, so the link it dropped is not
           ('9999910100100050000', '9999950100100010000', 'code_change_by_name', 'a', 'e', 'parcel-lineage.v3+code_change_by_name.1', to_timestamp(4070000000)),
           ('9999910100100060000', '9999950100100020000', 'jibun_change', 'a', 'e', 'parcel-lineage.v3+code_change_by_name.1', to_timestamp(4070000000)),
           ('9999910100100060000', '9999950100100020000', 'jibun_change', 'a', 'e', 'parcel-lineage.v3+jibun_change.1', to_timestamp(4070000900));",
    )?;
    let read: Vec<String> = connection
        .prepare(&format!(
            "SELECT successor_pnu FROM {} ORDER BY 1",
            current_lineage("lineage")
        ))?
        .query_map([], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    assert_eq!(
        read,
        [
            "9999920100100020000",
            "9999920100100030000",
            "9999930100100010000",
            "9999940100100040000",
            "9999950100100020000",
        ]
    );
    Ok(())
}

/// The reading sites of this crate, the by-PNU crate and the publisher service: `(file, line)`
/// of each that names a lineage relation (`Source::of`, `table_at` or the catalog name in SQL)
/// not handed to [`current_lineage`] on that line or the one before, and of each spelling of the
/// table's name outside this stage. Comments and test files are not read.
fn raw_reads(root: &Path, found: &mut Vec<String>) -> anyhow::Result<()> {
    // The derivation's own check of the groups its rules hold, and the review queue and the
    // stewards' fold, which leave with the stewards (root ADR-0645 §8).
    const OWN: [&str; 4] = [
        "parcel_lineage_stage.rs",
        "parcel_lineage_schedule.rs",
        "lineage_review_queue_stage.rs",
        "lineage_steward_fold.rs",
    ];
    for entry in std::fs::read_dir(root)? {
        let path = entry?.path();
        let name = path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        if path.is_dir() {
            if !matches!(name.as_str(), "tests" | "fixtures") {
                raw_reads(&path, found)?;
            }
            continue;
        }
        if path.extension().and_then(|extension| extension.to_str()) != Some("rs")
            || name.ends_with("tests.rs")
            || OWN.contains(&name.as_str())
        {
            continue;
        }
        let text = std::fs::read_to_string(&path)?;
        let mut before = "";
        for (index, line) in text.lines().enumerate() {
            let code = line.trim();
            if code.starts_with("//") {
                continue;
            }
            let read = (code.contains("LINEAGE_SOURCE") || code.contains("LINEAGE_TABLE"))
                && (code.contains("table_at(")
                    || code.contains(".of(")
                    || code.contains(".{LINEAGE_")
                    || code.contains("FROM {LINEAGE_"));
            let wrapped = code.contains("current_lineage(") || before.contains("current_lineage(");
            if (read && !wrapped) || code.contains(&format!("\"{LINEAGE_TABLE}\"")) {
                found.push(format!("{}:{}", path.display(), index + 1));
            }
            before = code;
        }
    }
    Ok(())
}

/// No reader takes the raw table: a read of it mixes two rule sets once a group is derived again.
#[test]
fn every_lineage_reader_goes_through_current_lineage() -> anyhow::Result<()> {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    for root in [
        manifest.join("src"),
        manifest.join("../foundation-publisher-by-pnu/src"),
        manifest.join("../../../services/foundation-outbox-publisher/src"),
    ] {
        raw_reads(&root, &mut found)?;
    }
    assert!(
        found.is_empty(),
        "read {LINEAGE_TABLE} through parcel_lineage_stage::current_lineage: {found:#?}"
    );
    Ok(())
}
