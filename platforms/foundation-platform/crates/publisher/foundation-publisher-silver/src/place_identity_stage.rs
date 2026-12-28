//! In `DuckDB` inside the publisher.
//!
//! It was `place_identity_resolver.py` and `address_pnu.py`, read by the Spark loads. A source names
//! a place by a legal-dong code or by an address; this turns either into the current PNU of a served
//! parcel, never keeping a superseded code verbatim:
//!
//! - `reference.sql`, once a run: the code crosswalk of the pairs in force (old → current, the codes
//!   that split), the earlier forms of each code a pair touches, and the address readings of the
//!   newest 법정동 snapshot (시도 words, 법정동 names, abolished names through their pairs);
//! - `offers.sql`, over the rows to place (`place_rows`): what each address offers and every PNU the
//!   run asks the served parcels about;
//! - the served parcels among them, and the register titles and the official road addresses on the
//!   roads offered, read once ([`read_served`]);
//! - `place.sql`: the code path first, then the address, as `place_result`.

use anyhow::Context;

use lakehouse_domain::LakehouseTableContract;

use crate::duckdb_parquet_stage::{with_contract_columns, DuckDbParquetStage};

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "5";

pub(crate) const REFERENCE_SQL: &str = include_str!("place_identity_stage/reference.sql");

/// [`REFERENCE_SQL`] with the status of a code in force in its place.
fn reference() -> String {
    REFERENCE_SQL.replace("@exists@", crate::legal_dong_code_snapshot_stage::EXISTS)
}
/// The macros that read an address (`address.sql`); [`offers`] runs them first.
pub const ADDRESS_SQL: &str = include_str!("place_identity_stage/address.sql");
const OFFERS_SQL: &str = include_str!("place_identity_stage/offers.sql");
const PLACE_SQL: &str = include_str!("place_identity_stage/place.sql");
const ADMINISTRATIVE_DONGS_SQL: &str =
    include_str!("place_identity_stage/administrative_dongs.sql");

/// The legal-dong code change record.
pub const CODE_CHANGE_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_CHANGE.table_name;
/// Each superseded code resolved to the code in force, the one resolution the crosswalk is read from
/// (SSOT item 1).
pub const CODE_CURRENT_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LEGAL_DONG_CODE_CURRENT.table_name;
/// The 법정동 code list, one snapshot per release.
pub const DONG_NAME_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;
/// The parcels, every edition.
pub const PARCEL_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name;
/// The building register's titles (road addresses).
pub const TITLE_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_BUILDING_REGISTER_TITLES.table_name;

/// The official road address base (juso.go.kr): the lot each road address stands on.
pub const ROAD_ADDRESS_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_JUSO_ROAD_ADDRESS.table_name;

/// The 법정동 each 행정동 stands on.
pub const ADMINISTRATIVE_DONG_TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_ADM_DONG_CODE_LINKAGE.table_name;

/// The snapshots a run reads its place-identity inputs at (each its head when the run starts), and
/// the parcel edition the map serves.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlacePins {
    /// `silver.legal_dong_code_change`.
    pub code_changes: i64,
    /// `silver.legal_dong_code_current`.
    pub code_current: i64,
    /// `silver.legal_dong_code`.
    pub dong_names: i64,
    /// `silver.parcel_boundary`.
    pub parcels: i64,
    /// `silver.building_register_title`.
    pub titles: i64,
    /// `silver.juso_road_address`.
    pub road_addresses: i64,
    /// `silver.administrative_dong_to_legal_dong`.
    pub administrative_dongs: i64,
    /// `silver.parcel_boundary.source_snapshot_id` of the served edition.
    pub served_snapshot_id: String,
}

impl PlacePins {
    /// Pins the inputs at their heads now, the one read of them a run makes before it places rows;
    /// `served_snapshot_id` is the parcel edition the map serves. Each table is an edge of every
    /// job whose load places rows (the run's list refuses any other).
    ///
    /// # Errors
    /// A table that is missing, holds no snapshot, or is outside the run's list.
    pub async fn pin(
        catalog: &lakehouse_infrastructure::IcebergRestCatalog,
        served_snapshot_id: String,
    ) -> anyhow::Result<Self> {
        Ok(Self {
            code_changes: pinned(catalog, CODE_CHANGE_TABLE).await?,
            dong_names: pinned(catalog, DONG_NAME_TABLE).await?,
            parcels: pinned(catalog, PARCEL_TABLE).await?,
            titles: pinned(catalog, TITLE_TABLE).await?,
            road_addresses: pinned(catalog, ROAD_ADDRESS_TABLE).await?,
            administrative_dongs: pinned(catalog, ADMINISTRATIVE_DONG_TABLE).await?,
            code_current: pinned(catalog, CODE_CURRENT_TABLE).await?,
            served_snapshot_id,
        })
    }

