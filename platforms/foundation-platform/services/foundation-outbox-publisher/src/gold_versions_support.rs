//! What every Gold versions build of the publisher reads besides its own stage: the table contracts,
//! the rebuild contract, the acceptance gates' bounds, the served parcel edition and the run
//! summary. The builds are `kind_versions_build` (every by-PNU kind lane), `place_id_versions_build`
//! and `lineage_review_queue_versions_build`.

use anyhow::Context;
use foundation_publisher_core::{
    acceptance_gates::{self, Bound},
    lakehouse_data_commit::LakehouseDataCommitter,
    pipes,
};
use foundation_publisher_silver::vworld_parcel_source_contract;

use std::collections::BTreeMap;

use crate::gold_versions_commit::{Base, Renumbered};
use lakehouse_domain::{industrial_complex_lakehouse_contracts, LakehouseTableContract, TableName};
use serde_json::{json, Value};

pub(crate) const PARCEL_SOURCE_CONTRACT: &str =
    include_str!("../../../datasets/silver/parcel-boundary/vworld-parcel-source-objects.json");
pub(crate) const REBUILD_CONTRACT: &str =
    include_str!("../../../contracts/lakehouse/gold-panel-rebuild.contract.json");
/// The acceptance gate a commit's loss of current rows is judged by.
pub(crate) const ROW_LOSS_GATE: &str = "gold_row_loss";
/// The acceptance gate a commit's share of changed keys is judged by.
pub(crate) const CHANGED_KEY_SHARE_GATE: &str = "gold_versions_changed_key_share";

/// The share of the current rows one commit may change: past it the run stops, unless the code or
/// the served edition moved, which explains a change of any size. The
/// bound and its reason are the acceptance gate's (`acceptance-gates.contract.json`).
pub(crate) fn changed_key_share() -> anyhow::Result<Bound> {
    acceptance_gates::threshold(CHANGED_KEY_SHARE_GATE, "changed_key_share")
}

/// What the bounds say of one commit.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// Within the bounds, or past the changed-key share with what explains it (the commit records
    /// it).
    Admitted(Option<String>),
    /// Past a bound: why. Nothing of the commit is appended.
    Refused(String),
}

/// [`judge`], refusing the commit as the run's failure.
///
/// # Errors
/// Refuses a commit past a bound (nothing of it is appended), and returns `explain`'s failure.
pub(crate) fn judge_commit(
    table: &str,
    sido: Option<&str>,
    counts: (u64, u64, u64),
    max_loss: f64,
    renumbered: Option<&Renumbered>,
    explain: impl FnOnce() -> anyhow::Result<Option<String>>,
) -> anyhow::Result<Option<String>> {
    match judge(table, sido, counts, max_loss, renumbered, explain)? {
        Verdict::Admitted(explained) => Ok(explained),
        Verdict::Refused(why) => anyhow::bail!(why),
    }
}

/// The bounds on a commit of `table`, or of its 시도 `sido`, against the
/// `rows_before` current rows it starts from: it may not hold fewer than `max_loss` allows, nor change
/// more keys than [`changed_key_share`] admits unless `explain` (asked once the rows are kept) says
/// why. A changed key a renumbering only re-issued (`renumbered`, [`Renumbered`]) is not counted;
/// the gate records how many and in which columns the renumbered keys differ.
/// Each verdict is reported as the table's check of its gate
/// (`pipes::gate_verdict`).
///
/// # Errors
/// The gate's bound is unreadable, its verdict is not reported, or `explain` fails; a refusal is a
/// [`Verdict`].
#[allow(clippy::cast_precision_loss)] // row counts far below 2^52
pub(crate) fn judge(
    table: &str,
    sido: Option<&str>,
    (rows_before, rows_after, keys_changed): (u64, u64, u64),
    max_loss: f64,
    renumbered: Option<&Renumbered>,
    explain: impl FnOnce() -> anyhow::Result<Option<String>>,
) -> anyhow::Result<Verdict> {
    let of = sido.map_or_else(
        || table.to_owned(),
        |sido| format!("시도 {sido} of {table}"),
    );
    let floor = (1.0 - max_loss) * rows_before as f64;
    let kept = rows_after as f64 >= floor;
    pipes::gate_verdict(
        ROW_LOSS_GATE,
        table,
        kept,
        [
            ("sido".to_owned(), json!(sido)),
            ("rows_before".to_owned(), json!(rows_before)),
            ("rows_after".to_owned(), json!(rows_after)),
            ("bound".to_owned(), json!(format!("loss <= {max_loss}"))),
        ],
    )?;
    if !kept {
        return Ok(Verdict::Refused(format!(
            "{of} would hold {rows_after} current rows, fewer than the {floor:.0} its {rows_before} \
             allow (the acceptance gate {ROW_LOSS_GATE} admits a loss of {max_loss}): nothing of it \
             was appended"
        )));
    }
    let reissued = renumbered.map_or(0, |renumbered| renumbered.reissued);
    let counted = keys_changed.saturating_sub(reissued);
    let fraction = counted as f64 / rows_before.max(1) as f64;
    let bound = changed_key_share()?;
    let explained = explain()?;
    let admitted = explained.is_some() || bound.admits(fraction);
    pipes::gate_verdict(
        CHANGED_KEY_SHARE_GATE,
        table,
        admitted,
        [
            ("sido".to_owned(), json!(sido)),
            ("keys_changed".to_owned(), json!(keys_changed)),
            ("keys_counted".to_owned(), json!(counted)),
            ("renumbered".to_owned(), json!(renumbered)),
            ("rows_before".to_owned(), json!(rows_before)),
            ("changed_key_share".to_owned(), json!(fraction)),
            ("explained".to_owned(), json!(explained)),
            ("bound".to_owned(), json!(bound.to_string())),
        ],
    )?;
    if !admitted {
        return Ok(Verdict::Refused(format!(
            "{counted} of {of}'s {rows_before} current rows changed ({fraction:.3}; the \
             acceptance gate {CHANGED_KEY_SHARE_GATE} admits {bound}; {reissued} more a renumbering \
             only re-issued) with neither the code nor the served edition moved and nothing the \
             kind declares explaining it: nothing of it was appended"
        )));
    }
    Ok(Verdict::Admitted(explained))
}

