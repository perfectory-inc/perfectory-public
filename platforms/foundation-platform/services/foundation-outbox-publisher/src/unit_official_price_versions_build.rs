//! `build-unit-official-price-versions`: each price vintage's unit prices, composed by `DuckDB`
//! inside the publisher and compared into `silver.unit_official_price`.
//!
//! The vintages are the ones the price table's commits record (its lane appends a vintage as its
//! changed keys). Those newer than the newest this table records are
//! composed oldest first, one commit each, so the table replays the history the prices hold and a
//! held table takes the vintage after (append-only). Each is composed as the Spark join composed
//! it (`unit_official_price_stage`): the prices and the exclusive units as they stood at the
//! vintage, at the heads this run read. The composition is the nation's and the
//! compare writes only the keys whose row changed and a removal marker per vanished key (the
//! common compare append of every Silver lane, `append_release`).
//!
//! A vintage waits until the exclusive units hold a release of its month or a later one: composed
//! before its units arrived it would keep the older units for good, since a composed vintage is
//! never composed again. A vintage older than every release of the units cannot be composed as it
//! stood and is passed over, named in the summary.
//!
//! It replaced the Spark join (`unit_official_price.py`) and the one-time migration
//! (`vintage_versions.py`) when the table moved to Lakekeeper.
//!
//! Each vintage is built by a child of this process ([`ONE_VINTAGE_ENV`]): a vintage's `DuckDB` takes
//! most of the task's memory, and what one vintage held was not the next one's to take while the
//! process kept it (W121g 2026-12-11: the second vintage of a run opened with 135 MiB, then 726 MiB,
//! of a 16 GB task, and failed). The parent composes nothing; it sums the children's vintages.

use std::{collections::BTreeSet, path::Path, time::Instant};

use anyhow::Context;
use foundation_publisher_core::{code_change, lakehouse_data_commit::Said, pipes};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{sql_path, DuckDbParquetStage, LakehouseRead},
    remote_lakehouse_job::{append_release, CompareRelease, CompareTarget, ReleaseAppend},
    unit_official_price_stage::{
        self as stage, BatchPins, CONTENT, EXCLUSIVE_TABLE, PRICE_TABLE, TABLE,
    },
};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use crate::{gold_versions_support::write_summary, kind_versions_build::SUMMARY_ENV};
use foundation_shared_kernel::settings;

const JOB: &str = "build-unit-official-price-versions";
/// Set in each child [`run`] starts: it builds the oldest vintage owed, at most one, and ends.
const ONE_VINTAGE_ENV: &str = "FOUNDATION_PLATFORM_UNIT_OFFICIAL_PRICE_ONE_VINTAGE";
/// A compare bucket is the keys of one two-character prefix of the management key (as the units').
const BUCKET_PREFIX_LENGTH: u32 = 2;

/// What one run decided for each vintage the prices hold beyond this table's newest.
#[derive(Debug, Default, PartialEq, Eq)]
struct Plan {
    /// Composed now, oldest first.
    compose: Vec<String>,
    /// Older than every release of the units: never composable as they stood.
    without_units: Vec<String>,
    /// The oldest vintage whose month the units do not hold yet; it and every later one wait.
    waiting: Option<String>,
}

/// The vintages a run composes: those of `prices` newer than the newest `held`, oldest first, each
/// with a release of the units (`units`) at or after its month; a vintage the units have no release
/// at or before is passed over.
fn plan(prices: &BTreeSet<String>, units: &BTreeSet<String>, held: &BTreeSet<String>) -> Plan {
    let newest_held = held.iter().next_back();
    let mut plan = Plan::default();
    for vintage in prices
        .iter()
        .filter(|vintage| newest_held.is_none_or(|held| *vintage > held))
    {
        if units.range(vintage.clone()..).next().is_none() {
            plan.waiting = Some(vintage.clone());
            break;
        }
        if units.range(..=vintage.clone()).next().is_none() {
            plan.without_units.push(vintage.clone());
            continue;
        }
        plan.compose.push(vintage.clone());
    }
    plan
}