    /// The snapshots, as a load's summary names them.
    #[must_use]
    pub fn summary(&self) -> serde_json::Value {
        serde_json::json!({
            "code_changes": self.code_changes, "dong_names": self.dong_names, "parcels": self.parcels,
            "titles": self.titles, "road_addresses": self.road_addresses,
            "administrative_dongs": self.administrative_dongs, "served": self.served_snapshot_id,
        })
    }
}

/// The snapshot `main` of `table` is at now; `None` for a table with none.
///
/// # Errors
/// A table that is missing or outside the run's list, or a catalog that cannot be asked.
pub async fn head(
    catalog: &lakehouse_infrastructure::IcebergRestCatalog,
    table: lakehouse_domain::TableName,
) -> anyhow::Result<Option<i64>> {
    Ok(catalog
        .load_main_snapshot_history(table)
        .await?
        .with_context(|| format!("{table} does not exist"))?
        .first()
        .map(|snapshot| snapshot.snapshot_id))
}

/// The snapshot an input `table` is read and pinned at.
///
/// The newest that changed its rows (`lakehouse_infrastructure::data_head`), so a compaction moves
/// no pin; `None` for a table with none. A table's own head, which a commit follows, is [`head`].
///
/// # Errors
/// A table that is missing or outside the run's list, or a catalog that cannot be asked.
pub async fn input_pin(
    catalog: &lakehouse_infrastructure::IcebergRestCatalog,
    table: lakehouse_domain::TableName,
) -> anyhow::Result<Option<i64>> {
    catalog
        .load_input_pin(table)
        .await?
        .with_context(|| format!("{table} does not exist"))
}

/// [`input_pin`], refusing a table that holds no row to place others by.
///
/// # Errors
/// As [`input_pin`], and a table that holds no row.
pub async fn pinned(
    catalog: &lakehouse_infrastructure::IcebergRestCatalog,
    table: lakehouse_domain::TableName,
) -> anyhow::Result<i64> {
    input_pin(catalog, table)
        .await?
        .with_context(|| format!("{table} holds no rows to place rows by"))
}

fn source(table: &str, snapshot: i64) -> anyhow::Result<String> {
    crate::duckdb_parquet_stage::table_at(
        table,
        lakehouse_infrastructure::SnapshotPin::head(snapshot),
    )
}

/// Reads the codes' resolution, the newest 법정동 snapshot and the 행정동 names at `pins`, and builds the
/// crosswalk and the address readings ([`reference_from_current`], [`add_administrative_dongs`]).
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn load_reference(stage: &DuckDbParquetStage, pins: &PlacePins) -> anyhow::Result<()> {
    let names = source(DONG_NAME_TABLE.as_str(), pins.dong_names)?;
    stage
        .connection()
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE place_dong_names AS \
             SELECT region_cd, full_name, status FROM {names} \
             WHERE snapshot_date = (SELECT max(snapshot_date) FROM {names});"
        ))
        .context("DuckDB failed to read the place-identity reference tables")?;
    reference_from_current(
        stage.connection(),
        &source(CODE_CURRENT_TABLE.as_str(), pins.code_current)?,
    )?;
    add_administrative_dongs(
        stage.connection(),
        &source(
            ADMINISTRATIVE_DONG_TABLE.as_str(),
            pins.administrative_dongs,
        )?,
    )
}

/// Reads a 행정동's name as its one 법정동's too (`administrative_dongs.sql`): `linkage` is
/// `silver.administrative_dong_to_legal_dong` as a relation.
fn add_administrative_dongs(connection: &duckdb::Connection, linkage: &str) -> anyhow::Result<()> {
    let contract = &lakehouse_domain::SILVER_ADM_DONG_CODE_LINKAGE;
    let rows = contract
        .current_rows_sql_template()
        .context("the 행정동 linkage keeps no versions per key")?
        .replace(
            "{columns}",
            "provider_fields_json AS f, legal_dong_code AS code",
        )
        .replace(
            "{source}",
            &with_contract_columns(connection, contract, linkage)?,
        )
        .replace("{filter}", "TRUE");
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE place_administrative AS \
             SELECT (f->>'시도명') AS sido, (f->>'시군구명') AS sigungu, (f->>'행정동명') AS dong, code \
             FROM ({rows}) WHERE code IS NOT NULL;\n{ADMINISTRATIVE_DONGS_SQL}"
        ))
        .context("DuckDB failed to read the 행정동 names")
}

