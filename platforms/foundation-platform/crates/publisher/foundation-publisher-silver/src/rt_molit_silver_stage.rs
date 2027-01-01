//! The 국토교통부 실거래가 Silver load, in `DuckDB` inside the publisher.
//!
//! It reads the data.go.kr RTMS API Bronze only (`datagokr__<kind>`, one object of raw pages per kind and 계약
//! 달, nationwide and whole, owner: the rt.molit bulk exports stay in Bronze and
//! leave the Silver plan):
//!
//! - `api_pages` reads every item of every page into one record, its fields named by the export's headers
//!   through the RTMS contract's `silver.fields`, and `names.sql` gives every row its name: the sha256 of its
//!   fields less the row number and the columns filled in after the fact, plus its rank among rows of the same
//!   name. An item that is not a row of this month is rejected with its Bronze reference;
//! - `lots.sql` reads each row's 법정동 from its full address and the source PNU of an unmasked lot;
//!   `real_transaction_placement_stage`'s `resolve.sql` (the one place-identity resolver's rules)
//!   carries it to the current parcel of the served edition;
//! - the month is compared with its own current rows (`silver_changes::removal_changes_within`): a
//!   new or changed name is appended, a current name the object no longer holds gets a removal
//!   marker. A cancellation is a changed row, never a removal.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anyhow::{bail, ensure, Context};
use foundation_publisher_core::{acceptance_gates, lakehouse_data_commit::Cells, pipes};
use lakehouse_domain::LakehouseTableContract;
use serde_json::{json, Value};

use crate::duckdb_parquet_stage::{
    create_contract_table, table_at, with_contract_columns, DuckDbParquetStage,
};

mod api_pages;
use crate::place_identity_stage::{CODE_CURRENT_TABLE, DONG_NAME_TABLE, PARCEL_TABLE};
use crate::real_transaction_placement_stage as placement;
use crate::silver_changes;
pub use api_pages::{ApiFieldMap, API_SOURCE_PREFIX};

/// The table the load appends to.
pub const TABLE: lakehouse_domain::TableName = lakehouse_domain::SILVER_REAL_TRANSACTION.table_name;
/// The lines an export carried that are not loaded, each with its Bronze reference.
pub const REJECTED_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_REAL_TRANSACTION_REJECTED.table_name;
use crate::silver_load_plan::PLAN_SCHEMA;
/// The source contract both the collector and this load read.
pub const SOURCE_CONTRACT: &str =
    include_str!("../../../../datasets/sources/rt-molit/rt-molit-real-transaction.contract.json");
const LOTS_SQL: &str = include_str!("rt_molit_silver_stage/lots.sql");
const COLUMNS_SQL: &str = include_str!("rt_molit_silver_stage/columns.sql");
const NAMES_SQL: &str = include_str!("rt_molit_silver_stage/names.sql");
const RESOLVE_SQL: &str = include_str!("rt_molit_silver_stage/resolve.sql");
/// The acceptance gate the link bound is: its minimum sample of unmasked lots, with its reason, is the
/// gate's in `acceptance-gates.contract.json`, which the Python load reads too.
pub const LINK_GATE: &str = "real_transaction_unmasked_lot_link";
/// The reasons a row names no lot, so it is not a lot the link bound counts.
pub const NOT_A_LOT: [&str; 4] = ["jibun_masked", "no_jibun", "block_lot", "provisional_lot"];

/// `rt-molit-real-transaction.contract.json`, as far as the load reads it.
#[derive(Debug)]
pub struct RtMolitSource {
    /// The row number column: never identity.
    pub row_number_column: String,
    /// The columns filled in after the contract: a change in them is a new version of the same row.
    pub mutable_columns: Vec<String>,
    /// The datasets the collector lands.
    pub datasets: BTreeSet<String>,
    /// The share of an export's lines above which it is quarantined whole.
    pub max_rejected_share: f64,
    /// The share of unmasked lots without a current parcel above which a load fails after loading.
    pub max_unmasked_unresolved_share: f64,
    /// A dataset's own bound, where the contract measured one.
    pub max_unmasked_unresolved_share_by_dataset: BTreeMap<String, f64>,
    /// After this many seconds a run starts no further object.
    pub run_time_budget_seconds: f64,
    /// How the RTMS API's items take the export's headers (`data-go-kr-rtms.contract.json` `silver`).
    pub api_fields: ApiFieldMap,
}

