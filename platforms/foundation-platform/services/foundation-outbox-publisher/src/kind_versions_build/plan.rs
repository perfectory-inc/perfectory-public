//! What every lane's run settles before it computes (root ADR-0615 §7), and the bounds of a commit
//! of the whole table (root ADR-0564 §3-4): the pieces of `run` that know nothing of a lane's
//! stage.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context};
use foundation_publisher_by_pnu::by_pnu_serving_manifest_publish;
use foundation_publisher_core::{
    lakehouse_catalog::CatalogSettings, lakehouse_data_commit::LakehouseDataCommitter,
};
use lakehouse_domain::{
    LakehouseTableContract, GOLD_VERSIONS_REMOVAL_COLUMN, GOLD_VERSION_SEQ_COLUMN,
};
use lakehouse_infrastructure::{
    IcebergRestCatalog, IcebergSnapshotSummary, LakehouseCatalogConfig,
};

use super::{rehearsal::Rehearsal, Serves, PARTITIONS_ENV};
use crate::{
    by_pnu_gateway_contract::ByPnuLane,
    gold_versions_commit as versions,
    gold_versions_support::{contract, judge_commit},
};

/// The bounds of root ADR-0564 §3-4 on a commit of the whole table, against its base
/// ([`judge_commit`]); a first commit has no base and none. Returns the explanation the commit
/// records.
///
/// # Errors
/// Refuses a commit past a bound (nothing is appended), and returns `explain`'s failure.
pub(super) fn whole_table_bounds(
    table: &str,
    base: Option<&versions::Base>,
    (current_records, keys_changed): (u64, u64),
    max_loss: f64,
    renumbered: Option<&versions::Renumbered>,
    explain: impl FnOnce() -> anyhow::Result<Option<String>>,
) -> anyhow::Result<Option<String>> {
    let Some(base) = base else {
        return Ok(None);
    };
    judge_commit(
        table,
        None,
        (base.current_records, current_records, keys_changed),
        max_loss,
        renumbered,
        explain,
    )
}

/// The versions table's columns but the two each commit adds: the replaced table's, and the digest
/// a replaced table whose producer wrote none gains (the served boundaries).
pub(super) fn content_columns(versions_contract: &LakehouseTableContract) -> Vec<&'static str> {
    versions_contract
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| ![GOLD_VERSION_SEQ_COLUMN, GOLD_VERSIONS_REMOVAL_COLUMN].contains(name))
        .collect()
}

/// What a lane's run settles before it computes anything (root ADR-0615 §7): whether it rehearses,
/// the catalog and the committer it writes with, the versions table's history and base commit, and
/// the inputs it reads at (a shadow's are its replaced build's, root ADR-0564 §6).
pub(super) struct Plan {
    pub(super) rehearsal: Option<Rehearsal>,
    pub(super) catalog_config: LakehouseCatalogConfig,
    pub(super) catalog: IcebergRestCatalog,
    pub(super) committer: Option<LakehouseDataCommitter>,
    /// Whether this run created the versions table.
    pub(super) created: bool,
    pub(super) history: Vec<IcebergSnapshotSummary>,
    pub(super) base: Option<versions::Base>,
    pub(super) head: Option<i64>,
    pub(super) pins: BTreeMap<String, i64>,
    /// The served parcel edition the run builds against.
    pub(super) edition: String,
    pub(super) shadow: Option<versions::Shadow>,
}

