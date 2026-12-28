//! `lakehouse-rebuild-publish`: publishes each declared rebuild the run's lane wrote
//! (2026-12-15 addendum 5). The lane's contract step runs it once its data contract passed on the
//! rebuild's branch (`collect_lane.publish_rebuilds`): `IcebergRestCatalog::publish_rebuild` audits
//! the branch and makes it `main` in one commit, so readers go from the old rows to the rebuilt ones
//! and never see an empty table.
//!
//! The rebuilds are the run's `FOUNDATION_PLATFORM_LAKEHOUSE_REBUILD_BRANCHES`; the catalog client is
//! the lane's (its write grant on the table). stdout: one JSON line a table, `{"published": {...}}` or
//! `{"table", "branch", "published": null}` for a branch already published or never started, with
//! `"waits_for"` (the 시도 not built yet) for one built a 시도 a run that is not whole
//! (`PartitionStates::settled`): the run of its last 시도 publishes it. A refused audit fails the
//! command and leaves `main` and the branch as they are.

use anyhow::Context;
use foundation_publisher_core::{
    lakehouse_catalog::{contract_table, CatalogSettings},
    partition_states::PartitionStates,
};
use lakehouse_infrastructure::iceberg_rest_catalog::RebuildBranches;
use serde_json::json;

pub(crate) async fn run() -> anyhow::Result<()> {
    let rebuilds = RebuildBranches::from_env()?;
    let catalog = CatalogSettings::from_env()
        .context("failed to configure the lakehouse catalog to publish a rebuild")?
        .rest_catalog()
        .await?;
    for (table, branch) in rebuilds.iter() {
        let name = contract_table(table)?;
        let built = catalog
            .load_main_snapshot_history(name)
            .await?
            .unwrap_or_default();
        let states = PartitionStates::of(&built)?;
        let mut line = json!({ "table": table, "branch": branch, "published": null });
        if !states.settled() {
            line["waits_for"] = json!(states.missing());
        } else if let Some(published) = catalog.publish_rebuild(name, branch).await? {
            line = json!({ "published": published });
        }
        println!("{line}");
    }
    Ok(())
}