impl RtMolitSource {
    /// The contract compiled into the binary.
    ///
    /// # Errors
    /// Returns an error when it is not JSON or misses a field the load reads.
    pub fn compiled() -> anyhow::Result<Self> {
        let contract: Value = serde_json::from_str(SOURCE_CONTRACT)
            .context("rt-molit-real-transaction.contract.json is not JSON")?;
        let text = |section: &str, name: &str| -> anyhow::Result<String> {
            Ok(contract[section][name]
                .as_str()
                .with_context(|| format!("the 실거래 contract has no {section}.{name}"))?
                .to_owned())
        };
        let number = |name: &str| -> anyhow::Result<f64> {
            contract["silver_load"][name]
                .as_f64()
                .with_context(|| format!("the 실거래 contract has no silver_load.{name}"))
        };
        let by_dataset = contract["silver_load"]["max_unmasked_unresolved_share_by_dataset"]
            .as_object()
            .map(|bounds| {
                bounds
                    .iter()
                    .filter_map(|(dataset, bound)| Some((dataset.clone(), bound.as_f64()?)))
                    .collect()
            })
            .unwrap_or_default();
        Ok(Self {
            row_number_column: text("csv", "row_number_column")?,
            mutable_columns: contract["csv"]["mutable_columns"]
                .as_array()
                .context("the 실거래 contract has no csv.mutable_columns")?
                .iter()
                .filter_map(|name| name.as_str().map(str::to_owned))
                .collect(),
            datasets: contract["datasets"]
                .as_object()
                .context("the 실거래 contract has no datasets")?
                .keys()
                .cloned()
                .collect(),
            max_rejected_share: number("max_rejected_share")?,
            max_unmasked_unresolved_share: number("max_unmasked_unresolved_share")?,
            max_unmasked_unresolved_share_by_dataset: by_dataset,
            run_time_budget_seconds: number("run_time_budget_seconds")?,
            api_fields: ApiFieldMap::compiled()?,
        })
    }

    /// The Bronze source slugs the load plans: the RTMS API's object of each dataset.
    #[must_use]
    pub fn source_slugs(&self) -> Vec<String> {
        self.datasets
            .iter()
            .map(|dataset| format!("{API_SOURCE_PREFIX}{dataset}"))
            .collect()
    }

    /// The dataset's own link bound when the contract measured one, else the load's.
    #[must_use]
    pub fn link_bound(&self, dataset: &str) -> f64 {
        self.max_unmasked_unresolved_share_by_dataset
            .get(dataset)
            .copied()
            .unwrap_or(self.max_unmasked_unresolved_share)
    }
}

/// One Bronze object a plan owes: a dataset's export of one 계약 달.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlannedObject {
    /// The Bronze object key.
    pub object_key: String,
    /// What the tables record of it.
    pub landing: String,
    /// The dataset (`real_transaction_land_trade`).
    pub dataset: String,
    /// The 계약 달, `YYYYMM`.
    pub month: String,
    /// The object's landing time as `YYYYMMDDTHHMMSSZ`: the edition of a content-qualified export.
    pub source_snapshot_id: String,
    /// Where the plan downloaded it.
    pub path: PathBuf,
}

/// The 계약 달 (`YYYYMM`) an API object's key names (`…-YYYYMM--sha256-…`, the RTMS lane's keys).
fn api_month_of(object_key: &str) -> anyhow::Result<String> {
    let leaf = object_key.rsplit('/').next().unwrap_or(object_key);
    let (head, _) = leaf
        .split_once("--sha256-")
        .with_context(|| format!("{object_key} is not a content-addressed RTMS object"))?;
    let month = head.rsplit('-').next().unwrap_or_default();
    ensure!(
        month.len() == 6 && month.bytes().all(|byte| byte.is_ascii_digit()),
        "{object_key} names no month (…-YYYYMM--sha256-…)"
    );
    Ok(month.to_owned())
}

