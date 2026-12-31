//! `run-computed-current-table`: one computed current table as its own AWS lane, so
//! its Dagster asset is that table alone (owner 2026-12-17, the per-table Dagster redesign's first
//! step). Its lane's contract names the table (`TABLE`); the run computes it again when an input
//! head (or the day, KST, where its batch reads it) moved since its rows, or while its code moved (`code_change::whole`), and
//! nothing otherwise. Dagster starts it when an input's data version changes and at the day's beat.

use anyhow::Context;
use foundation_publisher_core::{
    code_change,
    lakehouse_data_commit::{Computed, LakehouseDataCommitter},
    pipes,
};
use foundation_publisher_silver::current_rows_follow::DuckDbCurrentRows;
use foundation_shared_kernel::settings;
use lakehouse_domain::COMPUTED_CURRENT_TABLES;
use serde_json::json;

const PREFIX: &str = "FOUNDATION_PLATFORM_COMPUTED_CURRENT";

/// One run of the lane: its table computed again, or found standing.
///
/// # Errors
/// The contract names no computed current table, or the computation fails.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let name = settings::required(&format!("{PREFIX}_TABLE"))?;
    let computed = COMPUTED_CURRENT_TABLES
        .iter()
        .find(|computed| computed.contract.table_name.as_str() == name)
        .with_context(|| format!("{PREFIX}_TABLE is {name:?}: not a computed current table"))?;
    let rebuild = code_change::rebuild()?;
    let done = LakehouseDataCommitter::from_env()
        .await?
        .compute_current(
            &DuckDbCurrentRows,
            computed,
            code_change::whole(rebuild.as_deref()),
        )
        .await?;
    let word = match done {
        Computed::WaitingFor(input) => {
            println!("computed-current-lane {name} waiting for {input}");
            pipes::not_ready(&format!(
                "{input} {}",
                crate::gold_versions_commit::NOT_LOADED
            ));
            pipes::outcome("waiting", Some(&json!({ "waiting_for": input.as_str() })));
            return Ok(());
        }
        Computed::Unchanged => "unchanged",
        Computed::Changed => "changed",
    };
    println!("computed-current-lane {name} {word}");
    pipes::outcome(word, Some(&json!({ "table": name })));
    Ok(())
}
