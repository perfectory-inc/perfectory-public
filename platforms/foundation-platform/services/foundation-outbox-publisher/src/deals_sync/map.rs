//! What a map draws of the deals, worked out for the customers' edition: the answer of each square of zoom 14, and those of
//! what the 시군구 and the 읍면동 sold for in the last year.

use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
};

use chrono::{Months, NaiveDate};
use foundation_contracts::deals::{
    first_day, regions_key, unit_price, whole_price, whole_price_by_building, DealCell, DealKind,
    DealRegionLevel, DealRegionsResponse, RegionDeals, SoldDeal, SoldPart, ZoneGroup, OF_A_CELL,
};
use foundation_publisher_silver::duckdb::{params, Connection};
use serde::de::DeserializeOwned;

use super::edition::newest_sql;
use crate::{edition_tables::finish, search_name_index_sync::tables::REGIONS};

/// Leaves `deal_cells` (`key`, `answer`): the newest [`OF_A_CELL`] deals of each square with one in `mapped_rows`. Says how
/// many the square with the most has.
pub(super) fn cells_into(connection: &Connection) -> anyhow::Result<i64> {
    // By all that is said of a deal: two that are still alike are the same line, whichever comes first.
    let told = "deal_amount_10k_krw DESC, kind, price_10k_krw_per_m2, sold, price_basis";
    connection.execute_batch("CREATE TEMP TABLE deal_cells (key VARCHAR, answer VARCHAR);")?;
    let mut query = connection.prepare(&format!(
        "SELECT printf('%05d%05d', x, y) AS key, pnu, place_id, lat, lon, kind, deal_date::VARCHAR, deal_amount_10k_krw, \
                sold, price_10k_krw_per_m2, price_basis, count(*) OVER (PARTITION BY x, y) AS of_the_cell \
         FROM (SELECT *, {priced} FROM mapped_rows WHERE lat IS NOT NULL) \
         QUALIFY row_number() OVER (PARTITION BY x, y ORDER BY deal_date DESC, pnu, {told}) <= {OF_A_CELL} \
         ORDER BY key, pnu, deal_date DESC, {told}",
        priced = super::priced("kind = 'land'"),
    ))?;
    let mut answers = connection.appender("deal_cells")?;
    let (mut key, mut answer, mut most) = (String::new(), DealCell::default(), 0);
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        let (of, pnu): (String, String) = (row.get(0)?, row.get(1)?);
        if of != key {
            if !key.is_empty() {
                answers.append_row(params![key, serde_json::to_string(&answer)?])?;
            }
            (key, answer) = (of, DealCell::default());
        }
        let (parcels, deals) = (&mut answer.parcels, &mut answer.deals);
        if parcels.pnu.last() != Some(&pnu) {
            parcels.pnu.push(pnu);
            parcels.place_id.push(row.get(2)?);
            parcels.lat.push(row.get(3)?);
            parcels.lon.push(row.get(4)?);
            parcels.deal_count.push(0);
        }
        if let Some(count) = parcels.deal_count.last_mut() {
            *count += 1;
        }
        deals.kind.push(named(row.get(5)?)?);
        deals.deal_date.push(row.get(6)?);
        deals.amount_10k_krw.push(row.get(7)?);
        deals.sold.push(named(row.get(8)?)?);
        deals.price_10k_krw_per_m2.push(row.get(9)?);
        deals.price_basis.push(named(row.get(10)?)?);
        // Only the deals whose whole lot number the source gives are here yet.
        deals.estimated.push(false);
        let of_the_cell: i64 = row.get(11)?;
        answer.left_out_deal_count = (of_the_cell - OF_A_CELL).max(0);
        most = most.max(of_the_cell);
    }
    if !key.is_empty() {
        answers.append_row(params![key, serde_json::to_string(&answer)?])?;
    }
    answers.flush()?;
    Ok(most)
}

/// The value of this name.
fn named<T: DeserializeOwned>(name: Option<String>) -> anyhow::Result<T> {
    Ok(serde_json::from_value(name.into())?)
}

