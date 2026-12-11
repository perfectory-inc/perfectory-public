//! `build-unit-official-price-versions`: each price vintage's unit prices, composed by `DuckDB`
//! inside the publisher and compared into `silver.unit_official_price` (root ADR-0317 §5.3 and its
//! 2026-12-10 addendum, ADR-0564 §6).
//!
//! The vintages are the ones the price table's commits record (its lane appends a vintage as its
//! changed keys, root ADR-0311 2026-12-10). Those newer than the newest this table records are
//! composed oldest first, one commit each, so the table replays the history the prices hold and a
//! held table takes the vintage after (append-only). Each is composed as the Spark join composed
//! it (`unit_official_price_stage`): the prices and the exclusive units as they stood at the
//! vintage (root ADR-0317 §3), at the heads this run read. The composition is the nation's and the
//! compare writes only the keys whose row changed and a removal marker per vanished key (the
//! common compare append of every Silver lane, `append_release`, root ADR-0599).
//!
//! A vintage waits until the exclusive units hold a release of its month or a later one: composed
//! before its units arrived it would keep the older units for good, since a composed vintage is
//! never composed again. A vintage older than every release of the units cannot be composed as it
//! stood and is passed over, named in the summary.
//!
//! It replaced the Spark join (`unit_official_price.py`) and the one-time migration
//! (`vintage_versions.py`) when the table moved to Lakekeeper (root ADR-0635 addendum).

use std::{collections::BTreeSet, path::Path, time::Instant};

use anyhow::Context;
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

/// The head `table` is read at, or `None` while it holds no snapshot.
async fn head(catalog: &IcebergRestCatalog, table: &str) -> anyhow::Result<Option<i64>> {
    Ok(catalog
        .load_main_snapshot_history(table)
        .await?
        .and_then(|history| history.first().map(|snapshot| snapshot.snapshot_id)))
}

/// The editions `table`'s commits record (none while it does not exist).
async fn editions(catalog: &IcebergRestCatalog, table: &str) -> anyhow::Result<BTreeSet<String>> {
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

/// Composes each vintage the prices hold beyond the table's newest and compares it in.
pub(crate) async fn run() -> anyhow::Result<()> {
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
        return waiting(missing);
    };
    let plan = plan(
        &editions(&catalog, PRICE_TABLE).await?,
        &editions(&catalog, EXCLUSIVE_TABLE).await?,
        &editions(&catalog, TABLE).await?,
    );
    if plan.compose.is_empty() && plan.waiting.is_some() {
        return waiting(EXCLUSIVE_TABLE);
    }
    let content: Vec<String> = CONTENT.iter().map(|&column| column.to_owned()).collect();
    let target = CompareTarget {
        table: TABLE,
        content: &content,
        bucket_prefix_length: BUCKET_PREFIX_LENGTH,
        release_buckets_only: false,
        geometry_tolerance: None,
        root: work.join("compare"),
    };
    let mut appended: Vec<ReleaseAppend> = Vec::new();
    for vintage in &plan.compose {
        let pins = BatchPins {
            price,
            exclusive,
            vintage: vintage.clone(),
        };
        let batch = pins.batch();
        let compose_dir = work.join("compose");
        let part = compose_part(&work, &pins, &compose_dir)?;
        let objects = [vintage_object(vintage)];
        let parts = [part];
        let report = append_release(
            &target,
            &catalog,
            &CompareRelease {
                identity: &batch,
                objects: &objects,
                handoffs: &parts,
                expected_rows: None,
                work_store: None,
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
            "job": JOB, "engine": "duckdb", "table": TABLE, "code_version": stage::code_version(),
            "outcome": if committed { "committed" } else { "unchanged" },
            "pins": {PRICE_TABLE: price, EXCLUSIVE_TABLE: exclusive},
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

    use super::{plan, vintage_object, Plan};

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|&item| item.to_owned()).collect()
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