/// The fixtures' stand-in for [`reference_from_current`]: the pairs over `place_code_changes`, each code
/// resolved as `silver.legal_dong_code_current` resolves it (`code_current.sql`, here as of
/// [`EVERY_RECORDED_DAY`](crate::legal_dong_code_change_stage::EVERY_RECORDED_DAY)), then
/// [`REFERENCE_SQL`].
#[cfg(test)]
pub(crate) fn reference_sql() -> anyhow::Result<String> {
    use crate::legal_dong_code_change_stage::{
        code_current_sql, pair_rows_sql, EVERY_RECORDED_DAY,
    };
    Ok(format!(
        "{}\n{}\n{}",
        pair_rows_sql("place_code_changes", "place_pair_rows"),
        code_current_sql("place_pair_rows", EVERY_RECORDED_DAY)?,
        reference()
    ))
}

/// Builds the crosswalk and the address readings (`reference.sql`) over the codes' resolution.
///
/// It reads `place_dong_names`, which the caller loaded at its own pin, and `current`: a relation of `silver.legal_dong_code_current`'s columns, each code's resolution
/// as of its run's day, the one resolution every reader reads (SSOT item 1). Adds
/// `python_values.sql`.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn reference_from_current(
    connection: &duckdb::Connection,
    current: &str,
) -> anyhow::Result<()> {
    let columns = lakehouse_domain::SILVER_LEGAL_DONG_CODE_CURRENT
        .columns
        .iter()
        .map(|column| column.name)
        .collect::<Vec<_>>()
        .join(", ");
    connection
        .execute_batch(&format!(
            "{}\nCREATE OR REPLACE TEMP TABLE code_current AS SELECT {columns} FROM {current};\n{}",
            crate::duckdb_parquet_stage::PYTHON_VALUES_SQL,
            reference(),
        ))
        .context("DuckDB failed to build the place-identity reference tables")
}

/// What the rows in `place_rows` offer and ask (`offers.sql`).
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn offers(stage: &DuckDbParquetStage) -> anyhow::Result<()> {
    stage
        .connection()
        .execute_batch(&format!("{ADDRESS_SQL}\n{OFFERS_SQL}"))
        .context("DuckDB failed to read the addresses")
}

/// How many PNUs the run asked about, and how many the served edition holds.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ParcelsRead {
    /// PNUs asked.
    pub asked: u64,
    /// Of them, served parcels.
    pub held: u64,
}

/// Reads the served parcels among `place_asked`, and the register titles and the official road
/// addresses on the roads offered.
///
/// A title names the PNU the register gives, which holds a superseded code for years after a 시도 or a
/// 시군구 changed; one the served edition does not hold is put under the served form of its code, the code
/// in force first and then the earlier ones, the lowest rank first (`place_forms`, as an asked PNU is), so
/// a road address names a served parcel.
///
/// The titles and the official addresses are those of every building that ever stood on a road
/// `place_roads` names, current rows only (the whole tables are not carried past the scan), by each
/// contract's rendered current-row query. An official lot the served edition does not hold, under any
/// form of its code, is marked so.
///
/// # Errors
/// Returns a `DuckDB` failure, the snapshot id holds a quote, or the titles keep no versions.
pub fn read_served(
    stage: &DuckDbParquetStage,
    pins: &PlacePins,
    title_contract: &LakehouseTableContract,
) -> anyhow::Result<ParcelsRead> {
    read_served_from(
        stage,
        &source(PARCEL_TABLE.as_str(), pins.parcels)?,
        &source(TITLE_TABLE.as_str(), pins.titles)?,
        &source(ROAD_ADDRESS_TABLE.as_str(), pins.road_addresses)?,
        &pins.served_snapshot_id,
        title_contract,
    )
}

