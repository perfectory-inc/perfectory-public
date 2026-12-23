// one-off: until the lanes compared here are built from their dataset folders: a comparison goes in the change that
// switches its lane, with its command, its line in the launch contract and the stage it compares with; the last one
// takes `DuckDbParquetStage::hold_to` along.
//! `build-<dataset>-dataset-versions`: one 시도 of a table built twice from the same input snapshots, by
//! the stage that serves it and by its dataset folder, and the two results compared. Nothing is
//! committed: it holds no committer.
//!
//! Both sides read each input's own rows at its pin, by the contract's current-rows rule, and not its current
//! table: which rows are current is the same either way, and the current tables are first built by the national run.

use std::{collections::BTreeMap, path::Path, time::Instant};

use anyhow::{ensure, Context};
use foundation_publisher_core::lakehouse_catalog::CatalogSettings;
use foundation_publisher_silver::{
    building_energy_stage::ENERGY,
    dataset_stage::{self, DatasetStage},
    duckdb::Connection,
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    factory_kind_stage::FACTORIES,
    kind_versions_stage::{build_in_parts, load_region, spool, KindVersionsStage, PLACES_SOURCE},
    land_ownership_stage::OWNERSHIP,
    parcel_nearby_stage::{NearbyPins, Source},
    parcel_panel_stage::PANEL,
    process_memory,
    record_kind_stage::{DEMOLITIONS, REGISTER_MASTERS},
    row_fold::{content_columns, rows_on_one_side_sql},
};
use foundation_shared_kernel::settings;
use serde_json::{json, Value};

use crate::{
    gold_versions_commit as versions,
    gold_versions_support::{contract, edition_of, write_summary},
    kind_versions_build::{Spool, SUMMARY_ENV},
};

/// One table's stage beside its folder.
pub(crate) struct Comparison {
    job: &'static str,
    table: &'static str,
    stage: &'static dyn KindVersionsStage,
    folder: fn() -> anyhow::Result<DatasetStage>,
    /// What a document holds, as SQL: a side whose documents hold nothing has nothing to compare.
    held: &'static str,
}

pub(crate) const REGISTER_MASTERS_FOLDER: Comparison = Comparison {
    job: "build-parcel-register-masters-dataset-versions",
    table: "gold.parcel_register_master",
    stage: &REGISTER_MASTERS,
    folder: dataset_stage::register_masters,
    held: "register_master_total",
};

pub(crate) const DEMOLITIONS_FOLDER: Comparison = Comparison {
    job: "build-parcel-demolitions-dataset-versions",
    table: "gold.parcel_demolition",
    stage: &DEMOLITIONS,
    folder: dataset_stage::demolitions,
    held: "demolition_total",
};

pub(crate) const ENERGY_FOLDER: Comparison = Comparison {
    job: "build-parcel-energy-dataset-versions",
    table: "gold.parcel_energy_use",
    stage: &ENERGY,
    folder: dataset_stage::energy,
    held: "json_array_length(energy_json, '$.months')",
};

pub(crate) const FACTORIES_FOLDER: Comparison = Comparison {
    job: "build-parcel-factories-dataset-versions",
    table: "gold.parcel_factory",
    stage: &FACTORIES,
    folder: dataset_stage::factories,
    held: "factory_total",
};

pub(crate) const OWNERSHIP_FOLDER: Comparison = Comparison {
    job: "build-parcel-ownership-dataset-versions",
    table: "gold.parcel_ownership",
    stage: &OWNERSHIP,
    folder: dataset_stage::ownership,
    held: "owner_total",
};

pub(crate) const PARCEL_LAND_FOLDER: Comparison = Comparison {
    job: "build-parcel-land-dataset-versions",
    table: "gold.parcel_profile",
    stage: &PANEL,
    folder: dataset_stage::parcel_land,
    held: "json_array_length(zonings_json)",
};

/// 세종, the 시도 of the fewest parcels.
const SIDO: &str = "36";
/// The memory the folder is built in once more, to see what the build needs.
const HELD_TO_BYTES: u64 = 4_000_000_000;

