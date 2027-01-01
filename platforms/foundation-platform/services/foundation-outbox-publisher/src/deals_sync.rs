//! The deals of the customers' edition (`sync-deals`): the standing land, commercial and factory deals ([`edition`]), which
//! the data API answers `GET /v1/deals` from. A run writes a table whole once one of the tables it is read from moved. No
//! deal is left out for its parcel: whether one was found is not looked at.
//!
//! Two of what they are read from say where: [`placed`] finds the deals on parcels inside the industrial complexes, and
//! [`mapped`] those whose lot number is whole at their parcel's point. A parcel is its place in both: a number becomes one
//! where it is read, by the documents' rules.

mod edition;
mod map;
mod mapped;
mod placed;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

use anyhow::bail;
use chrono::{TimeDelta, Utc};
use foundation_publisher_core::serving_store::edition_of;
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{
        with_contract_columns, DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG,
    },
    input_source::{InputPins, Source},
    real_transaction_placement_stage as placement,
};
use foundation_serving_files::datasets::COMPLEX_DEAL;
use foundation_shared_kernel::settings;
use serde::Deserialize;
use serde_json::{json, Value};

use crate::{
    edition_tables::{self, Behind},
    gold_versions_commit::{code_version, current_pins},
    gold_versions_support::contract as table_contract,
    search_index_contract::{copy_pin, index_contract, IndexContract, WORK_ENV},
    serving_inputs,
};

/// What a deal sold and its price of a square metre, as SQL columns: what the data API says of a deal is this.
const DEAL_PRICE: &str = include_str!("../../../config/deal-price.sql");

/// The groups of zoning a price is told by, as the data API names them.
const DEAL_ZONES: &str = include_str!("../../../config/deal-zones.json");

/// The deals that can be told: those with a 법정동, a date and a price.
const IN_A_FILE: &str =
    "legal_dong_code IS NOT NULL AND deal_date IS NOT NULL AND deal_amount_10k_krw IS NOT NULL";

/// What an answer says of a deal as its source gives it, and where and when it was.
const SAID: &str = "legal_dong_code, deal_date, deal_amount_10k_krw, land_area_m2, building_area_m2, building_type, \
                    building_use, land_use, jimok, build_year, floor, jibun_raw, share_dealing_type";

/// What is told of each deal so that no request works it out, as SQL columns: the place of its zoning's group,
/// what it sold and its price of a square metre. `land` says whether the deal is of land alone, as SQL.
fn told_of(land: &str) -> anyhow::Result<String> {
    #[derive(Deserialize)]
    struct Zone {
        words: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Zones {
        zones: Vec<Zone>,
    }
    let Zones { zones } = serde_json::from_str(DEAL_ZONES)?;
    let groups = zones.iter().enumerate().map(|(place, zone)| {
        let words = zone.words.iter();
        let has: Vec<_> = words
            .map(|word| format!("contains(land_use, '{word}')"))
            .collect();
        format!("WHEN {} THEN {place}", has.join(" OR "))
    });
    Ok(format!(
        "CASE {} ELSE {} END AS zone, {}",
        groups.collect::<Vec<_>>().join(" "),
        zones.len(),
        priced(land)
    ))
}

/// The columns of [`DEAL_PRICE`], `land` as in [`told_of`].
fn priced(land: &str) -> String {
    DEAL_PRICE.replace("@land@", land)
}

/// The tables they are read from.
fn inputs(contract: &IndexContract) -> BTreeSet<&str> {
    let alone = [
        contract.deals_by_year.source.as_str(),
        placement::LEGAL_DONG_SOURCE.as_str(),
        contract.table.as_str(),
    ];
    alone
        .into_iter()
        .chain(mapped::inputs(contract))
        .chain(placed::inputs(contract))
        .collect()
}

/// The snapshot of every one of [`inputs`], and those with the current tables' beside them. The parcels' documents are not
/// among them while they are built anew: that is a 시도 at a time, and only the deals inside the complexes wait for it.
async fn pins(
    catalog: &lakehouse_infrastructure::IcebergRestCatalog,
    contract: &IndexContract,
) -> anyhow::Result<(BTreeMap<String, i64>, InputPins)> {
    let documents = contract.deals_by_year.placed.documents.as_str();
    let mut heads = BTreeMap::new();
    for table in inputs(contract)
        .into_iter()
        .filter(|table| *table != documents)
    {
        heads.insert(table.to_owned(), copy_pin(catalog, table, "deals").await?);
    }
    let mut pins = heads.clone();
    match current_pins(catalog, &heads).await? {
        Ok(currents) => pins.extend(currents),
        Err(unbuilt) => bail!("{unbuilt}: a history is not read in its place"),
    }
    match serving_inputs::pins(catalog, &[documents]).await? {
        Ok(of_documents) => {
            heads.insert(documents.to_owned(), of_documents.of(documents)?);
            pins.extend(of_documents.0);
        }
        Err(not_yet) => println!("{documents} is not read: {not_yet:?}"),
    }
    Ok((heads, InputPins(pins)))
}

/// The columns of `table`'s contract as `source` reads it.
fn read(connection: &Connection, source: &Source<'_>, table: &str) -> anyhow::Result<String> {
    with_contract_columns(connection, table_contract(table)?, &source.of(table)?)
}

/// The marker points (`place_id`, `pnu`, `lat`, `lon`) of the places `within` keeps, as SQL.
fn points(
    connection: &Connection,
    contract: &IndexContract,
    source: &Source<'_>,
    within: &str,
) -> anyhow::Result<String> {
    let points = source.current_rows_sql(
        connection,
        table_contract(&contract.parcels.markers)?,
        &["place_id", "pnu", "marker_lat", "marker_lon"],
        within,
    )?;
    Ok(format!(
        "SELECT place_id, pnu, round(marker_lat, 6) AS lat, round(marker_lon, 6) AS lon FROM ({points})"
    ))
}

/// Leaves `deal_places` (`place_id`, `pnu`, `lat`, `lon`): each place of `place_numbers` with the number it shows and its
/// point of `points`.
fn places_at(connection: &Connection, points: &str) -> anyhow::Result<()> {
    Ok(connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE deal_places AS \
           SELECT n.place_id, n.shown_pnu AS pnu, p.lat, p.lon \
           FROM (SELECT DISTINCT place_id, shown_pnu FROM place_numbers) n JOIN ({points}) p USING (place_id);"
    ))?)
}

