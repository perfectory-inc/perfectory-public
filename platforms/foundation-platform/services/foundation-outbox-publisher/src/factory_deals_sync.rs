//! The factory deals file (`sync-factory-deals`): the standing deals of factories and warehouses by the 법정동 in
//! force, a `DuckDB` file of its own in the work store, which the data API answers `GET /v1/factory-deals` from.
//!
//! Beside the index lane's copy and not in it: the deals move every day the source gives new ones, and the copy holds
//! the nation's parcels, places and roads, which that day leaves as they were. A run writes the file when the snapshots
//! it is written from moved or a code change asks it whole, and a running data API task takes it by itself.

use std::path::{Path, PathBuf};

use anyhow::Context as _;
use foundation_outbox::object_storage::DEAL_COPY;
use foundation_publisher_core::code_change;
use foundation_publisher_silver::duckdb::Connection;
use foundation_publisher_silver::duckdb_parquet_stage::{
    table_at, with_contract_columns, DuckDbParquetStage, LakehouseRead,
};
use foundation_shared_kernel::settings;
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::{
    gold_versions_support::contract as table_contract,
    search_name_index_sync::{
        beside_the_last, copy_pin, index_contract, serving_store, DealCopy, WORK_ENV,
    },
};

/// The snapshots the file is written from: the real transactions' and the code-current table's.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
struct Heads {
    deals: i64,
    codes: i64,
}

/// What the file's record says about it.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct DealsAbout {
    pub deals: usize,
    heads: Heads,
}

/// Writes the file of every 시도 when it is behind its tables.
///
/// # Errors
/// A setting is missing, the lakehouse or the work store refuses, or the file would hold fewer deals than the last one
/// allows.
pub async fn run() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let (copy, regions) = (&contract.deals, &contract.regions);
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let heads = Heads {
        deals: copy_pin(&catalog, &copy.source, "factory deals").await?,
        codes: copy_pin(&catalog, &regions.codes, "region moves").await?,
    };
    let store = serving_store::<DealsAbout>(&[], DEAL_COPY).await?;
    let last = store.record().await?;
    if !code_change::whole(code_change::rebuild()?.as_deref())
        && last.as_ref().is_some_and(|last| last.about.heads == heads)
    {
        println!("factory-deals {}", json!({"heads": heads, "copy": null}));
        foundation_publisher_core::pipes::outcome("unchanged", Some(&json!({"heads": heads})));
        return Ok(());
    }
    let work = settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from);
    let path = work.join(&contract.serving_files.deals);
    let deals = {
        let duck = DuckDbParquetStage::open_reading_lakehouse(&work, &LakehouseRead::from_env()?)?;
        let connection = duck.connection();
        let pinned = |table: &str, head: i64| -> anyhow::Result<String> {
            let at = table_at(table, lakehouse_infrastructure::SnapshotPin::head(head))?;
            with_contract_columns(connection, table_contract(table)?, &at)
        };
        write_file(
            connection,
            copy,
            &pinned(&copy.source, heads.deals)?,
            &pinned(&regions.codes, heads.codes)?,
            &regions.current_status,
            &path,
        )?
    };
    let beside = beside_the_last(&[(
        "deals",
        copy.source.as_str(),
        deals,
        last.as_ref().map(|last| last.about.deals),
    )])?;
    let key = store
        .publish(&path, DealsAbout { deals, heads }, last.as_ref())
        .await?;
    let summary = json!({"heads": heads, "deals": deals, "beside_the_last": beside, "copy": key});
    println!("factory-deals {summary}");
    foundation_publisher_core::pipes::outcome("changed", Some(&summary));
    Ok(())
}