/// The objects of the plans in `plan_dirs`, oldest landing first.
///
/// # Errors
/// Refuses another plan format, a plan of another table, a source this load does not read, an
/// object without its landing time or month, and a local path that leaves the plan directory.
pub fn planned_objects(
    plan_dirs: &[PathBuf],
    source: &RtMolitSource,
) -> anyhow::Result<Vec<PlannedObject>> {
    let mut objects = Vec::new();
    for plan_dir in plan_dirs {
        let plan: Value = serde_json::from_slice(
            &std::fs::read(plan_dir.join("plan.json"))
                .with_context(|| format!("cannot read the plan in {}", plan_dir.display()))?,
        )?;
        ensure!(
            plan["schema_version"] == PLAN_SCHEMA,
            "{}: not a {PLAN_SCHEMA} plan",
            plan_dir.display()
        );
        ensure!(
            plan["table"].is_null() || plan["table"] == TABLE.as_str(),
            "{}: {} is not the table this load writes",
            plan_dir.display(),
            plan["table"]
        );
        for entry in plan["objects"]
            .as_array()
            .context("the plan lists no objects")?
        {
            let key = entry["object_key"]
                .as_str()
                .context("a planned object has no key")?;
            let slug = entry["source_slug"].as_str().unwrap_or_default();
            // The RTMS API objects only; the bulk exports stay in Bronze.
            let dataset = slug
                .strip_prefix(API_SOURCE_PREFIX)
                .filter(|dataset| source.api_fields.kinds().contains(dataset))
                .with_context(|| format!("{key}: {slug} is not a 실거래 source this load reads"))?;
            // When the export landed: its ledger row's creation (a key that names
            // its bytes names no run).
            let landed = crate::silver_load_plan::landed_at(entry)?;
            let local = entry["local_path"]
                .as_str()
                .context("a planned object has no local path")?;
            ensure!(
                !local.starts_with('/') && !local.split('/').any(|part| part == ".."),
                "{key}: the local path {local:?} leaves the plan directory"
            );
            let landing = entry["landing"]
                .as_str()
                .with_context(|| format!("{key}: the plan names no landing"))?;
            objects.push(PlannedObject {
                object_key: key.to_owned(),
                landing: landing.to_owned(),
                dataset: dataset.to_owned(),
                month: api_month_of(key)?,
                source_snapshot_id: landed.format("%Y%m%dT%H%M%SZ").to_string(),
                path: plan_dir.join(local),
            });
        }
    }
    objects.sort_by(|a, b| {
        (&a.source_snapshot_id, &a.object_key).cmp(&(&b.source_snapshot_id, &b.object_key))
    });
    Ok(objects)
}

/// Why an export is quarantined whole, or `None` when its accepted rows load.
///
/// Refused outright, or more of its lines rejected than the contract allows: a mixed export, where
/// what passed the line checks is not trusted either; the collector asks the month again.
#[must_use]
pub fn quarantine_reason(
    rows: u64,
    rejected: u64,
    refused: bool,
    max_share: f64,
) -> Option<String> {
    if refused {
        return Some("export_refused".to_owned());
    }
    let share = rejected_share(rows, rejected);
    (share > max_share).then(|| {
        format!(
            "export_quarantined: {:.4}% of lines rejected",
            share * 100.0
        )
    })
}

/// The share of an export's lines that were rejected.
#[must_use]
#[allow(clippy::cast_precision_loss)] // line counts of one export, far under 2^52
pub const fn rejected_share(rows: u64, rejected: u64) -> f64 {
    if rows + rejected == 0 {
        0.0
    } else {
        rejected as f64 / (rows + rejected) as f64
    }
}

/// Whether too many unmasked lots of the export `object_key` found no current parcel.
///
/// It is judged only once the gate's `min_unmasked_lots` were read; a verdict read is reported as
/// [`TABLE`]'s check of the gate (`pipes::gate_verdict`).
///
/// # Errors
/// The acceptance-gate list declares no minimum for the gate.
#[allow(clippy::cast_precision_loss)] // lot counts of one export
pub fn link_bound_breached(
    object_key: &str,
    lots: u64,
    unresolved: u64,
    bound: f64,
) -> anyhow::Result<bool> {
    let fewest = acceptance_gates::argument(LINK_GATE, "min_unmasked_lots")?;
    if (lots as f64) < fewest {
        return Ok(false);
    }
    let share = unresolved as f64 / lots as f64;
    let breached = share > bound;
    pipes::gate_verdict(
        LINK_GATE,
        TABLE.as_str(),
        !breached,
        [
            ("export".to_owned(), json!(object_key)),
            ("unmasked_lots".to_owned(), json!(lots)),
            ("unresolved_lots".to_owned(), json!(unresolved)),
            ("unresolved_share".to_owned(), json!(share)),
            ("bound".to_owned(), json!(format!("<= {bound}"))),
        ],
    )?;
    Ok(breached)
}

fn plain(text: &str, what: &str) -> anyhow::Result<()> {
    ensure!(
        !text.contains('\'') && !text.contains('\\'),
        "{what} {text:?} holds a quote or a backslash"
    );
    Ok(())
}

fn table_name(prefix: &str, index: usize) -> String {
    format!("{prefix}_{index}")
}

fn sql_type(logical: &str) -> anyhow::Result<&'static str> {
    Ok(match logical {
        "string" => "VARCHAR",
        "int" => "INTEGER",
        "long" => "BIGINT",
        "double" => "DOUBLE",
        "boolean" => "BOOLEAN",
        "date" => "DATE",
        other => bail!("a 실거래 column of type {other} has no reader"),
    })
}

