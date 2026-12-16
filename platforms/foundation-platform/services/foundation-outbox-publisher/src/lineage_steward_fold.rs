//! Moves steward decisions from the database into the lakehouse (root ADR-0115 §9), the same
//! round trip the map-edit fold makes (root ADR-0112 §7):
//!
//! 1. `export-lineage-steward-fold` writes the standing, unfolded decisions as lineage rows;
//! 2. `append-lineage-steward-fold` checks the file, stages the rows with `DuckDB` and appends them
//!    to `silver.parcel_lineage` once (root ADR-0560; it was the Spark job
//!    `lineage_steward_fold_to_silver.py`);
//! 3. `record-lineage-steward-folds` reads that step's summary and records which decisions landed.
//!
//! 법정동 pairs make the same round trip with their own reader (root ADR-0263):
//! `export-legal-dong-steward-decisions` writes the standing approvals, the pairing run
//! (`legal_dong_code_change_pairs.py`) checks and appends them to `silver.legal_dong_code_change`,
//! and `record-lineage-steward-folds` records the ones it appended.
//!
//! The row shape is `stewardship_domain::fold::lineage_row`; this module only moves files.

use std::{collections::BTreeSet, path::Path};

use anyhow::{bail, Context};
use foundation_publisher_core::lakehouse_data_commit::{
    AppendOutcome, DataAppend, LakehouseDataCommitter,
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
    lineage_steward_fold_stage::{stage_fold, LINEAGE_TABLE},
    row_account_count::staged_account,
};
use foundation_shared_kernel::settings;
use lakehouse_domain::industrial_complex_lakehouse_contracts;
use serde::Deserialize;
use stewardship_domain::fold::{lineage_row, FoldHandoff, FOLD_HANDOFF_SCHEMA_VERSION};
use stewardship_infrastructure::PgLineageStewardshipStore;
use uuid::Uuid;

const OUTPUT_ENV: &str = foundation_shared_kernel::settings::names::LINEAGE_STEWARD_FOLD_OUTPUT;
const LEGAL_DONG_OUTPUT_ENV: &str =
    foundation_shared_kernel::settings::names::LEGAL_DONG_STEWARD_DECISIONS_OUTPUT;
const SUMMARY_ENV: &str = foundation_shared_kernel::settings::names::LINEAGE_STEWARD_FOLD_SUMMARY;

async fn store() -> anyhow::Result<PgLineageStewardshipStore> {
    let pool =
        foundation_publisher_core::ledger_pool::connect(&settings::required("DATABASE_URL")?)
            .await
            .context("cannot connect to the Foundation database")?;
    Ok(PgLineageStewardshipStore::new(pool))
}

pub(crate) async fn export() -> anyhow::Result<()> {
    let path = settings::required(OUTPUT_ENV)?;
    let decisions = store().await?.foldable_decisions().await?;
    let rows = decisions
        .iter()
        .map(lineage_row)
        .collect::<Result<Vec<_>, _>>()
        .context("a standing decision does not make a lineage row")?;
    let handoff = FoldHandoff {
        schema_version: FOLD_HANDOFF_SCHEMA_VERSION.to_owned(),
        row_count: rows.len(),
        rows,
    };
    std::fs::write(&path, serde_json::to_vec(&handoff)?)
        .with_context(|| format!("cannot write {path}"))?;
    println!(
        "lineage-steward-fold-export-json {}",
        serde_json::json!({"output": path, "rows": handoff.row_count})
    );
    Ok(())
}

pub(crate) async fn export_legal_dong() -> anyhow::Result<()> {
    let path = settings::required(LEGAL_DONG_OUTPUT_ENV)?;
    let export = store().await?.legal_dong_decisions().await?;
    std::fs::write(&path, serde_json::to_vec(&export)?)
        .with_context(|| format!("cannot write {path}"))?;
    println!(
        "legal-dong-steward-decisions-export-json {}",
        serde_json::json!({
            "output": path,
            "review_items": export.review_items,
            "decisions": export.decision_count,
        })
    );
    Ok(())
}

/// Step 2: appends the exported decisions to `silver.parcel_lineage` in one snapshot, or reports
/// that `main` already records the run. Reads the export's file and writes the summary `record`
/// reads; the last stdout line is `lineage-steward-fold-json {json}`.
pub(crate) async fn append() -> anyhow::Result<()> {
    let input = settings::required(OUTPUT_ENV)?;
    let summary_path = settings::required(SUMMARY_ENV)?;
    let exported: FoldHandoff = serde_json::from_slice(
        &std::fs::read(&input).with_context(|| format!("cannot read {input}"))?,
    )
    .with_context(|| format!("{input} is not a fold handoff"))?;
    let contract = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == LINEAGE_TABLE)
        .with_context(|| format!("no contract for {LINEAGE_TABLE}"))?;
    let committer = LakehouseDataCommitter::from_env().await?;
    let shape = committer.table_shape(LINEAGE_TABLE).await?;
    let catalog = foundation_publisher_core::lakehouse_catalog::CatalogSettings::from_env()?
        .rest_catalog()
        .await?;
    // The re-run guard, read the way every load reads it (root ADR-0069).
    let already_ingested = catalog
        .load_ingested_batch_objects(LINEAGE_TABLE)
        .await?
        .with_context(|| format!("{LINEAGE_TABLE} does not exist"))?;
    let work = Path::new(&summary_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let head = catalog
        .load_main_snapshot_history(LINEAGE_TABLE)
        .await?
        .and_then(|history| history.first().map(|snapshot| snapshot.snapshot_id));
    let handoff = without_held(exported, &held_decisions(work, head)?);
    let stage = DuckDbParquetStage::open(work)?;
    let staged = stage_fold(&stage, &shape, &handoff, chrono::Utc::now())?;
    let (appended, snapshot_id) = match &staged.file {
        None => (false, None),
        Some(file) => {
            // An events table keeps every row: each row of the fold is read and kept, none replaced.
            let account = staged_account(
                stage.connection(),
                contract,
                std::slice::from_ref(file),
                None,
            )?;
            let outcome = committer
                .append(DataAppend {
                    table_name: LINEAGE_TABLE,
                    contract,
                    files: std::slice::from_ref(file),
                    batch: std::slice::from_ref(&staged.derivation_run_id),
                    already_ingested: &already_ingested,
                    summary: std::collections::BTreeMap::new(),
                    account: &account,
                })
                .await?;
            match outcome {
                AppendOutcome::Appended { snapshot, .. } => (true, Some(snapshot.snapshot_id)),
                AppendOutcome::AlreadyIngested => (false, None),
            }
        }
    };
    drop(stage);
    let summary = serde_json::json!({
        "job": "append-lineage-steward-fold",
        "derivation_run_id": staged.derivation_run_id,
        "decision_ids": staged.decision_ids,
        "rows": staged.decision_ids.len(),
        "appended": appended,
        "snapshot_id": snapshot_id,
    });
    std::fs::write(&summary_path, serde_json::to_vec_pretty(&summary)?)
        .with_context(|| format!("cannot write {summary_path}"))?;
    println!("lineage-steward-fold-json {summary}");
    Ok(())
}