/// Gives the edition its tables of deals that are behind what the run reads.
///
/// # Errors
/// A setting is missing, the lakehouse or the store refuses, or a table would hold fewer deals than the last one allows.
pub async fn run() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let (heads, pins) = pins(&catalog, &contract).await?;
    let head = heads[&contract.deals_by_year.source];
    let reads = Reads {
        contract,
        heads,
        pins,
        work: settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from),
    };
    let edition = reads.give().await?;
    let summary = json!({"head": head, "edition": edition});
    println!("deals {summary}");
    if edition.is_none() {
        return edition_tables::unchanged(summary);
    }
    foundation_publisher_core::pipes::outcome("changed", Some(&summary));
    Ok(())
}

/// What a run reads: each table at its snapshot of `heads`, which `pins` holds with the current tables' beside them.
struct Reads {
    contract: IndexContract,
    heads: BTreeMap<String, i64>,
    pins: InputPins,
    work: PathBuf,
}

impl Reads {
    /// Gives the edition its tables of deals that are behind what the run reads, and says what it gave. The deals inside
    /// the complexes stay as it has them, or has them not, until every document there names its deals.
    async fn give(&self) -> anyhow::Result<Option<Value>> {
        let writer = edition_tables::writer().await?;
        let in_service = writer.in_service().await?;
        let registry = edition_of(self.heads[&self.contract.parcels.registry]);
        let mut tables = edition::tables(&self.contract, &in_service, &registry);
        tables.retain(|table| table.of.iter().all(|name| self.heads.contains_key(*name)));
        let mut behind = Behind::of(&writer, tables, &self.heads, &code_version()?).await?;
        if behind.is_empty() {
            return Ok(None);
        }
        let (told, prepared) = {
            let reads = LakehouseRead::from_env()?;
            let duck = DuckDbParquetStage::open_reading_lakehouse(&self.work, &reads)?;
            let source = Source::Pinned {
                catalog: LAKEHOUSE_CATALOG,
                pins: &self.pins,
            };
            let today = (Utc::now() + TimeDelta::hours(9)).date_naive();
            let connection = duck.connection();
            let prepared = edition::prepare(connection, &self.contract, &source, today, &|any| {
                behind.has(any)
            })?;
            if prepared.nameless {
                println!("{COMPLEX_DEAL} is not told: a document names no deal");
                behind.leave(COMPLEX_DEAL);
            }
            if behind.is_empty() {
                return Ok(None);
            }
            (behind.spool(connection, &self.work)?, prepared)
        };
        let mut given = told.put(&writer).await?;
        given["most_deals_of_a_cell"] = json!(prepared.most_of_a_cell);
        Ok(Some(given))
    }
}