/// The columns `names.sql` fills: the contract's, less the ones placing and the load add.
fn parsed_columns(
    contract: &LakehouseTableContract,
) -> anyhow::Result<Vec<(&'static str, &'static str)>> {
    let removal = silver_changes::removal_column(contract);
    contract
        .columns
        .iter()
        .filter(|column| !ADDED_COLUMNS.contains(&column.name) && removal != Some(column.name))
        .map(|column| Ok((column.name, sql_type(column.logical_type)?)))
        .collect()
}

/// Columns the placement and the load write, not the export; the load writes the removal column too.
const ADDED_COLUMNS: [&str; 6] = [
    "legal_dong_code",
    "pnu",
    "place_identity_grade",
    "pnu_unresolved_reason",
    "source_snapshot_id",
    "ingested_at_utc",
];

/// The snapshots a run reads its placing inputs at (each its head when the run starts), and the
/// parcel edition the map serves.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Pins {
    /// `silver.legal_dong_code_current`.
    pub code_current: i64,
    /// `silver.legal_dong_code`.
    pub dong_names: i64,
    /// `silver.parcel_boundary`.
    pub parcels: i64,
    /// `silver.parcel_boundary.source_snapshot_id` of the served edition.
    pub served_snapshot_id: String,
}

/// Reads the codes' resolution and the newest 법정동 snapshot at `pins`, and builds
/// the tables the placement reads: `crosswalk`, `ambiguous`, `served_forms` and `address_codes`.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn load_reference(stage: &DuckDbParquetStage, pins: &Pins) -> anyhow::Result<()> {
    let connection = stage.connection();
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TABLE code_names AS
               SELECT region_cd, full_name, status FROM {names}
               WHERE snapshot_date = (SELECT max(snapshot_date) FROM {names});
             CREATE OR REPLACE TABLE code_current_read AS SELECT * FROM {current};",
            names = table_at(
                DONG_NAME_TABLE.as_str(),
                lakehouse_infrastructure::SnapshotPin::head(pins.dong_names)
            )?,
            current = table_at(
                CODE_CURRENT_TABLE.as_str(),
                lakehouse_infrastructure::SnapshotPin::head(pins.code_current)
            )?,
        ))
        .context("DuckDB failed to read the 법정동 code tables")?;
    reference_from_loaded(stage)
}

/// [`load_reference`] over `code_names` and `code_current_read` already on the stage.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn reference_from_loaded(stage: &DuckDbParquetStage) -> anyhow::Result<()> {
    let connection = stage.connection();
    let (remap, ambiguous) =
        placement::crosswalk_tables_from(connection, "code_names", "code_current_read")?;
    placement::address_code_table_from(connection, "code_names", &remap, &ambiguous)?;
    Ok(())
}

/// One export read into `rt_parsed_<index>` and `rt_rejected_lines_<index>`.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Read {
    /// The rows that passed the line checks.
    pub rows: u64,
    /// The lines not loaded.
    pub rejected: u64,
    /// Of those, the deals rejected for an address the code list does not hold
    /// (`api_pages::UNPLACED_REASONS`): not counted toward the export's quarantine.
    pub unplaced: u64,
    /// The header's columns no Silver column carries, sorted.
    pub unrepresented: Vec<String>,
}

/// `names.sql` for export `suffix` of `object`.
// `{i}` and the other names in braces are placeholders of the SQL text, not format arguments.
#[allow(clippy::literal_string_with_formatting_args)]
fn names_sql(
    object: &PlannedObject,
    source: &RtMolitSource,
    suffix: &str,
) -> anyhow::Result<String> {
    let list = |names: &[&str]| -> anyhow::Result<String> {
        for name in names {
            plain(name, "a contract column name")?;
        }
        Ok(format!(
            "[{}]",
            names
                .iter()
                .map(|name| format!("'{name}'"))
                .collect::<Vec<_>>()
                .join(", ")
        ))
    };
    let mutable: Vec<&str> = source.mutable_columns.iter().map(String::as_str).collect();
    let drop: Vec<&str> = std::iter::once(source.row_number_column.as_str())
        .chain(mutable.iter().copied())
        .collect();
    plain(&source.row_number_column, "the row number column")?;
    Ok(NAMES_SQL
        .replace("{drop}", &list(&drop)?)
        .replace("{mutable}", &list(&mutable)?)
        .replace("{row_number_column}", &source.row_number_column)
        .replace("{dataset}", &object.dataset)
        .replace("{month}", &object.month)
        .replace("{object_key}", &object.object_key)
        .replace("{i}", suffix))
}