/// [`read_served`] over the table references it is given.
fn read_served_from(
    stage: &DuckDbParquetStage,
    parcels: &str,
    titles: &str,
    road_addresses: &str,
    served_snapshot_id: &str,
    title_contract: &LakehouseTableContract,
) -> anyhow::Result<ParcelsRead> {
    anyhow::ensure!(
        !served_snapshot_id.contains('\''),
        "the served edition's snapshot id holds a quote"
    );
    let keys = format!(
        "mgm_bldrgst_pk IN (SELECT mgm_bldrgst_pk FROM {titles} \
         WHERE place_register_road(road_address_raw).road_name IN (SELECT road_name FROM place_roads))"
    );
    let connection = stage.connection();
    let title_rows = title_contract
        .current_rows_sql_template()
        .context("the register titles keep no versions per key")?
        .replace("{columns}", "pnu, road_address_raw")
        .replace(
            "{source}",
            &with_contract_columns(connection, title_contract, titles)?,
        )
        .replace("{filter}", &keys);
    let official_contract = &lakehouse_domain::SILVER_JUSO_ROAD_ADDRESS;
    let removal = crate::silver_changes::removal_column(official_contract)
        .context("the official road addresses mark no ended one")?;
    let official_rows = official_contract
        .current_rows_sql_template()
        .context("the official road addresses keep no versions per key")?
        .replace(
            "{columns}",
            "pnu, road_name, underground, building_main_no, building_sub_no, ended",
        )
        // An address the source ended keeps its last row, which its removal marker repeats.
        .replace(
            "{source}",
            &format!(
                "(SELECT * REPLACE (NULL AS {removal}), {removal} IS NOT NULL AS ended FROM {})",
                with_contract_columns(connection, official_contract, road_addresses)?
            ),
        )
        .replace(
            "{filter}",
            &format!(
                "road_address_management_no IN (SELECT road_address_management_no FROM {road_addresses} \
                 WHERE road_name IN (SELECT road_name FROM place_roads))"
            ),
        );
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE place_titles_read AS {title_rows};\n\
             CREATE OR REPLACE TEMP TABLE place_official_read AS {official_rows};\n\
             CREATE OR REPLACE TEMP TABLE place_lots_read AS \
               SELECT pnu FROM place_titles_read WHERE pnu IS NOT NULL UNION SELECT pnu FROM place_official_read;\n\
             CREATE OR REPLACE TEMP TABLE place_lot_forms AS \
               SELECT t.pnu, f.form10 || substr(t.pnu, 11) AS form, f.rank \
               FROM place_lots_read t \
               JOIN (SELECT code10, form10, rank FROM place_forms \
                     UNION ALL SELECT old_code, current_code, 0 FROM place_remap) f ON f.code10 = left(t.pnu, 10);\n\
             CREATE OR REPLACE TEMP TABLE place_served_read AS SELECT DISTINCT pnu FROM {parcels} \
             WHERE source_snapshot_id = '{served_snapshot_id}' AND valid_to_utc IS NULL \
               AND (pnu IN (SELECT pnu FROM place_asked) OR pnu IN (SELECT pnu FROM place_lots_read) \
                    OR pnu IN (SELECT form FROM place_lot_forms));\n\
             CREATE OR REPLACE TEMP TABLE place_parcels AS \
               SELECT pnu FROM place_served_read WHERE pnu IN (SELECT pnu FROM place_asked);\n\
             CREATE OR REPLACE TEMP TABLE place_lots_served AS \
               SELECT t.pnu, CASE WHEN s.pnu IS NOT NULL THEN t.pnu ELSE h.form END AS served_pnu \
               FROM place_lots_read t LEFT JOIN place_served_read s ON s.pnu = t.pnu LEFT JOIN ( \
                 SELECT pnu, arg_min(form, (rank, form)) AS form FROM place_lot_forms \
                 WHERE form IN (SELECT pnu FROM place_served_read) GROUP BY pnu) h ON h.pnu = t.pnu;\n\
             CREATE OR REPLACE TEMP TABLE place_titles AS \
               SELECT coalesce(l.served_pnu, t.pnu) AS pnu, t.road_address_raw, l.served_pnu IS NOT NULL AS served \
               FROM place_titles_read t LEFT JOIN place_lots_served l ON l.pnu = t.pnu;\n\
             CREATE OR REPLACE TEMP TABLE place_official AS \
               SELECT coalesce(l.served_pnu, t.pnu) AS pnu, l.served_pnu IS NOT NULL AS served, t.road_name, \
                 t.building_main_no AS road_main_no, t.building_sub_no AS road_sub_no, t.ended \
               FROM place_official_read t LEFT JOIN place_lots_served l ON l.pnu = t.pnu WHERE NOT t.underground;"
        ))
        .context("DuckDB failed to read the served parcels, the register titles and the official road addresses")?;
    let count = |table: &str| -> anyhow::Result<u64> {
        let value: i64 =
            connection.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                row.get(0)
            })?;
        Ok(u64::try_from(value)?)
    };
    Ok(ParcelsRead {
        asked: count("place_asked")?,
        held: count("place_parcels")?,
    })
}