/// Builds both sides and writes what differs to the run's summary.
///
/// # Errors
/// An input cannot be read, a side does not build, or a side is empty.
pub(crate) async fn run(comparison: &Comparison) -> anyhow::Result<()> {
    let started = Instant::now();
    let summary_path = settings::required(SUMMARY_ENV)?;
    let &Comparison {
        job, table, stage, ..
    } = comparison;
    let folder = (comparison.folder)()?;
    let inputs = stage.inputs();
    ensure!(
        folder.inputs().iter().all(|read| inputs.contains(read)),
        "the folder reads {:?}, the stage {inputs:?}",
        folder.inputs()
    );
    let catalog = CatalogSettings::reader_from_env()?.rest_catalog().await?;
    // Before anything is read: an input that does not exist or holds no snapshot stops the run here, by its name.
    let planned = versions::planned_inputs(&catalog, table, table, &inputs).await?;
    let edition = edition_of(&catalog, planned.shadow.as_ref()).await?;
    let snapshot = planned
        .pins
        .get(PLACES_SOURCE.as_str())
        .with_context(|| format!("{PLACES_SOURCE} is not pinned"))?
        .to_string();
    let pins = NearbyPins(planned.pins.clone());
    let work = Path::new(&summary_path)
        .parent()
        .context("the summary has no folder")?;
    let read = LakehouseRead::from_env()?;
    let stamp = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();

    let side = |rows: &str, stage: &dyn KindVersionsStage, held_to: Option<u64>| {
        build_side(
            &SideInput {
                work,
                read: &read,
                pins: &pins,
                served_edition: &edition,
                snapshot: &snapshot,
                stamp: &stamp,
                held: comparison.held,
            },
            rows,
            stage,
            held_to,
        )
    };
    // One limit for both, under what the first side leaves the second: a session's own is what is free when it opens.
    let even = Some(DuckDbParquetStage::open(work)?.memory_limit_bytes()? / 4 * 3);
    let sides = BTreeMap::from([
        ("stage_rows", side("stage_rows", stage, even)?),
        ("folder_rows", side("folder_rows", &folder, even)?),
    ]);
    let duck = DuckDbParquetStage::open_reading_lakehouse(work, &read)?;
    let connection = duck.connection();
    for rows in ["stage_rows", "folder_rows"] {
        connection.execute_batch(&format!(
            "CREATE VIEW {rows} AS FROM read_parquet({})",
            built_file(work, rows)?
        ))?;
    }
    let mut columns = content_columns(contract(table)?);
    let content = differ(connection, &columns.join(", "))?;
    columns.push("row_digest");
    let mut compared = json!({
        "sido": SIDO, "sides": sides, "content": content,
        "digest": differ(connection, "pnu, row_digest")?,
        "first_differences": first_differences(connection, &columns)?,
    });
    println!("dataset-rehearsal {table} {compared}");
    // Last, and its failure is an answer: how little memory the build needs, not whether it is right.
    let held = side("held_rows", &folder, Some(HELD_TO_BYTES))
        .unwrap_or_else(|why| json!({"failed": format!("{why:#}")}));
    println!("dataset-rehearsal {table} held to {HELD_TO_BYTES} bytes {held}");
    compared["folder_held_to_less_memory"] = held;
    write_summary(
        &summary_path,
        &json!({
            "job": job, "engine": "duckdb", "table": table, "outcome": "rehearsed",
            "served_edition": edition, "pins": planned.pins, "compared": compared,
            "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
            "seconds": started.elapsed().as_secs_f64(),
        }),
    )
}

/// What every side is built from.
struct SideInput<'a> {
    work: &'a Path,
    read: &'a LakehouseRead,
    pins: &'a NearbyPins,
    served_edition: &'a str,
    snapshot: &'a str,
    stamp: &'a str,
    held: &'static str,
}