/// What one export staged.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Staged {
    /// The rows that passed the line checks.
    pub rows: u64,
    /// Of them, cancelled deals.
    pub cancelled: u64,
    /// Of each column a number or a day is read into, the cells written and those that gave none.
    pub cells: BTreeMap<String, Cells>,
    /// The lines not loaded (with the quarantine marker, when the export is quarantined).
    pub rejected: u64,
    /// The reasons of the rejected lines, up to their first `:`.
    pub rejected_reasons: BTreeSet<String>,
    /// The header's columns no Silver column carries.
    pub unrepresented_fields: Vec<String>,
    /// Whether the export is not the provider's CSV for its month.
    pub refused: bool,
    /// Why nothing of the export loads, when so.
    pub quarantined: Option<String>,
}

/// Stages one planned object as `rt_deals_<index>` and `rt_rejected_<index>`.
///
/// The first holds its rows, each with the 법정동 its address names and the source PNU of its lot;
/// the second the lines not loaded, in the rejected table's columns. A refused object stages no row and one line 0
/// with its reason; a quarantined one stages no row and gains a marker line 0.
///
/// # Errors
/// Returns a `DuckDB` failure, an export that cannot be read, or a load identity that holds a quote.
#[allow(clippy::too_many_lines)]
// one export, staged table by table
// `{rows}` and `{out}` are placeholders of the SQL text, not format arguments.
#[allow(clippy::literal_string_with_formatting_args)]
pub fn stage_export(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    object: &PlannedObject,
    index: usize,
    load: (&RtMolitSource, i64),
) -> anyhow::Result<Staged> {
    let (source, ingested_at_epoch_seconds) = load;
    plain(&object.object_key, "the object key")?;
    plain(&object.dataset, "the dataset")?;
    plain(&object.month, "the month")?;
    plain(&object.source_snapshot_id, "the snapshot id")?;
    let connection = stage.connection();
    let read = api_pages::read_api_pages(connection, object, source, &source.api_fields, index)?;
    let columns = parsed_columns(contract)?;
    let rows_table = table_name("rt_rows", index);
    let lines = table_name("rt_rejected_lines", index);
    let (rows, unrepresented, refused) = match &read {
        Ok(read) => (read.rows, read.unrepresented.clone(), None),
        Err(reason) => (0, Vec::new(), Some(reason.clone())),
    };
    let (rejected_lines, unplaced) = read
        .as_ref()
        .map_or((0, 0), |read| (read.rejected, read.unplaced));
    // The share is of the export's lines; a deal whose address is not held is not a broken line.
    let quarantined = quarantine_reason(
        rows + unplaced,
        rejected_lines - unplaced,
        refused.is_some(),
        source.max_rejected_share,
    );
    let projection = columns
        .iter()
        .map(|(name, kind)| format!("CAST({name} AS {kind}) AS {name}"))
        .collect::<Vec<_>>()
        .join(", ");
    if refused.is_some() {
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {rows_table} ({});
             CREATE OR REPLACE TEMP TABLE {lines} (source_line_number INTEGER NOT NULL, raw_line VARCHAR, reason VARCHAR NOT NULL);",
            columns
                .iter()
                .map(|(name, kind)| format!("{name} {kind}"))
                .collect::<Vec<_>>()
                .join(", ")
        ))?;
    } else {
        // A quarantined export stages none of its rows.
        let keep = if quarantined.is_some() {
            "WHERE false"
        } else {
            ""
        };
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {rows_table} AS SELECT {projection} FROM rt_parsed_{index} {keep};"
        ))?;
    }
    {
        let mut appender = connection.appender(&lines)?;
        match (&refused, &quarantined) {
            (Some(reason), _) => {
                appender.append_row(duckdb::params![
                    0_i32,
                    "",
                    format!("export_refused: {reason}")
                ])?;
            }
            (None, Some(reason)) => appender.append_row(duckdb::params![0_i32, "", reason])?,
            (None, None) => {}
        }
        appender.flush()?;
    }
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {out} AS
               SELECT '{dataset}' AS dataset_slug, '{month}' AS deal_ym, '{object_key}' AS source_record_id,
                      source_line_number, raw_line, reason, '{snapshot}' AS source_snapshot_id,
                      to_timestamp({ingested_at_epoch_seconds}) AS ingested_at_utc
               FROM {lines};
             {lots}
             DROP TABLE {rows_table};",
            out = table_name("rt_rejected", index),
            dataset = object.dataset,
            month = object.month,
            object_key = object.object_key,
            snapshot = object.source_snapshot_id,
            lots = LOTS_SQL
                .replace("{rows}", &rows_table)
                .replace("{out}", &table_name("rt_deals", index)),
        ))
        .with_context(|| format!("DuckDB failed to stage {}", object.object_key))?;
    let (rejected, reasons): (i64, Option<String>) = connection.query_row(
        &format!(
            "SELECT count(*), string_agg(DISTINCT split_part(reason, ':', 1), '\n') FROM {}",
            table_name("rt_rejected", index)
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let cancelled: i64 = connection.query_row(
        &format!(
            "SELECT count(*) FILTER (WHERE cancelled) FROM {}",
            table_name("rt_deals", index)
        ),
        [],
        |row| row.get(0),
    )?;
    let cells = if quarantined.is_some() {
        BTreeMap::new()
    } else {
        read_cells(connection, &columns, index)?
    };
    drop_read_tables(connection, index)?;
    Ok(Staged {
        rows: if quarantined.is_some() { 0 } else { rows },
        cancelled: u64::try_from(cancelled)?,
        cells,
        rejected: u64::try_from(rejected)?,
        rejected_reasons: reasons
            .unwrap_or_default()
            .split('\n')
            .filter(|reason| !reason.is_empty())
            .map(str::to_owned)
            .collect(),
        unrepresented_fields: unrepresented,
        refused: refused.is_some(),
        quarantined,
    })
}

/// Of each of `columns` a number or a day is read into, the cells of export `index`'s rows written and those that
/// gave none, read as `names.sql` reads them.
fn read_cells(
    connection: &duckdb::Connection,
    columns: &[(&str, &str)],
    index: usize,
) -> anyhow::Result<BTreeMap<String, Cells>> {
    let read = columns
        .iter()
        .filter(|(_, kind)| !matches!(*kind, "VARCHAR" | "BOOLEAN"))
        .map(|(name, kind)| format!("('{name}', '{kind}')"))
        .collect::<Vec<_>>()
        .join(", ");
    let mut statement = connection.prepare(&format!(
        "SELECT r.name, count(m.value), count(m.value) FILTER (WHERE CASE r.kind WHEN 'DATE' THEN rt_day(m.value) IS NULL \
           WHEN 'DOUBLE' THEN rt_decimal(m.value) IS NULL ELSE rt_whole(m.value) IS NULL END) \
         FROM (VALUES {read}) r(name, kind) SEMI JOIN rt_csv_columns c ON c.target = r.name \
         LEFT JOIN (SELECT target, rt_text(value) AS value FROM rt_mapped_{index}) m ON m.target = r.name \
         GROUP BY r.name \
         UNION ALL SELECT 'deal_date', count(*), count(*) FILTER (WHERE deal_date IS NULL) FROM rt_days_{index}"
    ))?;
    let mut cells = BTreeMap::new();
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        cells.insert(
            row.get(0)?,
            Cells {
                written: u64::try_from(row.get::<_, i64>(1)?)?,
                unread: u64::try_from(row.get::<_, i64>(2)?)?,
            },
        );
    }
    Ok(cells)
}

