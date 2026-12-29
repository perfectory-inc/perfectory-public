//! Which closings a Gold's documents leave out, as a bake asks before it publishes them.
//!
//! Apart from the lane that writes the closings (public_closing_lane.rs), whose code no bake's version counts.

use std::path::Path;

use anyhow::Context as _;
use foundation_publisher_core::by_pnu_gateway_contract::ByPnuLane;
use foundation_publisher_silver::{
    closed_sales,
    duckdb_parquet_stage::{table_at, with_contract_columns, DuckDbParquetStage, LakehouseRead},
    silver_load_pass::head,
};
use lakehouse_domain::{LakehouseTableContract, SILVER_PUBLIC_CLOSING};
use lakehouse_infrastructure::{reader_tag, SnapshotPin};
use serde::Deserialize;

/// The closings a Gold leaves out.
pub(crate) struct LeftOut {
    /// Every closing up to this one.
    pub(crate) through: i64,
    /// The last there is.
    pub(crate) last: i64,
}

/// A row of [`last_sql`].
#[derive(Deserialize)]
pub(crate) struct Last {
    pub(crate) revision: i64,
}

/// The last revision of the closings' `rows`, 0 of none.
pub(crate) fn last_sql(rows: &str) -> String {
    format!("SELECT coalesce(max(revision), 0) AS revision FROM {rows}")
}

/// The closings the snapshot `gold` of `lane`'s Gold leaves out; `None` for a lane whose documents hold no sale.
pub(crate) async fn left_out(
    lane: ByPnuLane,
    gold: i64,
    work: &Path,
) -> anyhow::Result<Option<LeftOut>> {
    if closed_sales::left_out_sql(lane, "documents", "closings").is_none() {
        return Ok(None);
    }
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let Some(newest) = head(&catalog, SILVER_PUBLIC_CLOSING.table_name).await? else {
        return Ok(Some(LeftOut {
            through: 0,
            last: 0,
        }));
    };
    let stage = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let rows = |table: &LakehouseTableContract, pin: SnapshotPin| -> anyhow::Result<String> {
        let at = table_at(table.table_name.as_str(), pin)?;
        with_contract_columns(stage.connection(), table, &at)
    };
    let table = lane.gold();
    let documents = table
        .current_row_latest()
        .context("a sale lane's Gold keeps no newest row per key")?
        .current_rows_sql(
            &rows(table, SnapshotPin::tagged(gold, reader_tag!("served-")))?,
            &["*"],
            "TRUE",
        );
    let closings = rows(&SILVER_PUBLIC_CLOSING, SnapshotPin::head(newest))?;
    let sql = closed_sales::left_out_sql(lane, &format!("({documents})"), &closings)
        .context("the lane holds no sale")?;
    let one = |sql: &str| -> anyhow::Result<i64> {
        let rows = stage.json_rows(sql)?;
        let row = rows.first().context("DuckDB counted no revision")?;
        Ok(serde_json::from_str::<Last>(row)?.revision)
    };
    Ok(Some(LeftOut {
        through: one(&sql)?,
        last: one(&last_sql(&closings))?,
    }))
}
