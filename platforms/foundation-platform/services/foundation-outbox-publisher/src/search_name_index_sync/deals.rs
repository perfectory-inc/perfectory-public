//! The factory deals of every 법정동, in the data API's copy.

use anyhow::Context as _;
use foundation_publisher_silver::duckdb::Connection;
use lakehouse_domain::{CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE};

use super::{table_contract, DealCopy};

/// `target`: every standing deal of the data set in `source`, by the 법정동 in force its code became (the region moves
/// `moves` of status `moved`), the newest first in each.
pub(super) fn write(
    connection: &Connection,
    copy: &DealCopy,
    source: &str,
    moves: &str,
    moved: &str,
    target: &str,
) -> anyhow::Result<()> {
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
    connection.execute_batch(&format!(
        "CREATE TABLE {target} AS \
           SELECT coalesce(m.current_code, d.legal_dong_code) AS code, d.deal_date, d.deal_amount_10k_krw, \
                  d.land_area_m2, d.building_area_m2, d.building_type, d.building_use, d.land_use, d.build_year, \
                  d.floor, d.jibun_raw, d.share_dealing_type \
           FROM ({current}) d LEFT JOIN {moves} m ON m.code = d.legal_dong_code AND m.status = '{moved}' \
           WHERE NOT coalesce(d.cancelled, false) AND d.legal_dong_code IS NOT NULL AND d.deal_date IS NOT NULL \
             AND d.deal_amount_10k_krw IS NOT NULL \
           ORDER BY code, d.deal_date DESC, d.row_key;"
    ))?;
    Ok(())
}