/// Drops what the reader left for object `index`, once it is staged.
fn drop_read_tables(connection: &duckdb::Connection, index: usize) -> anyhow::Result<()> {
    for table in [
        "rt_cells",
        "rt_header",
        "rt_records",
        "rt_line_rejects",
        "rt_fields",
        "rt_month_rejects",
        "rt_rejected_lines",
        "rt_kept",
        "rt_named",
        "rt_mapped",
        "rt_days",
        "rt_parsed",
    ] {
        connection.execute_batch(&format!("DROP TABLE IF EXISTS {table}_{index};"))?;
    }
    Ok(())
}

/// How many PNUs the run asked the served edition about, and how many it holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParcelsRead {
    /// PNUs asked.
    pub asked: u64,
    /// Of them, served parcels.
    pub held: u64,
}

/// Reads, once a run, the served parcels the staged exports can ask about, as `parcels`.
///
/// The exports are `rt_deals_0..objects`; each source PNU is asked under its current code and
/// under the earlier forms of that code the served edition may still hold.
///
/// 2026-10-31: read again per object, the parcels were most of each object's 1-3 minutes and a run
/// of 60 objects outlived its unit's 40 minutes, every hour.
///
/// # Errors
/// Returns a `DuckDB` failure, or the served edition's snapshot id holds a quote.
pub fn read_parcels(
    stage: &DuckDbParquetStage,
    pins: &Pins,
    parcel_contract: &LakehouseTableContract,
    objects: usize,
) -> anyhow::Result<ParcelsRead> {
    read_parcels_from(
        stage,
        &table_at(
            PARCEL_TABLE.as_str(),
            lakehouse_infrastructure::SnapshotPin::head(pins.parcels),
        )?,
        &pins.served_snapshot_id,
        parcel_contract,
        objects,
    )
}