/// What the append step reports.
#[derive(Debug, Deserialize)]
struct FoldSummary {
    derivation_run_id: String,
    decision_ids: Vec<Uuid>,
}

pub(crate) async fn record() -> anyhow::Result<()> {
    let path = settings::required(SUMMARY_ENV)?;
    let text = std::fs::read_to_string(&path).with_context(|| format!("cannot read {path}"))?;
    let summary: FoldSummary =
        serde_json::from_str(&text).with_context(|| format!("{path} is not a fold summary"))?;
    if summary.decision_ids.is_empty() {
        bail!("{path} names no decisions; nothing was folded");
    }
    let recorded = store()
        .await?
        .record_folds(&summary.decision_ids, &summary.derivation_run_id)
        .await?;
    println!(
        "lineage-steward-fold-record-json {}",
        serde_json::json!({
            "derivation_run_id": summary.derivation_run_id,
            "decisions": summary.decision_ids.len(),
            "newly_recorded": recorded,
        })
    );
    Ok(())
}

/// The decisions whose steward rows `silver.parcel_lineage` holds at `head` (their `evidence_ref`'s
/// `decision_id`); none before the table's first snapshot.
fn held_decisions(work: &Path, head: Option<i64>) -> anyhow::Result<BTreeSet<String>> {
    let Some(head) = head else {
        return Ok(BTreeSet::new());
    };
    let stage = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let rows = stage
        .connection()
        .prepare(&format!(
            "SELECT DISTINCT json_extract_string(evidence_ref, '$.decision_id') FROM {} \
             WHERE evidence_kind = 'steward' AND evidence_ref IS NOT NULL",
            table_at(
                LINEAGE_TABLE.as_str(),
                lakehouse_infrastructure::SnapshotPin::head(head)
            )?
        ))?
        .query_map([], |row| row.get::<_, Option<String>>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows.into_iter().flatten().collect())
}

/// The export without the decisions the table already holds.
///
/// A fold record says a decision was folded, not that the table still holds it: a table rebuilt
/// from Bronze lost every row an earlier fold put in it, so every standing decision is exported
/// and only the rows the table holds are left out (coordinator 2026-12-08, W121g).
fn without_held(mut handoff: FoldHandoff, held: &BTreeSet<String>) -> FoldHandoff {
    handoff.rows.retain(|row| !held.contains(&row.decision_id));
    handoff.row_count = handoff.rows.len();
    handoff
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use stewardship_domain::fold::{FoldHandoff, StewardLineageRow, FOLD_HANDOFF_SCHEMA_VERSION};

    use super::without_held;

    fn row(decision_id: &str) -> StewardLineageRow {
        StewardLineageRow {
            decision_id: decision_id.to_owned(),
            predecessor_pnu: Some("9999910100100010000".to_owned()),
            successor_pnu: "9999920100100010000".to_owned(),
            relation: "code_change".to_owned(),
            grade: "official".to_owned(),
            evidence_kind: "steward".to_owned(),
            evidence_ref: format!("{{\"decision_id\":\"{decision_id}\"}}"),
            from_snapshot_id: "s1".to_owned(),
            to_snapshot_id: "s2".to_owned(),
            effective_date: "2099-01-01".to_owned(),
        }
    }

    /// W121g, 2026-12-08: a table rebuilt from Bronze regains the steward rows earlier folds put in
    /// it, and a table that holds them gets nothing new.
    #[test]
    fn a_rebuilt_table_regains_the_steward_rows_and_an_unchanged_one_gets_none() {
        let exported = FoldHandoff {
            schema_version: FOLD_HANDOFF_SCHEMA_VERSION.to_owned(),
            row_count: 2,
            rows: vec![row("a"), row("b")],
        };
        let rebuilt = without_held(exported.clone(), &BTreeSet::new());
        assert_eq!(rebuilt, exported);
        let unchanged = without_held(
            exported.clone(),
            &BTreeSet::from(["a".to_owned(), "b".to_owned()]),
        );
        assert_eq!((unchanged.row_count, unchanged.rows.len()), (0, 0));
        let one_new = without_held(exported, &BTreeSet::from(["a".to_owned()]));
        assert_eq!(
            one_new
                .rows
                .iter()
                .map(|row| row.decision_id.as_str())
                .collect::<Vec<_>>(),
            ["b"]
        );
        assert_eq!(one_new.row_count, 1);
    }
}
