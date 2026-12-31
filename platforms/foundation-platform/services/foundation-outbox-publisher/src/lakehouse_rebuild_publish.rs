//! The declared rebuilds a run's lane wrote, published once its data contract passed on their branches (2026-12-15
//! addendum 5), before the run's candidates (`lakehouse_candidate.rs`): `IcebergRestCatalog::publish_rebuild` audits a
//! branch and makes it `main` in one commit, so readers go from the old rows to the rebuilt ones and never see an empty
//! table.
//!
//! stdout: one JSON line a table, `{"published": {...}}` or `{"table", "branch", "published": null}` for a branch already
//! published or never started, with `"waits_for"` (the 시도 not built yet) for one built a 시도 a run that is not whole
//! (`PartitionStates::settled`): the run of its last 시도 publishes it. A refused audit fails the command and leaves
//! `main` and the branch as they are.
//!
//! A rebuild of a table the acceptance gate `gold_row_loss` names is held to it here, whole and by 시도,
//! beside the rows readers have. Each of its builds was held to its own branch alone, which starts
//! empty, so until this step no one had put the two side by side.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use foundation_publisher_core::{
    acceptance_gates,
    partition_states::{PartitionStates, VERSION_SEQ_PROPERTY},
    refusal::Refused,
};
use lakehouse_domain::LakehouseError;
use lakehouse_infrastructure::{
    iceberg_rest_catalog::CURRENT_RECORDS_KEY, IcebergRestCatalog, IcebergSnapshotSummary,
};
use serde_json::json;

use crate::gold_versions_support::{fewest_rows, max_row_loss_fraction_of, ROW_LOSS_GATE};

/// The whole table, beside its 시도.
const WHOLE: &str = "the whole table";

/// Publishes each rebuild `catalog`'s run writes, once it is whole.
///
/// # Errors
/// [`keeps_the_rows`]' and `IcebergRestCatalog::publish_rebuild`'s.
pub(crate) async fn publish(catalog: &IcebergRestCatalog) -> anyhow::Result<()> {
    let stored = catalog.as_stored();
    for (table, branch) in catalog.rebuild_branches().tables()? {
        let built = catalog
            .load_main_snapshot_history(table)
            .await?
            .unwrap_or_default();
        let states = PartitionStates::of(&built)?;
        let mut line = json!({ "table": table, "branch": branch, "published": null });
        if states.settled() {
            let served = stored
                .load_main_snapshot_history(table)
                .await?
                .unwrap_or_default();
            keeps_the_rows(
                table.as_str(),
                branch,
                &rows_of(&served)?,
                &rows_of(&built)?,
            )?;
            let published = catalog.publish_rebuild(table, branch).await;
            if let Some(published) = published.map_err(audited)? {
                line = json!({ "published": published });
            }
        } else {
            line["waits_for"] = json!(states.missing());
        }
        println!("{line}");
    }
    Ok(())
}

/// An audit's refusal as the one no step asks again.
fn audited(error: LakehouseError) -> anyhow::Error {
    match error {
        LakehouseError::RebuildRefused(reason) => Refused(reason).into(),
        other => other.into(),
    }
}

/// The current rows `history` (newest first) records: of [`WHOLE`] and, in a table that commits a 시도
/// at a time, of each 시도. Nothing for a table without a commit of row versions.
fn rows_of(history: &[IcebergSnapshotSummary]) -> anyhow::Result<BTreeMap<String, u64>> {
    let mut rows: BTreeMap<String, u64> = PartitionStates::of(history)?
        .sidos
        .into_iter()
        .map(|(sido, state)| (sido, state.current_records))
        .collect();
    let newest = history
        .iter()
        .find(|snapshot| snapshot.summary.contains_key(VERSION_SEQ_PROPERTY));
    if let Some(count) = newest.and_then(|commit| commit.summary.get(CURRENT_RECORDS_KEY)) {
        let count = count
            .parse()
            .with_context(|| format!("{CURRENT_RECORDS_KEY} {count:?} is not a count"))?;
        rows.insert(WHOLE.to_owned(), count);
    }
    Ok(rows)
}