/// [`read_parcels`] over the parcel table reference it is given.
pub(crate) fn read_parcels_from(
    stage: &DuckDbParquetStage,
    parcels: &str,
    served_snapshot_id: &str,
    parcel_contract: &LakehouseTableContract,
    objects: usize,
) -> anyhow::Result<ParcelsRead> {
    plain(served_snapshot_id, "the served edition's snapshot id")?;
    let predicate = parcel_contract
        .current_row_predicate
        .context("silver.parcel_boundary names its current rows by a predicate")?;
    let sources = if objects == 0 {
        "SELECT NULL::VARCHAR AS pnu WHERE false".to_owned()
    } else {
        (0..objects)
            .map(|index| format!("SELECT pnu FROM {}", table_name("rt_deals", index)))
            .collect::<Vec<_>>()
            .join(" UNION ALL ")
    };
    let connection = stage.connection();
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE rt_asked AS
             WITH source AS (SELECT DISTINCT pnu FROM ({sources}) WHERE pnu IS NOT NULL)
             SELECT concat(coalesce(x.current_code, substr(s.pnu, 1, 10)), substr(s.pnu, 11, 9)) AS pnu
             FROM source s LEFT JOIN crosswalk x ON x.old_code = substr(s.pnu, 1, 10)
             UNION
             SELECT concat(f._form10, substr(s.pnu, 11, 9))
             FROM source s JOIN served_forms f ON f._code10 = substr(s.pnu, 1, 10);
             CREATE OR REPLACE TABLE parcels AS
             SELECT DISTINCT pnu FROM {parcels}
             WHERE source_snapshot_id = '{served_snapshot_id}' AND ({predicate})
               AND pnu IN (SELECT pnu FROM rt_asked);"
        ))
        .context("DuckDB failed to read the served parcels")?;
    let count = |table: &str| -> anyhow::Result<u64> {
        let value: i64 =
            connection.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })?;
        Ok(u64::try_from(value)?)
    };
    Ok(ParcelsRead {
        asked: count("rt_asked")?,
        held: count("parcels")?,
    })
}

/// Whether a staged row is an unmasked lot: a lot the provider did not mask, so the row could name
/// its parcel. Its reason is no "not a lot" one, and its 지번 carries no `*`: a row whose 법정동 was not found keeps
/// that reason before its lot's own, and its masked 지번 is still no lot (W121g, 2026-12-08: the 단독·다가구 전월세
/// exports' 51 to 100 rows of a month with a 법정동 not found, all masked, read as unmasked lots that linked none,
/// and every such export failed the link bound).
fn lot_predicate() -> String {
    let not_a_lot = NOT_A_LOT
        .iter()
        .map(|reason| format!("'{reason}'"))
        .collect::<Vec<_>>()
        .join(", ");
    format!("coalesce(pnu_unresolved_reason NOT IN ({not_a_lot}), true) AND NOT coalesce(jibun_masked, false)")
}

/// Per reason: rows, rows on a parcel, rows with a 법정동 and no parcel, unmasked lots and those without a parcel.
fn link_counts_sql(table: &str) -> String {
    let lot = lot_predicate();
    format!(
        "SELECT pnu_unresolved_reason, count(*), count(pnu),
                count(*) FILTER (WHERE pnu IS NULL AND legal_dong_code IS NOT NULL),
                count(*) FILTER (WHERE {lot}),
                count(*) FILTER (WHERE {lot} AND pnu IS NULL)
         FROM {table} GROUP BY 1 ORDER BY 1"
    )
}

/// How one export's rows linked.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Linked {
    /// The rows.
    pub rows: u64,
    /// Rows on a current parcel.
    pub pnu: u64,
    /// Rows with a 법정동 and no parcel.
    pub legal_dong_only: u64,
    /// Rows without a parcel, by reason.
    pub unresolved: BTreeMap<String, u64>,
    /// The unmasked lots.
    pub lots: u64,
    /// Of them, those that found no current parcel.
    pub unresolved_lots: u64,
}