/// Leaves in `folder` what the regions of each level sold for of each kind.
pub(super) fn regions(connection: &Connection, folder: &Path) -> anyhow::Result<()> {
    for kind in DealKind::ALL {
        for level in DealRegionLevel::ALL {
            let answer = by_region(connection, kind, level)?;
            finish(folder, &regions_key(kind, level), &answer)?;
        }
    }
    Ok(())
}

/// The deals of `kind` by the regions of `level`, of the year to the newest contract: counted in `sold_deals`, and in
/// `mapped_rows` those on a parcel.
fn by_region(
    connection: &Connection,
    kind: DealKind,
    level: DealRegionLevel,
) -> anyhow::Result<DealRegionsResponse> {
    let to: Option<String> = connection.query_row(&newest_sql(kind), [], |row| row.get(0))?;
    let mut answer = DealRegionsResponse {
        kind,
        level,
        from: None,
        to: to.clone(),
        regions: Vec::new(),
    };
    let Some(to) = to else {
        return Ok(answer);
    };
    let from = first_day(to.parse()?, Months::new(12)).to_string();
    let digits = level.digits();
    let of_year = format!("deal_date BETWEEN DATE '{from}' AND DATE '{to}'");

    let mut sold: BTreeMap<String, Vec<SoldDeal>> = BTreeMap::new();
    let mut query = connection.prepare(&format!(
        "SELECT left(key, {digits}), zone, sold, price_10k_krw_per_m2, price_10k_krw_per_building_m2 FROM sold_deals \
         WHERE substr(key, 9, 1) = '{}' AND {of_year}",
        kind.letter()
    ))?;
    let mut rows = query.query([])?;
    while let Some(row) = rows.next()? {
        sold.entry(row.get(0)?).or_default().push(SoldDeal {
            // Every one is of the year: no figure here looks at its day.
            day: NaiveDate::default(),
            zone: ZoneGroup::at(row.get(1)?),
            sold: SoldPart::of(&row.get::<_, String>(2)?),
            price_10k_krw_per_m2: row.get(3)?,
            price_10k_krw_per_building_m2: row.get(4)?,
        });
    }
    let placed: HashMap<String, i64> = connection
        .prepare(&format!(
            "SELECT left(coalesce(m.now, d.legal_dong_code), {digits}) AS region, count(*) \
             FROM mapped_rows d LEFT JOIN moved m ON m.code = d.legal_dong_code \
             WHERE lat IS NOT NULL AND kind = '{}' AND {of_year} GROUP BY region",
            kind.name()
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<_, _>>()?;
    let mut regions = connection.prepare(&format!(
        "SELECT left(key, {digits}), name, lat, lon FROM ({REGIONS}) WHERE right(key, {}) = repeat('0', {0}) ORDER BY key",
        10 - digits
    ))?;
    let mut regions = regions.query([])?;
    while let Some(row) = regions.next()? {
        let code: String = row.get(0)?;
        let Some(deals) = sold.get(&code) else {
            continue;
        };
        let (zone, land) = of_one_zoning(kind, deals);
        answer.regions.push(RegionDeals {
            name: row.get(1)?,
            lat: row.get(2)?,
            lon: row.get(3)?,
            deal_count: i64::try_from(deals.len())?,
            whole_price: whole_price(land),
            zone,
            whole_price_by_building: whole_price_by_building(deals),
            unit_price: unit_price(deals),
            placed_deal_count: placed.get(&code).copied().unwrap_or_default(),
            code,
        });
    }
    answer.from = Some(from);
    Ok(answer)
}

/// Those of `deals` whose price over their land is told together: of land, the ones of the zoning that sold most, the first
/// of as many, which is not that of no zoning.
fn of_one_zoning(kind: DealKind, deals: &[SoldDeal]) -> (Option<ZoneGroup>, Vec<&SoldDeal>) {
    if kind != DealKind::Land {
        return (None, deals.iter().collect());
    }
    let mut most = (0, None, Vec::new());
    for zone in ZoneGroup::PLACES {
        let of_zone: Vec<_> = deals.iter().filter(|deal| deal.zone == zone).collect();
        let priced = whole_price(of_zone.iter().copied()).deal_count;
        if zone != ZoneGroup::Other && priced > most.0 {
            most = (priced, Some(zone), of_zone);
        }
    }
    (most.1, most.2)
}

#[cfg(test)]
mod tests {
    use serde_json::Value;

    use super::*;

    /// A square's answer, of deals that differ by their price of a square metre alone: `rows` are its column, how many, and
    /// whether the dearest lies first.
    fn cells(rows: &[(i64, i64, bool)]) -> anyhow::Result<(i64, Vec<Value>)> {
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE mapped_rows (x INTEGER, y INTEGER, pnu VARCHAR, place_id VARCHAR, lat DOUBLE, lon DOUBLE, \
               kind VARCHAR, deal_date DATE, deal_amount_10k_krw BIGINT, land_area_m2 DOUBLE, building_area_m2 DOUBLE, \
               building_type VARCHAR, share_dealing_type VARCHAR);",
        )?;
        for (x, deals, dearest_first) in rows {
            let order = if *dearest_first { "DESC" } else { "ASC" };
            connection.execute_batch(&format!(
                "INSERT INTO mapped_rows SELECT {x}, 2, '9999910100100010000', 'a', 36.123, 127.123, 'factory', \
                   DATE '2099-06-01', 100, NULL, 100.0 / n, '집합', NULL FROM range(1, {deals} + 1) AS t(n) ORDER BY n {order}"
            ))?;
        }
        let most = cells_into(&connection)?;
        let answers = connection
            .prepare("SELECT answer FROM deal_cells ORDER BY key")?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let answers = answers.iter().map(|answer| serde_json::from_str(answer));
        Ok((most, answers.collect::<Result<_, _>>()?))
    }

    #[test]
    fn a_square_is_told_in_one_order_however_its_rows_lie() -> anyhow::Result<()> {
        let (most, answers) = cells(&[(1, 8, false), (2, 8, true)])?;
        assert_eq!(most, 8);
        let prices = &answers[0]["deals"]["price_10k_krw_per_m2"];
        assert_eq!(prices[0], 1.0);
        assert_eq!(answers[0], answers[1]);
        Ok(())
    }

    #[test]
    fn a_square_of_too_many_deals_says_how_many_it_leaves_out() -> anyhow::Result<()> {
        let (most, answers) = cells(&[(1, OF_A_CELL + 3, false)])?;
        assert_eq!(most, OF_A_CELL + 3);
        assert_eq!(answers[0]["left_out_deal_count"], 3);
        let listed = answers[0]["deals"]["kind"].as_array().map(Vec::len);
        assert_eq!(listed, usize::try_from(OF_A_CELL).ok());
        Ok(())
    }

    /// Two 동 of land: in one 녹지 sold more than 공업, in the other as much, and a deal without a zoning in both.
    #[test]
    fn land_is_priced_of_the_one_zoning_that_sold_most() {
        let sold = |zone, price, sold, times| {
            let deal = SoldDeal {
                day: NaiveDate::default(),
                zone,
                sold,
                price_10k_krw_per_m2: Some(price),
                price_10k_krw_per_building_m2: None,
            };
            vec![deal; times]
        };
        let (green, industrial) = (ZoneGroup::Green, ZoneGroup::Industrial);
        let whole = SoldPart::Whole;
        for (deals, zone, priced) in [
            (
                [
                    sold(green, 3.0, whole, 6),
                    sold(industrial, 90.0, whole, 5),
                    sold(industrial, 90.0, SoldPart::Share, 9),
                    sold(ZoneGroup::Other, 500.0, whole, 9),
                ]
                .concat(),
                Some(green),
                (6, Some(3.0)),
            ),
            (
                [sold(green, 3.0, whole, 5), sold(industrial, 90.0, whole, 5)].concat(),
                Some(industrial),
                (5, Some(90.0)),
            ),
            (sold(ZoneGroup::Other, 500.0, whole, 5), None, (0, None)),
        ] {
            let (of, deals_of) = of_one_zoning(DealKind::Land, &deals);
            let price = whole_price(deals_of);
            assert_eq!(of, zone);
            assert_eq!((price.deal_count, price.median_10k_krw_per_m2), priced);
        }
    }
}
