//! What every lane's run settles before it computes, and the bounds of a commit
//! of the whole table: the pieces of `run` that know nothing of a lane's
//! stage.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context};
use foundation_publisher_by_pnu::by_pnu_serving_manifest_publish;
use foundation_publisher_core::{
    lakehouse_catalog::CatalogSettings, lakehouse_data_commit::LakehouseDataCommitter,
    source_editions::pinned_editions,
};
use foundation_publisher_silver::{
    dataset_folders,
    dataset_object::collected_day,
    duckdb_parquet_stage::{table_at, DuckDbParquetStage, LakehouseRead},
};
use foundation_shared_kernel::settings;
use lakehouse_domain::{
    LakehouseTableContract, GOLD_VERSIONS_REMOVAL_COLUMN, GOLD_VERSION_SEQ_COLUMN,
};
use lakehouse_infrastructure::{IcebergRestCatalog, IcebergSnapshotSummary, SnapshotPin};

use super::{host_pins, KindBuild, Serves, PARTITIONS_ENV, REHEARSAL_ENV};
use crate::{
    by_pnu_gateway_contract::ByPnuLane,
    gold_versions_commit as versions,
    gold_versions_support::{contract, edition_of, judge, Verdict},
};

/// The bounds on a commit of the whole table, against its base
/// ([`judge`]); a first commit has no base and none. Returns the explanation the commit records.
///
/// # Errors
/// Refuses a commit past a bound (nothing is appended), and returns `explain`'s or `advanced`'s failure.
pub(super) fn whole_table_bounds(
    table: &str,
    base: Option<&versions::Base>,
    (current_records, diff): (u64, &versions::Diff),
    max_loss: f64,
    renumbered: Option<&versions::Renumbered>,
    explain: impl FnOnce() -> anyhow::Result<Option<String>>,
    advanced: impl FnOnce() -> anyhow::Result<u64>,
) -> anyhow::Result<Option<String>> {
    let Some(base) = base else {
        return Ok(None);
    };
    match judge(
        table,
        None,
        (
            base.current_records.saturating_sub(diff.ended),
            current_records,
            diff.keys(),
        ),
        max_loss,
        renumbered,
        explain,
        advanced,
    )? {
        Verdict::Admitted(explained) => Ok(explained),
        Verdict::Refused(why) => anyhow::bail!(why),
    }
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

/// What a lane's run settles before it computes anything: whether it rehearses,
/// the catalog and the committer it writes with, and what it opened.
pub(super) struct Plan {
    pub(super) rehearsal: bool,
    pub(super) catalog: IcebergRestCatalog,
    pub(super) committer: Option<LakehouseDataCommitter>,
    /// Whether this run created the versions table.
    pub(super) created: bool,
    pub(super) opened: Opened,
}

/// Every table a run asks the catalog of before it computes: the versions table's history and base
/// commit, and the inputs it reads at (a shadow's are its replaced build's).
///
/// A test opens every lane so over its own job's list of tables (`tests::opening`), so what is read
/// here for all of them is on the list of each.
pub(super) struct Opened {
    pub(super) history: Vec<IcebergSnapshotSummary>,
    pub(super) base: Option<versions::Base>,
    pub(super) head: Option<i64>,
    pub(super) pins: BTreeMap<String, i64>,
    /// The parcel edition the run builds against; empty for a table built whole, which reads no
    /// parcels.
    pub(super) edition: String,
    pub(super) shadow: Option<versions::Shadow>,
    /// The inputs' current tables (`versions::current_pins`), or why the run is held.
    pub(super) currents: Result<BTreeMap<String, i64>, String>,
    /// The day of the edition each input holds at its pin, where its loads record one. [`plan`] adds
    /// [`collected_days`].
    pub(super) editions: BTreeMap<String, chrono::NaiveDate>,
}

/// Whether the run is a rehearsal ([`REHEARSAL_ENV`]).
///
/// # Errors
/// The setting is neither on nor off.
fn rehearses() -> anyhow::Result<bool> {
    Ok(settings::one(REHEARSAL_ENV)?
        .map(|value| settings::switch(&value))
        .transpose()
        .map_err(|why| anyhow::anyhow!("{REHEARSAL_ENV} {why}"))?
        .unwrap_or(false))
}

/// [`Plan`] of `kind`'s run.
///
/// # Errors
/// Returns the catalog's or the committer's failure, a versions table that does not exist after its
/// creation, and a lane the contract does not name.
pub(super) async fn plan(kind: &KindBuild) -> anyhow::Result<Plan> {
    let table = foundation_publisher_core::lakehouse_catalog::contract_table(kind.table)?;
    let versions_contract = contract(table.as_str())?;
    // A rehearsal reads with the reader's catalog token and writes nothing.
    let rehearsal = rehearses()?;
    // The catalog as the run's environment names it: on AWS the lane's Lakekeeper client, whose
    // grants decide what it reads and writes; on the host its token.
    let catalog_settings = if rehearsal {
        CatalogSettings::reader_from_env()?
    } else {
        CatalogSettings::from_env()?
    };
    let catalog = catalog_settings.rest_catalog().await?;
    let committer = if rehearsal {
        None
    } else {
        Some(LakehouseDataCommitter::from_env().await?)
    };
    let created = match &committer {
        Some(committer) => committer.create_table_if_absent(versions_contract).await?,
        None => false,
    };
    let mut opened = open(&catalog, kind, rehearsal).await?;
    opened.editions.extend(collected_days(&opened.pins)?);
    Ok(Plan {
        rehearsal,
        catalog,
        committer,
        created,
        opened,
    })
}

/// The day each input of `pins` that follows a list was last collected: the list has no edition, and says what was so
/// on the day it was read.
fn collected_days(
    pins: &BTreeMap<String, i64>,
) -> anyhow::Result<BTreeMap<String, chrono::NaiveDate>> {
    let mut listed = dataset_folders::listed_tables()?;
    listed.retain(|table| pins.contains_key(*table));
    if listed.is_empty() {
        return Ok(BTreeMap::new());
    }
    let duck = DuckDbParquetStage::open_reading_lakehouse(
        &std::env::temp_dir(),
        &LakehouseRead::from_env()?,
    )?;
    let mut days = BTreeMap::new();
    for table in listed {
        let pin = SnapshotPin::unkept(
            pins[table],
            "the run stops, as its own read of the pin would",
        );
        if let Some(day) = collected_day(duck.connection(), &table_at(table, pin)?)? {
            days.insert(table.to_owned(), day);
        }
    }
    Ok(days)
}

/// [`Opened`] of `kind`'s run.
///
/// # Errors
/// The catalog's failure, a versions table that does not exist, and a lane the contract does not name.
pub(super) async fn open(
    catalog: &IcebergRestCatalog,
    kind: &KindBuild,
    rehearsal: bool,
) -> anyhow::Result<Opened> {
    let table = foundation_publisher_core::lakehouse_catalog::contract_table(kind.table)?;
    // A rehearsal of a table that does not exist yet rehearses its first build.
    let history = catalog.load_main_snapshot_history(table).await?;
    ensure!(
        rehearsal || history.is_some(),
        "{table} does not exist after its creation"
    );
    let history = history.unwrap_or_default();
    let base = versions::base(&history)?;
    let head = history.first().map(|snapshot| snapshot.snapshot_id);
    let served_table = match kind.lane {
        Serves::ByPnuLane(name) => by_pnu_serving_manifest_publish::gold_table(
            ByPnuLane::named(name)?
                .with_context(|| format!("the contract names no {name} lane"))?,
        ),
        Serves::Table(served) => {
            foundation_publisher_core::lakehouse_catalog::contract_table(served)?
        }
    };
    // A rehearsal builds its candidate from the inputs' heads, never as a shadow.
    let versions::Planned { mut pins, shadow } = versions::planned_inputs(
        catalog,
        table.as_str(),
        if rehearsal {
            table.as_str()
        } else {
            served_table.as_str()
        },
        &kind.inputs()?,
    )
    .await?;
    let edition = if kind.sido_stage()?.is_some() {
        // Once the lane is no shadow, the inputs its rebuild contract entry names in `pins_from` are
        // read at the snapshots the host Gold's build read (a unit's price lies under the
        // PNU the building Gold places the unit at); a shadow reads its replaced build's pins.
        if shadow.is_none() {
            pins.extend(host_pins(catalog, kind.replaced).await?);
        }
        edition_of(catalog, shadow.as_ref()).await?
    } else {
        String::new()
    };
    let currents = versions::current_pins(catalog, &pins).await?;
    let editions = pinned_editions(catalog, &pins).await?;
    Ok(Opened {
        history,
        base,
        head,
        pins,
        edition,
        shadow,
        currents,
        editions,
    })
}

/// The ranges of `parts` (시군구), as a predicate on `column` of literals a scan can skip by.
///
/// # Errors
/// Refuses a part that is not five digits, and no part at all.
pub(crate) fn part_ranges(column: &str, parts: &[String]) -> anyhow::Result<String> {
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
                format!("({column} >= '{part}')")
            } else {
                format!("({column} >= '{part}' AND {column} < '{:05}')", number + 1)
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(ranges.join(" OR "))
}

/// The range of one 시도 on `column`, a predicate that skips the files outside it.
pub(crate) fn sido_range(column: &str, sido: &str) -> anyhow::Result<String> {
    foundation_shared_kernel::pnu::sido_range(column, sido)
        .with_context(|| format!("the 시도 {sido:?} is not two digits"))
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
