//! The deals of the customers' edition (`edition_tables`), four tables of them: every standing deal once under the 법정동
//! code in force, those inside the industrial complexes, those of each square of the map, and the finished answers of what
//! the regions sold for. The data API works a 법정동's or a complex's figures out of the deals asked for alone
//! (`foundation_contracts::deals`).
//!
//! The first is of nothing of a parcel's, so the edition in service has each day's deals while another is built. The
//! others lie on parcels, and are of the edition of the registry the run read.

use chrono::NaiveDate;
use foundation_contracts::deals::DealKind;
use foundation_publisher_silver::{duckdb::Connection, input_source::Source};
use foundation_serving_files::{
    datasets::{COMPLEX_DEAL, DEAL, DEAL_CELL, DEAL_REGIONS},
    write::Cut,
};

use super::{map, mapped, placed, read, told_of, IN_A_FILE, SAID};
use crate::{
    edition_tables::{Count, Says, Table},
    gold_versions_support::contract as table_contract,
    search_index_contract::IndexContract,
    search_name_index_sync::tables::{moved_into, named_into},
};

const COMPLEX_DEALS_SQL: &str = include_str!("complex_deals.sql");

/// What the service reads of a deal: what it sold and for how much, by which the figures are worked out, and what a list
/// shows of it.
const TOLD: &str = "zone::BIGINT AS zone, sold, price_10k_krw_per_m2, \
                    CASE WHEN building_area_m2 > 0 THEN deal_amount_10k_krw / building_area_m2 END \
                      AS price_10k_krw_per_building_m2, \
                    price_basis, jibun_raw, deal_amount_10k_krw::BIGINT AS deal_amount_10k_krw, land_area_m2, \
                    building_area_m2, building_type, building_use, land_use, jimok, build_year::BIGINT AS build_year, \
                    floor, share_dealing_type";

/// A question is of one 법정동 and kind: those of a 읍면동 lie together.
const DEALS: Cut = Cut {
    group: 8,
    rows_a_block: 1_024,
};
/// A question is of one complex, or of the few it is drawn by.
const COMPLEX_DEALS: Cut = Cut {
    group: 0,
    rows_a_block: 1_024,
};
/// A question is of one square, whose row is its whole answer: those of a column of the map lie together.
const CELLS: Cut = Cut {
    group: 5,
    rows_a_block: 8,
};

/// The tables, told of what [`prepare`] leaves.
pub(super) fn tables<'a>(
    contract: &'a IndexContract,
    in_service: &'a str,
    registry: &'a str,
) -> Vec<Table<'a>> {
    let source = contract.deals_by_year.source.as_str();
    let count = |what: &str, query| Count {
        what: what.to_owned(),
        of: source,
        query,
    };
    let of_each = DealKind::ALL.map(|kind| {
        let sold = format!(
            "SELECT count(*) FROM sold_deals WHERE substr(key, 9, 1) = '{}'",
            kind.letter()
        );
        count(kind.name(), sold)
    });
    let on_parcels = [&[source][..], &mapped::inputs(contract)].concat();
    let table = |dataset, edition, of, counts, says| {
        let newest = DealKind::ALL.map(|kind| (kind.source(), newest_sql(kind)));
        Table {
            dataset,
            edition,
            of,
            from: newest.into(),
            counts,
            says,
        }
    };
    vec![
        table(
            DEAL,
            in_service,
            vec![source, &contract.regions.codes],
            of_each.into(),
            Says::Rows(
                DEALS,
                "SELECT * EXCLUDE (deal_date, legal_dong_code, row_key) FROM sold_deals \
                 ORDER BY key, legal_dong_code, row_key"
                    .to_owned(),
            ),
        ),
        table(
            COMPLEX_DEAL,
            registry,
            placed::inputs(contract).to_vec(),
            Vec::new(),
            Says::Rows(
                COMPLEX_DEALS,
                "SELECT * FROM complex_deals ORDER BY key, code, nth".to_owned(),
            ),
        ),
        table(
            DEAL_CELL,
            registry,
            on_parcels.clone(),
            vec![count(
                "on a parcel",
                "SELECT count(lat) FROM mapped_rows".to_owned(),
            )],
            Says::Rows(
                CELLS,
                "SELECT key, answer FROM deal_cells ORDER BY key".to_owned(),
            ),
        ),
        table(
            DEAL_REGIONS,
            registry,
            [&on_parcels[..], &[contract.table.as_str()]].concat(),
            Vec::new(),
            Says::Answers(map::regions),
        ),
    ]
}