pub(crate) fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// The share of its rows `replaced`'s versions table may lose: the acceptance gate [`ROW_LOSS_GATE`]'s
/// threshold for the table, else the kinds' default (`acceptance-gates.contract.json`),
/// the bound the Spark planner gives the same table.
pub(crate) fn max_row_loss_fraction_of(replaced: &str) -> anyhow::Result<f64> {
    Ok(acceptance_gates::threshold_for(ROW_LOSS_GATE, replaced)?.value)
}

/// The served parcel edition's `silver.parcel_boundary.source_snapshot_id`.
pub(crate) fn served_edition() -> anyhow::Result<String> {
    let view = vworld_parcel_source_contract::served_edition_view(PARCEL_SOURCE_CONTRACT)?;
    let contract: Value = serde_json::from_str(PARCEL_SOURCE_CONTRACT)?;
    let prefix = contract["snapshot_id_prefix"]
        .as_str()
        .context("the parcel source contract names no snapshot_id_prefix")?;
    let edition = view["edition"]
        .as_str()
        .context("the served edition view names no edition")?;
    Ok(format!("{prefix}{edition}"))
}

/// Writes the run's summary file, what the unit's script and the cut-over's gold step read.
/// A run's outcome when an input's current table stands at no snapshot of its pin's rows: it waits
/// for the owner's approved national run that builds it, as a load Dagster holds
/// for its new code (`definitions.HELD`).
pub(crate) const HELD: &str = "held";
/// The summary field that says which current tables a held run waits for.
pub(crate) const CURRENT_TABLE_UNBUILT: &str = "current_table_unbuilt";

/// Ends a run held by `gold_versions_commit::current_pins`: its line, and a summary of outcome
/// [`HELD`] that says why ([`CURRENT_TABLE_UNBUILT`]). No input is read and no row is committed.
///
/// First `committer` (none in a rehearsal) brings the current table of each table the lane writes
/// (`written`) to its head: it holds what the lane already built, so its readers do not wait for
/// this lane's inputs too.
///
/// # Errors
/// A current table cannot follow, or the summary cannot be written.
pub(crate) async fn held(
    committer: Option<&LakehouseDataCommitter>,
    written: &[TableName],
    summary_path: &str,
    job: &str,
    table: TableName,
    why: &str,
) -> anyhow::Result<()> {
    if let Some(committer) = committer {
        for each in written {
            committer
                .follow_current_of(contract(each.as_str())?)
                .await?;
        }
    }
    println!("gold-versions {table} held: {why}");
    write_summary(
        summary_path,
        &json!({"job": job, "engine": "duckdb", "table": table, "outcome": HELD, CURRENT_TABLE_UNBUILT: why}),
    )
}

/// The pins a partial run reads its base side at (`spool_base`): an input that keeps a current table
/// where the base read it (`lost` built every key when a moved one's is gone),
/// one that did not move where this run reads it (`currents`): its pin, so its rows, are the base's.
pub(crate) fn base_pins(base: &Base, currents: &BTreeMap<String, i64>) -> BTreeMap<String, i64> {
    currents
        .clone()
        .into_iter()
        .chain(base.currents.clone())
        .chain(base.pins.clone())
        .collect()
}

pub(crate) fn write_summary(path: &str, summary: &Value) -> anyhow::Result<()> {
    std::fs::write(path, serde_json::to_vec_pretty(summary)?)
        .with_context(|| format!("cannot write {path}"))
}

#[cfg(test)]
mod tests;