/// The vintages a run takes as held: `held`, the table's, less its newest when a new code version
/// (`rebuild`) owes it again (`recorded`, the objects `main` records, lacks it under that version).
/// Only the newest is composed again: an older edition is history, and a release older than a held
/// edition is refused (versions are appended in edition order), so the new code rebuilds the
/// newest and every vintage after it.
fn held_under(
    mut held: BTreeSet<String>,
    recorded: &BTreeSet<String>,
    rebuild: Option<&str>,
) -> BTreeSet<String> {
    if let Some(newest) = held.last().cloned() {
        let object = vintage_object(&newest);
        if rebuild.is_some()
            && code_change::owed(recorded, std::iter::once(object.as_str()), rebuild)
        {
            held.remove(&newest);
        }
    }
    held
}

/// The snapshot `table` is read at (`IcebergRestCatalog::load_input_pin`: a compaction moves
/// none), or `None` while it holds no snapshot.
async fn head(
    catalog: &IcebergRestCatalog,
    table: lakehouse_domain::TableName,
) -> anyhow::Result<Option<i64>> {
    Ok(catalog.load_input_pin(table).await?.flatten())
}

/// The editions `table`'s commits record (none while it does not exist).
async fn editions(
    catalog: &IcebergRestCatalog,
    table: lakehouse_domain::TableName,
) -> anyhow::Result<BTreeSet<String>> {
    Ok(catalog
        .load_recorded_editions(table)
        .await?
        .unwrap_or_default())
}

/// What `main` records for a composed vintage: one object per vintage, so a retry of a vintage whose
/// commit landed finds it appended, whatever heads the retry read.
fn vintage_object(vintage: &str) -> String {
    format!("unit-official-price/vintage/{vintage}")
}

/// Composes `pins`' vintage for the nation into `directory` as one Parquet part; returns its path.
fn compose_part(work: &Path, pins: &BatchPins, directory: &Path) -> anyhow::Result<String> {
    std::fs::create_dir_all(directory)
        .with_context(|| format!("cannot create {}", directory.display()))?;
    let part = directory.join("part.parquet");
    let duck = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let connection = duck.connection();
    stage::load(connection, pins)?;
    let composed = stage::compose(connection, pins, None)?;
    // The compare stamps the commit's instant on every row; the part only has to carry the column.
    connection
        .execute_batch(&format!(
            "COPY (SELECT *, CAST(now() AS TIMESTAMP) AS ingested_at_utc FROM unit_prices) TO '{}' \
             (FORMAT parquet, COMPRESSION zstd)",
            sql_path(&part)?
        ))
        .with_context(|| format!("DuckDB failed to write the composition of {}", pins.batch()))?;
    println!(
        "{JOB} {TABLE}: vintage {} composed at price@{} exclusive@{}: {} rows of {} units",
        pins.vintage, pins.price, pins.exclusive, composed.rows, composed.units
    );
    part.to_str()
        .map(str::to_owned)
        .context("the part's path is not UTF-8")
}

/// Composes each vintage the prices hold beyond the table's newest and compares it in, each in a
/// child of this process; in a child ([`ONE_VINTAGE_ENV`]), the oldest vintage owed alone.
pub(crate) async fn run() -> anyhow::Result<()> {
    if settings::one(ONE_VINTAGE_ENV)?.is_some() {
        return build(true).await;
    }
    let started = Instant::now();
    let summary_path = settings::required(SUMMARY_ENV)?;
    let mut vintages: Vec<Value> = Vec::new();
    let mut turn = 0_u32;
    let last = loop {
        let child_summary = format!("{summary_path}.vintage-{turn}");
        let mut child = std::process::Command::new(
            std::env::current_exe().context("cannot locate the running publisher")?,
        );
        child
            .arg(JOB)
            .env(ONE_VINTAGE_ENV, "1")
            .env(SUMMARY_ENV, &child_summary);
        let gates = pipes::child_of_the_run(&mut child);
        let status = child
            .status()
            .with_context(|| format!("{JOB}: cannot start the child of turn {turn}"))?;
        // Taken before the exit code is read, so a refused vintage still hands over its verdict.
        let taken = gates
            .take()
            .with_context(|| format!("{JOB}: cannot take the acceptance gates turn {turn} judged"));
        anyhow::ensure!(
            status.success(),
            "{JOB}: the child of turn {turn} failed ({status})"
        );
        taken?;
        let summary: Value = serde_json::from_slice(
            &std::fs::read(&child_summary)
                .with_context(|| format!("{JOB}: the child of turn {turn} wrote no summary"))?,
        )?;
        std::fs::remove_file(&child_summary)
            .with_context(|| format!("cannot remove {child_summary}"))?;
        let built = summary["vintages"].as_array().cloned().unwrap_or_default();
        let more = summary["owed"].as_u64().unwrap_or(0) > 1;
        let done = built.is_empty() || !more;
        vintages.extend(built);
        turn += 1;
        if done {
            break summary;
        }
    };
    if vintages.is_empty() {
        return write_summary(&summary_path, &last);
    }
    let committed = vintages
        .iter()
        .any(|report| report["outcome"] == "appended");
    let total = |field: &str| {
        vintages
            .iter()
            .filter_map(|report| report[field].as_u64())
            .sum::<u64>()
    };
    write_summary(
        &summary_path,
        &json!({
            "job": JOB, "engine": "duckdb", "table": TABLE, "code_version": crate::gold_versions_commit::code_version()?,
            "outcome": if committed { "committed" } else { "unchanged" },
            "pins": last["pins"], "vintages": vintages, "children": turn,
            "without_units": last["without_units"], "waiting": last["waiting"],
            "diff": {"changed": total("changed_key_rows"), "removed": total("removed_keys")},
            "seconds": started.elapsed().as_secs_f64(),
        }),
    )
}