/// The day of the newest contract of `kind`, as SQL: none when it is over a year old.
pub(super) fn newest_sql(kind: DealKind) -> String {
    format!(
        "SELECT max(day) FROM newest_deals WHERE letter = '{}'",
        kind.letter()
    )
}

/// The letter of a deal's `kind` in the keys, as SQL.
fn letter_sql() -> String {
    let letters =
        DealKind::ALL.map(|kind| format!("WHEN '{}' THEN '{}'", kind.name(), kind.letter()));
    format!("CASE kind {} END", letters.join(" "))
}

/// What [`prepare`] found.
#[derive(Debug, Default, PartialEq, Eq)]
pub(super) struct Prepared {
    /// A document of the parcels inside the complexes names no deal, and nothing is left of those deals.
    pub(super) nameless: bool,
    /// How many deals the square with the most has; none when the squares are not behind.
    pub(super) most_of_a_cell: Option<i64>,
}

/// Leaves what the queries of [`tables`] read, of those alone that are `behind` (asked of several: any of them). The newest
/// contract of each kind is looked for up to the day `today`.
pub(super) fn prepare(
    connection: &Connection,
    contract: &IndexContract,
    source: &Source<'_>,
    today: NaiveDate,
    behind: &dyn Fn(&[&str]) -> bool,
) -> anyhow::Result<Prepared> {
    let mut prepared = Prepared::default();
    moved_into(
        connection,
        &read(connection, source, &contract.regions.codes)?,
    )?;
    sold_into(connection, contract, source)?;
    connection.execute_batch(&format!(
        "CREATE TEMP TABLE newest_deals AS \
           SELECT substr(key, 9, 1) AS letter, max(deal_date)::VARCHAR AS day FROM sold_deals \
           WHERE deal_date BETWEEN DATE '{today}' - 365 AND DATE '{today}' GROUP BY letter;"
    ))?;
    if behind(&[COMPLEX_DEAL]) {
        prepared.nameless = !placed::into(connection, contract, source)?;
        if !prepared.nameless {
            connection.execute_batch(
                &COMPLEX_DEALS_SQL
                    .replace("@letter@", &letter_sql())
                    .replace("@told@", TOLD),
            )?;
        }
    }
    if !behind(&[DEAL_CELL, DEAL_REGIONS]) {
        return Ok(prepared);
    }
    mapped::rows_into(connection, contract, source)?;
    named_into(connection, source, contract)?;
    prepared.most_of_a_cell = Some(map::cells_into(connection)?);
    Ok(prepared)
}

/// Leaves `sold_deals`: the `key` of each standing deal and what is told of it. One kind at a time: the current rows of
/// eleven million land deals are ranked at once.
fn sold_into(
    connection: &Connection,
    contract: &IndexContract,
    source: &Source<'_>,
) -> anyhow::Result<()> {
    let copy = &contract.deals_by_year;
    let mut into = "CREATE OR REPLACE TEMP TABLE sold_deals AS";
    for kind in DealKind::ALL {
        let current = source.current_rows_sql(
            connection,
            table_contract(&copy.source)?,
            &[SAID, "row_key", "cancelled"],
            &format!("dataset_slug = '{}'", copy.kinds[kind.name()]),
        )?;
        connection.execute_batch(&format!(
            "{into} SELECT left(code, 8) || '{letter}' || right(code, 2) || strftime(deal_date, '%Y%m%d') AS key, \
                    {TOLD}, deal_date, legal_dong_code, row_key \
             FROM (SELECT d.*, coalesce(m.now, d.legal_dong_code) AS code, {told} \
                   FROM ({current}) d LEFT JOIN moved m ON m.code = d.legal_dong_code \
                   WHERE NOT coalesce(cancelled, false) AND {IN_A_FILE});",
            letter = kind.letter(),
            told = told_of(&(kind == DealKind::Land).to_string())?,
        ))?;
        into = "INSERT INTO sold_deals";
    }
    Ok(())
}

#[cfg(test)]
mod tests;
