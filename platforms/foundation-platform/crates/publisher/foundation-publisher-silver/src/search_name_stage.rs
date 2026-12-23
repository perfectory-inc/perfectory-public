//! The names text search serves, built whole in `DuckDB`.
//!
//! Every source is read at its pin by its contract's one rendering of its current rows: the
//! industrial complexes (`gold.industrial_complex_profile`, its codes already the current ones) and
//! their boundaries' centres, the 법정동 of the newest code list and the 읍면동 boundaries' centres, and
//! the factories each parcel's Gold holds with its place id, and the road names of the 주소정보
//! 전자지도's road addresses (`silver.juso_road_address`, `roads.sql`). A 법정동 is also found by the names of
//! the codes the code-current read model (`silver.legal_dong_code_current`) says moved into it. The shared whole-table build diffs the
//! result by `name_id` and appends the names that moved and a removal marker for a name that left
//! (`build.sql`).

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::{
    industrial_complex_lakehouse_contracts, LakehouseRowVersions, LakehouseTableContract,
    CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE,
};

use crate::duckdb_parquet_stage::with_contract_columns;
use crate::whole_table_stage::{WholeBuilt, WholeTableStage};

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "4";

/// The table the build appends to.
pub const TABLE: lakehouse_domain::TableName = lakehouse_domain::GOLD_SEARCH_NAME.table_name;
/// The industrial complexes, their codes carried to the current ones.
pub const COMPLEXES: &str = "gold.industrial_complex_profile";
/// The served complex boundaries.
pub const COMPLEX_SHAPES: &str = "gold.industrial_complex_boundary";
/// The served 시도·시군구·읍면동 boundaries.
pub const REGION_SHAPES: &str = "gold.administrative_boundary";
/// The 법정동 code list, one edition per release; its newest edition names every code.
pub const DONG_NAMES: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;
/// The factories of each parcel, with its place id.
pub const FACTORIES: &str = "gold.parcel_factory";
/// Every building's road address, from the 주소정보 전자지도.
pub const ROADS: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_JUSO_ROAD_ADDRESS.table_name;
/// Each 법정동 code and the one code in force it is now (the code-current read model).
pub const DONG_MOVES: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LEGAL_DONG_CODE_CURRENT.table_name;
/// What a build reads, each at its pin.
pub const INPUTS: [&str; 7] = [
    COMPLEXES,
    COMPLEX_SHAPES,
    REGION_SHAPES,
    DONG_NAMES.as_str(),
    FACTORIES,
    ROADS.as_str(),
    DONG_MOVES.as_str(),
];
const BUILD_SQL: &str = include_str!("search_name_stage/build.sql");
/// Every building's road address: `search_road_addresses(<road address table>)`.
///
/// Read once for the road names here and for their building numbers in the search service's copy.
pub const ROADS_SQL: &str = include_str!("search_name_stage/roads.sql");

/// Each input, the temporary table [`load`] leaves it in, and the columns read.
const READS: [(&str, &str, &[&str]); 7] = [
    (
        COMPLEXES,
        "search_complexes",
        &["complex_id", "name", "sido_code", "sigungu_code"],
    ),
    (
        COMPLEX_SHAPES,
        "search_complex_shapes",
        &["complex_id", "geometry_wkb", "geometry_srid"],
    ),
    (
        REGION_SHAPES,
        "search_region_shapes",
        &[
            "scope_kind",
            "canonical_code",
            "geometry_wkb",
            "geometry_srid",
        ],
    ),
    (
        DONG_NAMES.as_str(),
        "search_dongs",
        &["region_cd", "full_name", "status", "lowest_name"],
    ),
    (
        FACTORIES,
        "search_factories",
        &["pnu", "factories_json", "place_id"],
    ),
    (
        ROADS.as_str(),
        "search_roads",
        &[
            "pnu",
            "sigungu_code",
            "road_name",
            "building_main_no",
            "building_sub_no",
            "underground",
        ],
    ),
    (
        DONG_MOVES.as_str(),
        "search_dong_moves",
        &["code", "current_code"],
    ),
];

fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// The current rows of `table` read from `source`, projecting `columns`, by the contract's one
/// rendering: the newest row per key of a table that keeps versions, the newest edition of one that
/// appends editions, every row of one whose load replaces its rows.
fn current_query(table: &str, source: &str, columns: &[&str]) -> anyhow::Result<String> {
    let contract = contract(table)?;
    if let Some(template) = contract.current_rows_sql_template() {
        return Ok(template
            .replace(CURRENT_ROWS_COLUMNS, &columns.join(", "))
            .replace(CURRENT_ROWS_SOURCE, source)
            .replace(CURRENT_ROWS_FILTER, "TRUE"));
    }
    if matches!(contract.row_versions, LakehouseRowVersions::Replaced { .. }) {
        return Ok(format!("SELECT {} FROM {source}", columns.join(", ")));
    }
    contract
        .newest_edition_sql(source, columns, "TRUE")
        .with_context(|| format!("{table} names no current rows"))
}

/// Reads every input at `pins` into the tables [`build`] reads: a versioned one through its current
/// table (`whole_table_stage::current_input`).
///
/// # Errors
/// Returns an error when an input is not pinned or cannot be read.
pub fn load(connection: &Connection, pins: &BTreeMap<String, i64>) -> anyhow::Result<()> {
    for (table, into, columns) in READS {
        let pinned = crate::whole_table_stage::current_input(table, pins)?;
        read(connection, table, &pinned, into, columns)?;
    }
    Ok(())
}

/// Leaves the current rows of `table`, read from `pinned`, in `into`.
fn read(
    connection: &Connection,
    table: &str,
    pinned: &str,
    into: &str,
    columns: &[&str],
) -> anyhow::Result<()> {
    let source = with_contract_columns(connection, contract(table)?, pinned)?;
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE {into} AS {};",
            current_query(table, &source, columns)?
        ))
        .with_context(|| format!("DuckDB failed to read {table}"))
}

/// Builds `built` from what [`load`] left and returns its rows.
///
/// # Errors
/// Returns an error when `DuckDB` refuses a statement, or a row breaks the table's gates: an empty
/// name, a kind outside the four, two rows of one `name_id`.
pub fn build(
    connection: &Connection,
    source_snapshot_id: &str,
    published_at_utc: &str,
) -> anyhow::Result<u64> {
    ensure!(
        published_at_utc
            .bytes()
            .all(|byte| byte.is_ascii_digit() || b"-:TZ".contains(&byte)),
        "{published_at_utc:?} is not an instant"
    );
    ensure!(
        source_snapshot_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-/".contains(&byte)),
        "{source_snapshot_id:?} is not a snapshot id"
    );
    connection
        .execute_batch(ROADS_SQL)
        .context("DuckDB failed to read the road addresses")?;
    connection
        .execute_batch(
            &BUILD_SQL
                .replace("@exists@", crate::legal_dong_code_snapshot_stage::EXISTS)
                .replace("@source_snapshot_id@", source_snapshot_id)
                .replace("@published_at_utc@", published_at_utc),
        )
        .context("DuckDB failed to build the search names")?;
    let (rows, keys, empty, unknown): (i64, i64, i64, i64) = connection.query_row(
        "SELECT count(*), count(DISTINCT name_id),            count(*) FILTER (WHERE coalesce(name, '') = ''),            count(*) FILTER (WHERE kind NOT IN ('complex', 'region', 'factory', 'road'))          FROM built",
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    )?;
    ensure!(
        rows == keys,
        "{TABLE} holds {} rows of a name_id another row holds",
        rows - keys
    );
    ensure!(empty == 0, "{TABLE} holds {empty} rows with no name");
    ensure!(
        unknown == 0,
        "{TABLE} holds {unknown} rows of no known kind"
    );
    Ok(u64::try_from(rows)?)
}

/// The search names as a whole-table lane of the shared versions build.
pub struct SearchNameStage;

/// The search names' stage.
pub const SEARCH_NAMES: SearchNameStage = SearchNameStage;

impl WholeTableStage for SearchNameStage {
    fn inputs(&self) -> Vec<&'static str> {
        INPUTS.to_vec()
    }

    fn build(
        &self,
        connection: &Connection,
        pins: &BTreeMap<String, i64>,
        published_at_utc: &str,
    ) -> anyhow::Result<WholeBuilt> {
        load(connection, pins)?;
        // Every row records the snapshot of each input it was built from, in the inputs' order.
        let source_snapshot_id = INPUTS
            .iter()
            .map(|table| {
                pins.get(*table)
                    .map(ToString::to_string)
                    .with_context(|| format!("{table} is not pinned"))
            })
            .collect::<anyhow::Result<Vec<_>>>()?
            .join("/");
        Ok(WholeBuilt {
            rows: build(connection, &source_snapshot_id, published_at_utc)?,
            source_snapshot_id,
        })
    }
}

#[cfg(test)]
mod tests;