/// One run's vintages, oldest first: every one owed, or the oldest alone (`one`, a child of [`run`]).
async fn build(one: bool) -> anyhow::Result<()> {
    let started = Instant::now();
    let summary_path = settings::required(SUMMARY_ENV)?;
    let work = Path::new(&summary_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .to_path_buf();
    // Opened with the lane's client (`catalog_from_env`): on Lakekeeper the token configuration alone
    // asks with no identity and is refused (401).
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let waiting = |input: &str| -> anyhow::Result<()> {
        write_summary(
            &summary_path,
            &json!({"job": JOB, "engine": "duckdb", "table": TABLE, "outcome": "waiting",
                    "waiting_for": input, "seconds": started.elapsed().as_secs_f64()}),
        )
    };
    let (Some(price), Some(exclusive)) = (
        head(&catalog, PRICE_TABLE).await?,
        head(&catalog, EXCLUSIVE_TABLE).await?,
    ) else {
        let missing = if head(&catalog, PRICE_TABLE).await?.is_none() {
            PRICE_TABLE
        } else {
            EXCLUSIVE_TABLE
        };
        return waiting(missing.as_str());
    };
    let rebuild = code_change::rebuild()?;
    let recorded = catalog
        .load_ingested_batch_objects(TABLE)
        .await?
        .unwrap_or_default();
    let plan = plan(
        &editions(&catalog, PRICE_TABLE).await?,
        &editions(&catalog, EXCLUSIVE_TABLE).await?,
        &held_under(
            editions(&catalog, TABLE).await?,
            &recorded,
            rebuild.as_deref(),
        ),
    );
    if plan.compose.is_empty() && plan.waiting.is_some() {
        return waiting(EXCLUSIVE_TABLE.as_str());
    }
    let owed = plan.compose.len();
    let compose = if one {
        &plan.compose[..owed.min(1)]
    } else {
        &plan.compose[..]
    };
    let content: Vec<String> = CONTENT.iter().map(|&column| column.to_owned()).collect();
    let target = CompareTarget {
        table: TABLE,
        content: &content,
        bucket_prefix_length: BUCKET_PREFIX_LENGTH,
        release_buckets_only: false,
        release_scope: None,
        geometry_tolerance: None,
        root: work.join("compare"),
    };
    let mut appended: Vec<ReleaseAppend> = Vec::new();
    for vintage in compose {
        let pins = BatchPins {
            price,
            exclusive,
            vintage: vintage.clone(),
        };
        let batch = pins.batch();
        let compose_dir = work.join("compose");
        let part = compose_part(&work, &pins, &compose_dir)?;
        let objects = [code_change::recorded_as(
            &vintage_object(vintage),
            rebuild.as_deref(),
        )];
        let parts = [part];
        let report = append_release(
            &target,
            &catalog,
            &CompareRelease {
                identity: &batch,
                objects: &objects,
                received: &[],
                handoffs: &parts,
                expected_rows: None,
                work_store: None,
                said: &Said::default(),
                rebuild: rebuild.as_deref(),
                changes: false,
                named_by: &[],
                laid_on: None,
                past: false,
            },
        )
        .await?;
        std::fs::remove_dir_all(&compose_dir)
            .with_context(|| format!("cannot remove {}", compose_dir.display()))?;
        println!("{JOB} {TABLE}: {}", serde_json::to_string(&report)?);
        appended.push(report);
    }
    let committed = appended.iter().any(|report| report.outcome == "appended");
    let total = |field: fn(&ReleaseAppend) -> u64| appended.iter().map(field).sum::<u64>();
    write_summary(
        &summary_path,
        &json!({
            "job": JOB, "engine": "duckdb", "table": TABLE, "code_version": crate::gold_versions_commit::code_version()?,
            "outcome": if committed { "committed" } else { "unchanged" },
            "pins": {PRICE_TABLE: price, EXCLUSIVE_TABLE: exclusive}, "owed": owed,
            "vintages": appended.iter().map(|report| json!(report)).collect::<Vec<Value>>(),
            "without_units": plan.without_units, "waiting": plan.waiting,
            "diff": {"changed": total(|report| report.changed_key_rows),
                     "removed": total(|report| report.removed_keys)},
            "seconds": started.elapsed().as_secs_f64(),
        }),
    )
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use foundation_publisher_core::code_change;

    use super::{held_under, plan, vintage_object, Plan};

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|&item| item.to_owned()).collect()
    }

    #[test]
    fn a_new_code_version_composes_the_newest_held_vintage_again_once() {
        let held = set(&["2024", "2025"]);
        let plain = BTreeSet::from([vintage_object("2024"), vintage_object("2025")]);
        assert_eq!(held_under(held.clone(), &plain, None), held, "no new code");
        assert_eq!(held_under(held.clone(), &plain, Some("v2")), set(&["2024"]));
        let rebuilt = BTreeSet::from([code_change::recorded_as(
            &vintage_object("2025"),
            Some("v2"),
        )]);
        assert_eq!(
            held_under(held.clone(), &rebuilt, Some("v2")),
            held,
            "rebuilt under it"
        );
        assert_eq!(
            held_under(BTreeSet::new(), &plain, Some("v2")),
            BTreeSet::new()
        );
    }

    #[test]
    fn an_empty_table_composes_every_vintage_oldest_first() {
        let prices = set(&["209906", "209907", "209908"]);
        let units = set(&["209906", "209907", "209908"]);
        assert_eq!(
            plan(&prices, &units, &set(&[])),
            Plan {
                compose: vec!["209906".into(), "209907".into(), "209908".into()],
                ..Plan::default()
            }
        );
    }

    #[test]
    fn a_held_table_takes_only_the_vintages_after_its_newest() {
        let prices = set(&["209906", "209907", "209908"]);
        let units = set(&["209906", "209907", "209908"]);
        assert_eq!(
            plan(&prices, &units, &set(&["209906", "209907"])).compose,
            vec!["209908".to_owned()]
        );
        assert_eq!(plan(&prices, &units, &set(&["209908"])), Plan::default());
    }

    #[test]
    fn a_vintage_waits_for_the_units_of_its_month_and_every_later_one_with_it() {
        let prices = set(&["209906", "209907", "209908"]);
        let units = set(&["209906"]);
        assert_eq!(
            plan(&prices, &units, &set(&[])),
            Plan {
                compose: vec!["209906".into()],
                waiting: Some("209907".into()),
                ..Plan::default()
            }
        );
        // A later release of the units serves an earlier vintage, read as of it.
        let units = set(&["209906", "209908"]);
        assert_eq!(
            plan(&prices, &units, &set(&[])).compose,
            vec!["209906".to_owned(), "209907".into(), "209908".into()]
        );
    }

    #[test]
    fn a_vintage_older_than_every_release_of_the_units_is_passed_over() {
        let prices = set(&["209905", "209906"]);
        let units = set(&["209906"]);
        assert_eq!(
            plan(&prices, &units, &set(&[])),
            Plan {
                compose: vec!["209906".into()],
                without_units: vec!["209905".into()],
                waiting: None,
            }
        );
    }

    #[test]
    fn a_vintage_is_recorded_once_whatever_heads_composed_it() {
        assert_eq!(
            vintage_object("209906"),
            "unit-official-price/vintage/209906"
        );
    }
}