/// The file at `path`, of every standing deal of the data set in `source`, by the 법정동 in force its code became (the
/// rows of `codes` of status `moved`), the newest first in each. Returns how many.
pub fn write_file(
    connection: &Connection,
    copy: &DealCopy,
    source: &str,
    codes: &str,
    moved: &str,
    path: &Path,
) -> anyhow::Result<usize> {
    let _ = std::fs::remove_file(path);
    // Smaller row groups than DuckDB's 122,880: a request reads the deals of a few 법정동.
    connection.execute_batch(&format!(
        "ATTACH '{}' AS deal_copy (ROW_GROUP_SIZE 16384);",
        path.to_string_lossy().replace('\'', "''")
    ))?;
    let current = table_contract(&copy.source)?
        .current_rows_sql_template()
        .with_context(|| format!("{} keeps no versions per key", copy.source))?
        .replace(
            CURRENT_ROWS_COLUMNS,
            "legal_dong_code, deal_date, deal_amount_10k_krw, land_area_m2, building_area_m2, building_type, \
             building_use, land_use, build_year, floor, jibun_raw, share_dealing_type, cancelled, row_key",
        )
        .replace(CURRENT_ROWS_SOURCE, source)
        .replace(
            CURRENT_ROWS_FILTER,
            &format!("dataset_slug = '{}'", copy.dataset_slug),
        );
    let target = format!("deal_copy.{}", copy.table);
    connection.execute_batch(&format!(
        "CREATE TABLE {target} AS \
           SELECT coalesce(m.current_code, d.legal_dong_code) AS code, d.deal_date, d.deal_amount_10k_krw, \
                  d.land_area_m2, d.building_area_m2, d.building_type, d.building_use, d.land_use, d.build_year, \
                  d.floor, d.jibun_raw, d.share_dealing_type \
           FROM ({current}) d LEFT JOIN {codes} m ON m.code = d.legal_dong_code AND m.status = '{moved}' \
           WHERE NOT coalesce(d.cancelled, false) AND d.legal_dong_code IS NOT NULL AND d.deal_date IS NOT NULL \
             AND d.deal_amount_10k_krw IS NOT NULL \
           ORDER BY code, d.deal_date DESC, d.row_key;"
    ))?;
    let deals: i64 =
        connection.query_row(&format!("SELECT count(*) FROM {target}"), [], |row| {
            row.get(0)
        })?;
    connection.execute_batch("DETACH deal_copy;")?;
    Ok(usize::try_from(deals)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deal_is_copied_by_its_newest_word_under_the_dong_in_force() -> anyhow::Result<()> {
        let contract = index_contract()?;
        let connection = Connection::open_in_memory()?;
        let columns = table_contract(&contract.deals.source)?
            .columns
            .iter()
            .map(|column| match column.name {
                "deal_date" => "deal_date DATE".to_owned(),
                "deal_amount_10k_krw" => "deal_amount_10k_krw BIGINT".to_owned(),
                "cancelled" => "cancelled BOOLEAN".to_owned(),
                name => format!("{name} VARCHAR"),
            })
            .collect::<Vec<_>>()
            .join(", ");
        connection.execute_batch(&format!(
            "CREATE TABLE deals ({columns}); \
             INSERT INTO deals (dataset_slug, deal_ym, row_key, legal_dong_code, deal_date, deal_amount_10k_krw, \
                                cancelled, source_snapshot_id, ingested_at_utc, row_state) VALUES \
               ('{slug}', '209901', 'a', '9999910101', '2099-01-02', 100, false, '1', '2099-01-01', NULL), \
               ('{slug}', '209901', 'b', '9999920100', '2099-01-03', 200, false, '1', '2099-01-01', NULL), \
               ('{slug}', '209901', 'c', '9999910101', '2099-01-04', 300, false, '1', '2099-01-01', NULL), \
               ('{slug}', '209901', 'c', '9999910101', '2099-01-04', 300, true, '2', '2099-01-02', NULL), \
               ('{slug}', '209901', 'd', '9999910101', '2099-01-05', 400, false, '1', '2099-01-01', NULL), \
               ('{slug}', '209901', 'd', '9999910101', '2099-01-05', 400, false, '2', '2099-01-02', 'removed'), \
               ('another', '209901', 'e', '9999910101', '2099-01-06', 500, false, '1', '2099-01-01', NULL); \
             CREATE TABLE moves AS SELECT * FROM (VALUES \
               ('9999920100', '9999910101', 'current'), ('9999910101', NULL, 'split')) AS t(code, current_code, status);",
            slug = contract.deals.dataset_slug,
        ))?;
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("deals.duckdb");
        let written = write_file(
            &connection,
            &contract.deals,
            "deals",
            "moves",
            "current",
            &path,
        )?;
        assert_eq!(written, 2);
        let copied = Connection::open(&path)?
            .prepare(&format!(
                "SELECT concat_ws(' ', code, deal_amount_10k_krw) FROM {}",
                contract.deals.table
            ))?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        assert_eq!(
            copied,
            ["9999910101 200", "9999910101 100"],
            "a cancelled, a removed and another data set's deal are not copied"
        );
        Ok(())
    }
}