/// Refuses the rebuild of `table` on `branch` that holds fewer rows than [`ROW_LOSS_GATE`] admits beside the
/// `served` ones: what it admits of this one rebuild (`<table>@<branch>`, a loss that is explained; a branch
/// is never named twice), else of the table. A 시도 may also lose what is its count's own noise, so that one
/// of a few dozen rows is not refused for one of them. A table the gate does not name is not held to it.
///
/// # Errors
/// The rebuild lacks more than the gate admits, or the gate's bounds are unreadable.
#[allow(clippy::cast_precision_loss)] // row counts far below 2^52
fn keeps_the_rows(
    table: &str,
    branch: &str,
    served: &BTreeMap<String, u64>,
    built: &BTreeMap<String, u64>,
) -> anyhow::Result<()> {
    if !acceptance_gates::judges(ROW_LOSS_GATE, table)? {
        return Ok(());
    }
    let own = format!("{table}@{branch}");
    let max_loss = acceptance_gates::threshold(ROW_LOSS_GATE, &own)
        .map_or_else(|_| max_row_loss_fraction_of(table), |bound| Ok(bound.value))?;
    let sigmas = acceptance_gates::argument("parcel_source_resolution", "noise_sigmas")?;
    let lost: Vec<String> = served
        .iter()
        .filter_map(|(of, &before)| {
            let after = built.get(of).copied().unwrap_or(0);
            let noise = if of == WHOLE {
                0.0
            } else {
                sigmas * (before as f64).sqrt()
            };
            let fewest = fewest_rows(before, max_loss).min(before as f64 - noise);
            ((after as f64) < fewest).then(|| format!("{of}: {before} -> {after}"))
        })
        .collect();
    ensure!(
        lost.is_empty(),
        Refused(format!(
            "{table}: the rebuild is not published and readers keep the rows they have, for it holds fewer \
             (the acceptance gate {ROW_LOSS_GATE} admits a loss of {max_loss}): {}. A loss that is explained \
             is admitted by the threshold {own} in acceptance-gates.contract.json",
            lost.join("; ")
        ))
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{fewest_rows, keeps_the_rows, max_row_loss_fraction_of, rows_of, WHOLE};
    use foundation_publisher_core::partition_states::{
        BuiltFrom, PartitionStates, PARTITION_STATE_PROPERTY, VERSION_SEQ_PROPERTY,
    };
    use lakehouse_infrastructure::{
        iceberg_rest_catalog::CURRENT_RECORDS_KEY, IcebergSnapshotSummary,
    };
    use std::collections::BTreeMap;

    const TABLE: &str = "gold.parcel_factory";
    const BRANCH: &str = "rebuild-2026-12-28-place-in-key";

    /// A table's history as the catalog shows it: a compaction after the commit that records `sidos`.
    fn history(sidos: &[(&str, u64)]) -> anyhow::Result<Vec<IcebergSnapshotSummary>> {
        let from = BuiltFrom {
            pins: BTreeMap::new(),
            code_version: "c".to_owned(),
            served_edition: "e".to_owned(),
            editions: BTreeMap::new(),
        };
        let mut states = PartitionStates::default();
        for (sido, rows) in sidos {
            states.record(sido, "v", &from, *rows, None);
        }
        let whole: u64 = sidos.iter().map(|(_, rows)| rows).sum();
        let commit = [
            (VERSION_SEQ_PROPERTY, "1".to_owned()),
            (CURRENT_RECORDS_KEY, whole.to_string()),
            (PARTITION_STATE_PROPERTY, states.property()?),
        ];
        let snapshot = |snapshot_id, summary: &[(&str, String)]| IcebergSnapshotSummary {
            snapshot_id,
            timestamp_ms: None,
            summary: summary
                .iter()
                .map(|(key, value)| ((*key).to_owned(), value.clone()))
                .collect(),
        };
        Ok(vec![
            snapshot(2, &[("operation", "replace".to_owned())]),
            snapshot(1, &commit),
        ])
    }

    fn judged(table: &str, served: &[(&str, u64)], built: &[(&str, u64)]) -> anyhow::Result<()> {
        keeps_the_rows(
            table,
            BRANCH,
            &rows_of(&history(served)?)?,
            &rows_of(&history(built)?)?,
        )
    }

    #[test]
    fn a_rebuild_takes_the_served_rows_place_only_when_it_holds_them() -> anyhow::Result<()> {
        let served = [("36", 44), ("41", 36_689), ("50", 622)];
        judged(TABLE, &served, &[("36", 43), ("41", 36_690), ("50", 622)])?;
        // A 시도 gone, too small to show in the whole table, and a whole that lost a hundredth and more.
        for (built, said) in [
            (vec![("41", 36_689), ("50", 622)], "36: 44 -> 0"),
            (
                vec![("36", 44), ("41", 36_200), ("50", 622)],
                "the whole table: 37355 -> 36866",
            ),
        ] {
            let refused = judged(TABLE, &served, &built).err();
            let refused = refused.map(|error| error.to_string()).unwrap_or_default();
            assert!(refused.contains(said), "{refused}");
        }
        // A Silver table's rebuild is held to its editions (`publish_rebuild`), not to this gate.
        judged("silver.land_right_registration", &served, &[("41", 1)])?;
        // What is admitted of one rebuild is admitted of no other, nor of the table's own commits.
        let (built, table) = (
            [("36", 42), ("41", 35_000), ("50", 600)],
            "gold.building_profile",
        );
        judged(table, &served, &built)?;
        let rows = |sidos: &[(&str, u64)]| rows_of(&history(sidos)?);
        assert!(keeps_the_rows(table, "rebuild-next", &rows(&served)?, &rows(&built)?).is_err());
        assert!(fewest_rows(37_355, max_row_loss_fraction_of(table)?) > 35_642.0);
        // The first rows of a table have none to be held to.
        keeps_the_rows(TABLE, BRANCH, &rows_of(&[])?, &rows(&served)?)?;
        assert_eq!(rows_of(&history(&served)?)?.get(WHOLE), Some(&37_355));
        Ok(())
    }
}