/// Places the rows in `place_rows` (`offers.sql` then `place.sql`) as `place_result`, and returns
/// how many each grade placed (`pnu_basis`, or `unresolved:<reason>`).
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn place(
    stage: &DuckDbParquetStage,
) -> anyhow::Result<std::collections::BTreeMap<String, u64>> {
    let connection = stage.connection();
    connection
        .execute_batch(&format!("{ADDRESS_SQL}\n{OFFERS_SQL}\n{PLACE_SQL}"))
        .context("DuckDB failed to place the rows")?;
    let mut grades = connection.prepare(
        "SELECT coalesce(pnu_basis, 'unresolved:' || coalesce(pnu_unresolved_reason, 'None')), count(*) \
         FROM place_result GROUP BY 1 ORDER BY 1",
    )?;
    let found = grades
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
        })?
        .map(|row| {
            let (grade, n) = row?;
            Ok((grade, u64::try_from(n)?))
        })
        .collect::<anyhow::Result<_>>()?;
    Ok(found)
}

/// Places the rows by the `place_offers` already on the stage (`place.sql` alone), for a load
/// that makes one offer of several address columns: `place_code_result`, `place_address_result`
/// and `place_result`.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn place_offered(stage: &DuckDbParquetStage) -> anyhow::Result<()> {
    stage
        .connection()
        .execute_batch(PLACE_SQL)
        .context("DuckDB failed to place the rows")
}

/// Places each row of `input` (a relation with `_row`) by its addresses.
///
/// `cells` holds one SQL expression of `input` per address column, the first column first: the first column's 지번 PNU, else
/// the first column's road key; when no column offers either, the first reason that is not an empty
/// column. Leaves `place_address_offers(_row, jibun_pnu, legal_dong_code, road_at, reason)` and what
/// [`place_offered`] leaves; `place_rows` is `input`'s rows with no code and no address.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn place_addresses(
    stage: &DuckDbParquetStage,
    input: &str,
    cells: &[String],
    pins: &PlacePins,
    title_contract: &LakehouseTableContract,
) -> anyhow::Result<()> {
    offer_addresses(stage, input, None, cells)?;
    read_served(stage, pins, title_contract)?;
    place_offered(stage)
}

/// What each row of `input` (a relation with `_row`) offers by its code and its addresses.
///
/// `cells` are read as [`place_addresses`] reads them; `code` is an SQL expression of `input`, the PNU its source gives.
/// Leaves `place_offers`, and `place_rows` with the code: [`place_offered`] places them on the served parcels, once
/// those the run asks about are read.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn offer_addresses(
    stage: &DuckDbParquetStage,
    input: &str,
    code: Option<&str>,
    cells: &[String],
) -> anyhow::Result<()> {
    anyhow::ensure!(!cells.is_empty(), "no address column to place by");
    let code = code.unwrap_or("NULL");
    let width = cells.len();
    // One place row per address column, the columns of a row side by side.
    let offered = cells
        .iter()
        .enumerate()
        .map(|(index, cell)| {
            format!(
                "SELECT _row * {width} + {index} AS _row, CAST({code} AS VARCHAR) AS pnu, coalesce({cell}, '') AS address FROM {input}"
            )
        })
        .collect::<Vec<_>>()
        .join(" UNION ALL ");
    let connection = stage.connection();
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE place_rows AS {offered}"
    ))?;
    offers(stage)?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE place_column_offers AS SELECT * FROM place_offers;
         CREATE OR REPLACE TEMP TABLE place_address_offers AS
         SELECT _row // {width} AS _row,
                arg_min(jibun_pnu, _row) FILTER (WHERE jibun_pnu IS NOT NULL) AS jibun_pnu,
                arg_min(jibun_code, _row) FILTER (WHERE jibun_pnu IS NOT NULL) AS legal_dong_code,
                min(_row) FILTER (WHERE road_name IS NOT NULL) AS road_at,
                coalesce(arg_min(reason, _row) FILTER (WHERE reason IS NOT NULL AND reason <> 'no_address'),
                         arg_min(reason, _row) FILTER (WHERE reason IS NOT NULL)) AS reason
         FROM place_column_offers GROUP BY 1;
         CREATE OR REPLACE TEMP TABLE place_offers AS
         SELECT f._row, f.jibun_pnu, f.legal_dong_code AS jibun_code,
                CASE WHEN f.jibun_pnu IS NULL AND f.road_at IS NULL THEN f.reason END AS reason,
                r.road_sido, r.road_sigungu, r.road_name, r.road_main_no, r.road_sub_no
         FROM place_address_offers f LEFT JOIN place_column_offers r ON r._row = f.road_at;
         CREATE OR REPLACE TEMP TABLE place_rows AS SELECT _row, CAST({code} AS VARCHAR) AS pnu, NULL::VARCHAR AS address FROM {input};"
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests;