#[cfg(test)]
pub mod tests {
    use foundation_publisher_silver::duckdb_parquet_stage::create_contract_table;

    use super::*;
    use crate::search_index_contract::DealYears;

    /// The deals' table, as [`Source::Local`] names it.
    const DEALS: &str = "silver_real_transaction";

    /// The tables the deals are read from, empty.
    pub fn empty_inputs(connection: &Connection, contract: &IndexContract) -> anyhow::Result<()> {
        connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
        for table in inputs(contract) {
            create_contract_table(
                connection,
                table_contract(table)?,
                &Source::Local.of(table)?,
            )?;
        }
        Ok(())
    }

    /// The source's table, with rows of `land` and `factory`.
    pub fn source(connection: &Connection, copy: &DealYears) -> anyhow::Result<()> {
        create_contract_table(connection, table_contract(&copy.source)?, DEALS)?;
        connection.execute_batch(&format!(
            "INSERT INTO {DEALS} (dataset_slug, deal_ym, row_key, legal_dong_code, deal_date, deal_amount_10k_krw, \
                                cancelled, source_snapshot_id, ingested_at_utc, row_state, pnu, jibun_raw) VALUES \
               ('{land}', '209901', 'placed', '9999910101', '2099-01-02', 1, false, '1', '2099-01-01', NULL, \
                '9999910101100010000', '1'), \
               ('{land}', '209901', 'masked', '9999910101', '2099-01-03', 2, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('{land}', '209901', 'not found', '9999910101', '2099-01-04', 3, NULL, '1', '2099-01-01', NULL, NULL, '99-9'), \
               ('{land}', '209901', 'cancelled', '9999910101', '2099-01-05', 4, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('{land}', '209901', 'cancelled', '9999910101', '2099-01-05', 4, true, '2', '2099-01-02', NULL, NULL, '9*'), \
               ('{land}', '209901', 'gone', '9999910101', '2099-01-06', 6, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('{land}', '209901', 'gone', '9999910101', '2099-01-06', 6, false, '2', '2099-01-02', 'removed', NULL, '9*'), \
               ('{land}', '209901', 'no dong', NULL, '2099-01-07', 7, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('{land}', '209812', 'year before', '9999910101', '2098-12-31', 8, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('{factory}', '209901', 'factory', '9999910101', '2099-01-08', 9, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('another', '209901', 'other', '9999910101', '2099-01-09', 10, false, '1', '2099-01-01', NULL, NULL, '9*');",
            land = copy.kinds["land"],
            factory = copy.kinds["factory"],
        ))?;
        Ok(())
    }

    #[test]
    fn a_deal_is_priced_over_what_it_sold() -> anyhow::Result<()> {
        let cases: Value =
            serde_json::from_str(include_str!("../../../config/deal-price-cases.json"))?;
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE deals (kind VARCHAR, building_type VARCHAR, share_dealing_type VARCHAR, \
                deal_amount_10k_krw BIGINT, land_area_m2 DOUBLE, building_area_m2 DOUBLE);",
        )?;
        for case in cases["cases"].as_array().into_iter().flatten() {
            let word = |name: &str| case[name].as_str();
            connection.execute("DELETE FROM deals", [])?;
            connection.execute(
                "INSERT INTO deals VALUES (?, ?, ?, ?, ?, ?)",
                foundation_publisher_silver::duckdb::params![
                    word("kind"),
                    word("building_type"),
                    word("share_dealing_type"),
                    case["deal_amount_10k_krw"].as_i64(),
                    case["land_area_m2"].as_f64(),
                    case["building_area_m2"].as_f64()
                ],
            )?;
            let found: (Option<String>, Option<String>, Option<f64>) = connection.query_row(
                &format!(
                    "SELECT sold, price_basis, price_10k_krw_per_m2 FROM (SELECT {} FROM deals)",
                    priced("kind = 'land'")
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            assert_eq!(
                (found.0.as_deref(), found.1.as_deref(), found.2),
                (
                    word("sold"),
                    word("price_basis"),
                    case["price_10k_krw_per_m2"].as_f64()
                ),
                "{}",
                case["case"]
            );
        }
        Ok(())
    }
}