/// [`Plan`] of the versions table `table`, which the lane `lane` serves and which reads `inputs`
/// against the served parcel edition `served_edition`.
///
/// # Errors
/// Returns the catalog's or the committer's failure, a versions table that does not exist after its
/// creation, and a lane the contract does not name.
pub(super) async fn plan(
    table: lakehouse_domain::TableName,
    lane: Serves,
    inputs: &[&'static str],
    served_edition: String,
) -> anyhow::Result<Plan> {
    let versions_contract = contract(table.as_str())?;
    // A rehearsal reads with the reader's catalog token and writes nothing (root ADR-0618 §9).
    let rehearsal = Rehearsal::from_env()?;
    // The catalog as the run's environment names it: on AWS the lane's Lakekeeper client, whose
    // grants decide what it reads and writes (root ADR-0624 P6); on the host its token.
    let settings = if rehearsal.is_some() {
        CatalogSettings::reader_from_env()?
    } else {
        CatalogSettings::from_env()?
    };
    let catalog_config = settings.config.clone();
    let catalog = settings.rest_catalog().await?;
    let committer = match rehearsal {
        Some(_) => None,
        None => Some(LakehouseDataCommitter::from_env().await?),
    };
    let created = match &committer {
        Some(committer) => committer.create_table_if_absent(versions_contract).await?,
        None => false,
    };

    // A rehearsal of a table that does not exist yet rehearses its first build.
    let history = catalog.load_main_snapshot_history(table).await?;
    ensure!(
        rehearsal.is_some() || history.is_some(),
        "{table} does not exist after its creation"
    );
    let history = history.unwrap_or_default();
    let base = versions::base(&history)?;
    let head = history.first().map(|snapshot| snapshot.snapshot_id);
    let served_table = match lane {
        Serves::ByPnuLane(name) => by_pnu_serving_manifest_publish::gold_table(
            ByPnuLane::named(name)?
                .with_context(|| format!("the contract names no {name} lane"))?,
        ),
        Serves::Table(served) => {
            foundation_publisher_core::lakehouse_catalog::contract_table(served)?
        }
    };
    // A rehearsal builds its candidate from the inputs' heads, never as a shadow.
    let versions::Planned {
        pins,
        served_edition: edition,
        shadow,
    } = versions::planned_inputs(
        &catalog,
        table.as_str(),
        if rehearsal.is_some() {
            table.as_str()
        } else {
            served_table.as_str()
        },
        inputs,
        served_edition,
    )
    .await?;
    let edition = rehearsal
        .as_ref()
        .map_or(edition, |rehearsal| rehearsal.edition.clone());
    Ok(Plan {
        rehearsal,
        catalog_config,
        catalog,
        committer,
        created,
        history,
        base,
        head,
        pins,
        edition,
        shadow,
    })
}

/// The key ranges of `parts` (시군구), as a predicate on `pnu` of literals a scan can skip by.
///
/// # Errors
/// Refuses a part that is not five digits, and no part at all.
pub(crate) fn part_ranges(parts: &[String]) -> anyhow::Result<String> {
    ensure!(!parts.is_empty(), "no 시군구 holds a changed key");
    let ranges = parts
        .iter()
        .map(|part| {
            let number: u32 = part
                .parse()
                .ok()
                .filter(|_| part.len() == 5 && part.bytes().all(|byte| byte.is_ascii_digit()))
                .with_context(|| format!("the 시군구 {part:?} is not five digits"))?;
            Ok(if number == 99_999 {
                format!("(pnu >= '{part}')")
            } else {
                format!("(pnu >= '{part}' AND pnu < '{:05}')", number + 1)
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(ranges.join(" OR "))
}

/// The key range of one 시도, as a predicate on `pnu` that skips the files outside it.
pub(crate) fn sido_range(sido: &str) -> anyhow::Result<String> {
    let number: u8 = sido
        .parse()
        .ok()
        .filter(|_| sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()))
        .with_context(|| format!("the 시도 {sido:?} is not two digits"))?;
    Ok(if number == 99 {
        format!("(pnu >= '{sido}')")
    } else {
        format!("(pnu >= '{sido}' AND pnu < '{:02}')", number + 1)
    })
}

/// The 시도 [`PARTITIONS_ENV`] names.
///
/// # Errors
/// Refuses a key that is not two digits, and an empty list: a run asked for nothing was asked wrongly.
pub(crate) fn requested_partitions(text: Option<&str>) -> anyhow::Result<Option<BTreeSet<String>>> {
    let Some(text) = text else {
        return Ok(None);
    };
    let keys: BTreeSet<String> = text
        .split(',')
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .collect();
    ensure!(!keys.is_empty(), "{PARTITIONS_ENV} names no 시도");
    for key in &keys {
        ensure!(
            key.len() == 2 && key.bytes().all(|byte| byte.is_ascii_digit()),
            "{PARTITIONS_ENV} names {key:?}, not a 시도"
        );
    }
    Ok(Some(keys))
}
