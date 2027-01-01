//! Every HUB family lane's export through the shared streaming engine, and every dataset folder's.
//!
//! The lane's source contract and Silver table both come from its family file entry, or from its folder.

use anyhow::Context;
use lakehouse_domain::{FolderLane, HubFamilyLane};

use crate::hub_register_silver_export::{self, Layout};

pub(crate) fn layout(lane: &HubFamilyLane) -> anyhow::Result<Layout> {
    Layout::parse(lane.source_document, &lane.table)
        .with_context(|| format!("{}: {} is not a HUB layout", lane.family_file, lane.id))
}

/// Exports the selected national ZIP of family lane `id` as a complete Silver handoff.
///
/// # Errors
/// Fails on an unknown lane, invalid configuration, source layout/integrity or publication errors.
pub async fn run(id: &str) -> anyhow::Result<()> {
    let lane = lakehouse_domain::hub_family_lane_by_id(id)
        .with_context(|| format!("{id} is not a HUB family lane"))?;
    hub_register_silver_export::run(lane.env_prefix, layout(lane)?).await
}

pub(crate) fn folder_layout(lane: &FolderLane) -> anyhow::Result<Layout> {
    Layout::parse(lane.source_document, lane.table)
        .with_context(|| format!("{} is not a HUB layout", lane.table.table_name))
}

/// The layout of the folder's lane `id`, for tests that read one.
#[cfg(test)]
pub(crate) fn folder_layout_of(id: &str) -> anyhow::Result<Layout> {
    let mut lanes = lakehouse_domain::FOLDER_LANES.iter();
    let lane = lanes.find(|lane| lane.id == id);
    folder_layout(lane.with_context(|| format!("no folder's lane is {id}"))?)
}

/// Exports a release of a dataset folder's lane, by the command `export`, as a complete Silver handoff.
///
/// # Errors
/// No folder has such a lane; or as [`run`], and for a file with a header
/// [`crate::land_use_silver_export::run_folder`].
pub async fn run_folder(export: &str) -> anyhow::Result<()> {
    let lane = lakehouse_domain::folder_lane_by_export(export)
        .with_context(|| format!("no folder's lane is exported by {export}"))?;
    if lane.header.is_empty() {
        hub_register_silver_export::run(lane.env_prefix, folder_layout(lane)?).await
    } else {
        crate::land_use_silver_export::run_folder(export).await
    }
}
