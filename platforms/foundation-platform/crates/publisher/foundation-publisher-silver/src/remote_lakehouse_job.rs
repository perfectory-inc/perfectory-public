//! The lakehouse jobs the publisher drives on the data server: the Silver refresh lanes (root
//! ADR-0169) and the cleanup each unit's `ExecStopPost` runs. The FLOOR cycle that ran here (root
//! ADR-0128, ADR-0338) is gone: the floor Silver loads as the AWS silver-refresh lane
//! `building-register-floor` (root ADR-0635 2026-12-10 addendum).

use anyhow::bail;

/// The version of the rows the Silver refresh lanes shape (root ADR-0653).
///
/// Raise it in the change that changes a row any of them writes. The lanes this module runs count
/// it, not its every byte, so a change of the shared runner (memory, retries, cleanup) re-runs
/// none of its 34 lanes; CI fails a change that moves a lane's fixture output without raising it.
pub const CODE_VERSION: &str = "1";

mod invocation_cleanup;
/// The labels a job's Compose project cleanup lists by; a tool container that carries them is removed
/// with the job's Spark container (`lakehouse_tile_bake`).
pub use invocation_cleanup::{ONEOFF_LABEL, PROJECT_LABEL};
mod silver_refresh;

/// The compare append a lane's release takes, for a job that composes its release from other
/// tables (root ADR-0317 2026-12-10: the unit prices).
pub use silver_refresh::duckdb_release::{
    append_release, CompareTarget, Release as CompareRelease, ReleaseAppend,
};
pub use silver_refresh::export_commands as silver_refresh_export_commands;

/// `ExecStopPost` of foundation-gold-panel-rebuild.service: remove the Spark container a
/// timed-out or killed run left behind (root ADR-0139).
pub fn stop_gold_panel_rebuild() -> anyhow::Result<()> {
    invocation_cleanup::run(invocation_cleanup::Job::GoldPanelRebuild)
}

/// `ExecStopPost` of foundation-lakehouse-maintenance.service: remove the Spark container a
/// timed-out or killed run left behind (root ADR-0238).
pub fn stop_lakehouse_maintenance() -> anyhow::Result<()> {
    invocation_cleanup::run(invocation_cleanup::Job::LakehouseMaintenance)
}

/// `ExecStopPost` of foundation-parcel-tile-bake@.service: remove the Spark container a timed-out
/// or killed bake left behind (root ADR-0133 §7).
pub fn stop_parcel_tile_bake() -> anyhow::Result<()> {
    invocation_cleanup::run(invocation_cleanup::Job::ParcelTileBake)
}

/// `foundation-silver-refresh@<lane>.service`: refresh one Silver lane from the newest complete
/// release in the Bronze ledger, or report it unchanged (root ADR-0169).
pub async fn run_silver_refresh() -> anyhow::Result<()> {
    silver_refresh::run().await
}

/// `ExecStopPost` of `foundation-silver-refresh@.service`: remove the export container a
/// timed-out or killed run left behind.
pub fn stop_silver_refresh() -> anyhow::Result<()> {
    silver_refresh::stop()
}

/// The shell quoting the cleanup's tests write their fake Docker with.
#[cfg(test)]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn required_lookup(
    lookup: &mut impl FnMut(&str) -> Option<String>,
    name: &str,
) -> anyhow::Result<String> {
    optional_lookup(lookup, name).ok_or_else(|| anyhow::anyhow!("{name} is required"))
}

fn optional_lookup(lookup: &mut impl FnMut(&str) -> Option<String>, name: &str) -> Option<String> {
    lookup(name)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn optional_bool_lookup(
    lookup: &mut impl FnMut(&str) -> Option<String>,
    name: &str,
) -> anyhow::Result<Option<bool>> {
    optional_lookup(lookup, name)
        .map(|value| match value.as_str() {
            "1" | "true" | "TRUE" => Ok(true),
            "0" | "false" | "FALSE" => Ok(false),
            _ => bail!("{name} must be one of 1, 0, true, false"),
        })
        .transpose()
}