/// Names each pinned input as the stage's `Source::Local` reads it (`<namespace>_<table>`): read so, a table's current
/// rows are its contract's rule over its rows at the pin. Of a table of parcels' rows only the 시도's are read, so the
/// rule ranks no other's: rows filed under a code of another 시도 are missing from both sides alike.
fn name_inputs(
    connection: &Connection,
    pins: &NearbyPins,
    stage: &dyn KindVersionsStage,
) -> anyhow::Result<()> {
    let of_parcels: BTreeMap<_, _> = stage
        .row_sets()
        .iter()
        .map(|set| (set.source, set.pnu))
        .collect();
    let pinned = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins,
    };
    for table in pins.0.keys() {
        let kept = of_parcels
            .get(table.as_str())
            .map_or_else(String::new, |pnu| {
                format!(" WHERE {pnu} >= '{SIDO}' AND {pnu} < '{SIDO}:'")
            });
        connection
            .execute_batch(&format!(
                "CREATE VIEW {} AS FROM {}{kept};",
                Source::Local.of(table)?,
                pinned.of(table)?
            ))
            .with_context(|| format!("cannot read {table} at its pin"))?;
    }
    Ok(())
}

/// Builds the 시도 with `stage` into the file of `rows`, and what that took.
fn build_side(
    input: &SideInput<'_>,
    rows: &str,
    stage: &dyn KindVersionsStage,
    held_to: Option<u64>,
) -> anyhow::Result<Value> {
    let at = Instant::now();
    // A session of its own: what one side read stays in no cache the other reads from.
    let duck = DuckDbParquetStage::open_reading_lakehouse(input.work, input.read)?;
    if let Some(bytes) = held_to {
        duck.hold_to(bytes)?;
    }
    let connection = duck.connection();
    connection.execute_batch(MEASURED_SQL)?;
    name_inputs(connection, input.pins, stage)?;
    let dir = Spool::new(input.work.join("spool"))?;
    let spooled = spool(
        stage,
        connection,
        &Source::Local,
        input.served_edition,
        "",
        dir.path(),
    )?;
    let read_seconds = at.elapsed().as_secs_f64();
    // Before the 시도 is loaded, every byte read came from the lakehouse.
    let lakehouse_bytes = measured(connection)?.bytes_read;
    let loaded = load_region(stage, connection, dir.path(), "", SIDO)?;
    build_in_parts(stage, connection, true, input.snapshot, input.stamp)?;
    let peaks = measured(connection)?;
    let seconds = at.elapsed().as_secs_f64();
    connection.execute_batch(&format!(
        "COPY built TO {} (FORMAT parquet)",
        built_file(input.work, rows)?
    ))?;
    let (documents, records): (i64, i64) = connection.query_row(
        &format!(
            "SELECT count(*), CAST(coalesce(sum({}), 0) AS BIGINT) FROM built",
            input.held
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        documents > 0 && records > 0 && loaded > 0,
        "{rows} of 시도 {SIDO} is empty: nothing to compare"
    );
    Ok(json!({"documents": documents, "records_held": records,
               "input_rows": loaded, "served_parcels": spooled.served_parcels,
               "seconds": seconds, "read_seconds": read_seconds,
               "read_millis": spooled.read_millis, "lakehouse_bytes_read": lakehouse_bytes,
               "duckdb_peak_buffer_bytes": peaks.buffer_bytes,
               "duckdb_peak_spill_bytes": peaks.spill_bytes,
               "duckdb_memory_limit_bytes": duck.memory_limit_bytes()?}))
}

/// Keeps every statement's peaks and bytes read where [`measured`] sums them.
const MEASURED_SQL: &str = "\
SET tracked_metrics = ['system.peak_buffer_memory', 'system.peak_temp_dir_size', \
    'io.total_bytes_read']; \
CALL enable_logging('Metrics', storage = 'memory');";

/// The most memory and spilled disk one statement of a session held, and the bytes all of them read.
struct Measured {
    buffer_bytes: i64,
    spill_bytes: i64,
    bytes_read: i64,
}

fn measured(connection: &Connection) -> anyhow::Result<Measured> {
    connection
        .query_row(
            "SELECT CAST(coalesce(max(value::DOUBLE) \
                 FILTER (metric = 'system.peak_buffer_memory'), 0) AS BIGINT), \
               CAST(coalesce(max(value::DOUBLE) \
                 FILTER (metric = 'system.peak_temp_dir_size'), 0) AS BIGINT), \
               CAST(coalesce(sum(value::DOUBLE) \
                 FILTER (metric = 'io.total_bytes_read'), 0) AS BIGINT) \
             FROM duckdb_logs_parsed('Metrics')",
            [],
            |row| {
                Ok(Measured {
                    buffer_bytes: row.get(0)?,
                    spill_bytes: row.get(1)?,
                    bytes_read: row.get(2)?,
                })
            },
        )
        .context("DuckDB kept no measure of its statements")
}

/// The file a side's rows are kept in, as SQL text.
fn built_file(work: &Path, rows: &str) -> anyhow::Result<String> {
    Ok(format!(
        "'{}'",
        foundation_publisher_silver::duckdb_parquet_stage::sql_path(
            &work.join(format!("{rows}.parquet"))
        )?
    ))
}

/// Up to five keys whose rows differ, each with the names of the columns that do; no value.
fn first_differences(connection: &Connection, columns: &[&str]) -> anyhow::Result<Vec<Value>> {
    let differs = |column: &&str| format!("s.{column} IS DISTINCT FROM f.{column}");
    let named = columns
        .iter()
        .map(|column| format!("CASE WHEN {} THEN '{column}' END", differs(column)))
        .collect::<Vec<_>>()
        .join(", ");
    let any = columns.iter().map(differs).collect::<Vec<_>>().join(" OR ");
    let mut statement = connection.prepare(&format!(
        "SELECT to_json({{'key': pnu, 'columns': list_filter([{named}], lambda name: name IS NOT NULL)}})::VARCHAR \
         FROM stage_rows s FULL JOIN folder_rows f USING (pnu) WHERE {any} ORDER BY pnu LIMIT 5"
    ))?;
    let rows = statement
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    rows.iter()
        .map(|row| serde_json::from_str(row).context("a difference is not JSON"))
        .collect()
}

/// The rows of `columns` one side holds and the other does not.
fn differ(connection: &Connection, columns: &str) -> anyhow::Result<Value> {
    let side = |rows: &str| format!("(SELECT {columns} FROM {rows})");
    connection
        .query_row(
            &rows_on_one_side_sql(&side("stage_rows"), &side("folder_rows")),
            [],
            |row| {
                Ok(json!({"stage_only": row.get::<_, i64>(0)?, "folder_only": row.get::<_, i64>(1)?}))
            },
        )
        .with_context(|| format!("comparing {columns}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names and counts a person reads: which keys differ and where, never a value.
    #[test]
    fn a_difference_is_counted_and_named_without_its_value() -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(MEASURED_SQL)?;
        connection.execute_batch(
            "CREATE TABLE stage_rows AS FROM (VALUES ('9999900001', 'same', 1), \
               ('9999900002', 'secret', 1), ('9999900003', 'gone', 1)) t(pnu, j, n); \
             CREATE TABLE folder_rows AS FROM (VALUES ('9999900001', 'same', 1), \
               ('9999900002', 'other', 1)) t(pnu, j, n);",
        )?;
        assert_eq!(
            differ(&connection, "pnu, j, n")?,
            json!({"stage_only": 2, "folder_only": 1})
        );
        assert_eq!(
            first_differences(&connection, &["j", "n"])?,
            [
                json!({"key": "9999900002", "columns": ["j"]}),
                json!({"key": "9999900003", "columns": ["j", "n"]})
            ]
        );
        connection.execute_batch(
            "SET enable_profiling = 'no_output'; SET profiling_coverage = 'ALL'; \
             CREATE TABLE sorted AS SELECT hash(i) AS h FROM range(100000) t(i) ORDER BY h;",
        )?;
        assert!(measured(&connection)?.buffer_bytes > 0);
        Ok(())
    }
}