/// Places `rt_deals_<index>` on the served parcels (`parcels`) as `rt_staged`, in the columns of
/// `contract`, and counts how its rows linked.
///
/// # Errors
/// Returns a `DuckDB` failure.
#[allow(clippy::too_many_lines)] // the placement, then one count of how it linked
pub fn place_export(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    object: &PlannedObject,
    index: usize,
    ingested_at_epoch_seconds: i64,
) -> anyhow::Result<Linked> {
    plain(&object.source_snapshot_id, "the snapshot id")?;
    let connection = stage.connection();
    let removal = silver_changes::removal_column(contract);
    let columns = contract
        .columns
        .iter()
        .map(|column| match column.name {
            name if removal == Some(name) => format!("NULL::VARCHAR AS {name}"),
            "legal_dong_code" => "rt_current_code AS legal_dong_code".to_owned(),
            "pnu_unresolved_reason" => {
                "CASE WHEN pnu IS NULL THEN coalesce(rt_reason, pnu_unresolved_reason) END \
                 AS pnu_unresolved_reason"
                    .to_owned()
            }
            "source_snapshot_id" => {
                format!("'{}' AS source_snapshot_id", object.source_snapshot_id)
            }
            "ingested_at_utc" => {
                format!("to_timestamp({ingested_at_epoch_seconds}) AS ingested_at_utc")
            }
            name => name.to_owned(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TABLE deals AS SELECT * FROM {deals};
             {resolve}
             CREATE OR REPLACE TEMP TABLE rt_staged AS SELECT {columns} FROM resolved;
             DROP TABLE resolved;
             DROP TABLE deals;
             DROP TABLE {deals};",
            deals = table_name("rt_deals", index),
            resolve = RESOLVE_SQL,
        ))
        .with_context(|| format!("DuckDB failed to place {}", object.object_key))?;
    let mut grouped = connection.prepare(&link_counts_sql("rt_staged"))?;
    let mut linked = Linked {
        rows: 0,
        pnu: 0,
        legal_dong_only: 0,
        unresolved: BTreeMap::new(),
        lots: 0,
        unresolved_lots: 0,
    };
    let counted = grouped.query_map([], |row| {
        Ok((
            row.get::<_, Option<String>>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
        ))
    })?;
    for group in counted {
        let (reason, rows, pnu, legal_dong_only, lots, unresolved_lots) = group?;
        linked.rows += u64::try_from(rows)?;
        linked.pnu += u64::try_from(pnu)?;
        linked.legal_dong_only += u64::try_from(legal_dong_only)?;
        linked.lots += u64::try_from(lots)?;
        linked.unresolved_lots += u64::try_from(unresolved_lots)?;
        if let Some(reason) = reason {
            linked.unresolved.insert(reason, u64::try_from(rows)?);
        }
    }
    Ok(linked)
}

/// Copies the rows `head` holds of the months of `objects` into the stage as `rt_head`, once a pass.
///
/// [`month_changes`] compares each month with them. `head` is the table's rows at the pass's head
/// (`TablePass::head_rows`), `None` for a table with no snapshot yet.
///
/// Read again per month, planning and reading the remote table was most of a month's 4 seconds, and a load of
/// every month took over 2 hours (2026-12-16).
///
/// # Errors
/// Returns a `DuckDB` failure, or a load identity that holds a quote.
pub fn read_months(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    head: Option<&str>,
    objects: &[PlannedObject],
) -> anyhow::Result<()> {
    let connection = stage.connection();
    create_contract_table(connection, contract, "rt_head")?;
    let (Some(head), false) = (head, objects.is_empty()) else {
        return Ok(());
    };
    let mut months = Vec::with_capacity(objects.len());
    for object in objects {
        plain(&object.dataset, "the dataset")?;
        plain(&object.month, "the month")?;
        months.push(format!("('{}', '{}')", object.dataset, object.month));
    }
    let of = |month: Option<&String>| month.cloned().unwrap_or_default();
    connection
        .execute_batch(&format!(
            // The range is what the reader skips files and row groups by; the pairs are what is asked.
            "INSERT INTO rt_head BY NAME SELECT {columns} FROM {source} \
             WHERE deal_ym BETWEEN '{first}' AND '{last}' AND (dataset_slug, deal_ym) IN (VALUES {months});",
            columns = contract
                .columns
                .iter()
                .map(|column| column.name)
                .collect::<Vec<_>>()
                .join(", "),
            source = with_contract_columns(connection, contract, head)?,
            first = of(objects.iter().map(|object| &object.month).min()),
            last = of(objects.iter().map(|object| &object.month).max()),
            months = months.join(", "),
        ))
        .context("DuckDB failed to read the months' rows at the head")
}

/// Builds `rt_changes` from `rt_staged`: what the month's export changes.
///
/// The month's new or changed names and a removal marker per current name the export no longer
/// holds, compared with that month's current rows in `rt_head` ([`read_months`]) only (an export is
/// the whole month). Returns (rows, of them markers).
///
/// # Errors
/// Returns a `DuckDB` failure, or a load identity that holds a quote.
pub fn month_changes(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    object: &PlannedObject,
    ingested_at_epoch_seconds: i64,
) -> anyhow::Result<(u64, u64)> {
    plain(&object.dataset, "the dataset")?;
    plain(&object.month, "the month")?;
    silver_changes::removal_changes_within(
        stage,
        contract,
        "rt_head",
        ("rt_staged", "rt_changes"),
        &format!(
            "dataset_slug = '{}' AND deal_ym = '{}'",
            object.dataset, object.month
        ),
        (
            &object.object_key,
            &object.source_snapshot_id,
            ingested_at_epoch_seconds,
        ),
    )
}

#[cfg(test)]
mod tests;
