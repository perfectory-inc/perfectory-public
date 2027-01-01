//! The tables of the customers' edition this lane gives beside the index (`edition_tables`), each the nation's: the
//! regions in force and the codes no longer in force, the boundaries of the industrial complexes and the 법정동 their
//! deals are shown of, and the building numbers of the roads.
//!
//! Each is made again once what it is read from moved, and nothing is read for the others: a day of new names reads no
//! parcel.

use std::path::Path;

use anyhow::Context as _;
use foundation_publisher_core::serving_store::edition_of;
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{
        with_contract_columns, DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG,
    },
    input_source::Source,
    place_door::other_codes_sql,
    place_id_join::regions_held,
};
use foundation_serving_files::{
    datasets::{COMPLEX_EDGE, COMPLEX_REGION, OTHER_CODE, REGION, REGION_MOVE, ROAD_ADDRESS},
    write::Cut,
};
use foundation_shared_kernel::pnu::sidos_range;
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use super::{
    code_parts, complexes, parcels_have_points, road_addresses, table_contract, write_roads,
    IndexContract, PLACE_PART_DIGITS,
};
use crate::{
    edition_tables::{self, Behind, Count, Says, Table, WHOLE},
    gold_versions_commit::code_version,
    serving_inputs::{self, NotYet},
};

/// A road's buildings are asked for by a number and the name after it, so those of ten numbers lie together.
const ROADS: Cut = Cut {
    group: 4,
    rows_a_block: 256,
};

/// The regions in force, of what [`named_into`] and [`moved_into`] leave.
pub(crate) const REGIONS: &str =
    "SELECT legal_dong_code AS key, name, display_name AS full_name, lat, lon \
                                  FROM named ANTI JOIN moved ON moved.code = named.legal_dong_code \
                                  WHERE legal_dong_code IS NOT NULL ORDER BY key";

/// Gives the edition those of the tables that are behind, and says what they came to.
///
/// # Errors
/// The lakehouse or the work store refuses, or one of them would hold no row, or the parcels of a 시도 too few points.
pub(super) async fn give(
    catalog: &IcebergRestCatalog,
    contract: &IndexContract,
    work: &Path,
) -> anyhow::Result<Result<Value, NotYet>> {
    let pins = match serving_inputs::pins(catalog, &inputs(contract)).await? {
        Ok(pins) => pins,
        Err(not_yet) => return Ok(Err(not_yet)),
    };
    let writer = edition_tables::writer().await?;
    let (in_service, registry) = (
        writer.in_service().await?,
        edition_of(pins.of(&contract.parcels.registry)?),
    );
    let tables = tables(contract, &in_service, &registry);
    let behind = Behind::of(&writer, tables, &pins.0, &code_version()?).await?;
    if behind.is_empty() {
        return Ok(Ok(json!({})));
    }
    let told = {
        let duck = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
        let source = Source::Pinned {
            catalog: LAKEHOUSE_CATALOG,
            pins: &pins,
        };
        let connection = duck.connection();
        prepare(connection, &source, contract, &|any| behind.has(any))?;
        behind.spool(connection, work)?
    };
    Ok(Ok(told.put(&writer).await?))
}

/// What a run reads. The names of the 법정동 (`complexes.dongs`) put none of the tables behind: that table is taken whole
/// every day, and a 법정동 that changed is in the codes.
fn inputs(contract: &IndexContract) -> [&str; 9] {
    let (parcels, complexes) = (&contract.parcels, &contract.complexes);
    [
        &contract.table,
        &contract.regions.codes,
        &contract.places.bridge,
        &contract.roads.addresses,
        &parcels.registry,
        &parcels.markers,
        &complexes.shapes,
        &complexes.profiles,
        &complexes.dongs,
    ]
}

/// The tables, told of what [`prepare`] leaves. The building numbers name parcels, so they are of the edition of the
/// `registry`.
fn tables<'a>(
    contract: &'a IndexContract,
    in_service: &'a str,
    registry: &'a str,
) -> Vec<Table<'a>> {
    let [names, codes, bridge, addresses, places, markers, shapes, profiles, _] = inputs(contract);
    let table = |dataset, of: &[&'a str], query: &str| Table {
        dataset,
        edition: in_service,
        of: of.to_vec(),
        from: Vec::new(),
        counts: Vec::new(),
        says: Says::Rows(WHOLE, query.to_owned()),
    };
    vec![
        table(REGION, &[names, codes], REGIONS),
        table(
            REGION_MOVE,
            &[codes],
            "SELECT code AS key, coalesce(now, '') AS now, coalesce(last_names.full_name, '') AS full_name \
             FROM moved LEFT JOIN last_names USING (code) ORDER BY key",
        ),
        table(
            OTHER_CODE,
            &[codes, bridge],
            "SELECT code AS key, held AS code FROM other_codes ORDER BY ALL",
        ),
        table(
            COMPLEX_EDGE,
            &[shapes, profiles],
            "SELECT complex_id AS key, name, x1, y1, x2, y2 \
             FROM complex_edges JOIN complex_names USING (complex_id) ORDER BY ALL",
        ),
        // The place of a 법정동 among its complex's is the order they are told in.
        table(
            COMPLEX_REGION,
            &[places, markers, shapes, profiles, codes],
            "SELECT complex_id AS key, code, partial, drawn FROM complex_regions ORDER BY rowid",
        ),
        Table {
            dataset: ROAD_ADDRESS,
            edition: registry,
            of: vec![places, addresses],
            from: Vec::new(),
            counts: vec![Count {
                what: "parcels".to_owned(),
                of: places,
                query: "SELECT count(*) FROM standing".to_owned(),
            }],
            says: Says::Rows(
                ROADS,
                "SELECT printf('%05d', main_no) || road_name AS key, sigungu, sub_no::BIGINT AS sub_no, \
                        underground, pnu, place_id FROM roads ORDER BY ALL"
                    .to_owned(),
            ),
        },
    ]
}

/// Leaves what the queries of [`tables`] read, of those alone that are `behind` (asked of several: any of them).
fn prepare(
    connection: &Connection,
    source: &Source<'_>,
    contract: &IndexContract,
    behind: &dyn Fn(&[&str]) -> bool,
) -> anyhow::Result<()> {
    let at = |table: &str| -> anyhow::Result<String> {
        with_contract_columns(connection, table_contract(table)?, &source.current(table)?)
    };
    let (regions, parcels) = (&contract.regions, &contract.parcels);
    let (complexes, addresses) = (&contract.complexes, &contract.roads.addresses);
    let codes = at(&regions.codes)?;
    if behind(&[REGION, REGION_MOVE]) {
        moved_into(connection, &codes)?;
    }
    if behind(&[REGION]) {
        named_into(connection, source, contract)?;
    }
    if behind(&[REGION_MOVE]) {
        connection.execute_batch(&format!(
            "CREATE TEMP TABLE last_names AS SELECT region_cd AS code, full_name FROM ({});",
            complexes::newest_rows(
                &complexes.dongs,
                &at(&complexes.dongs)?,
                &["region_cd", "full_name"]
            )?
        ))?;
    }
    if behind(&[OTHER_CODE]) {
        let numbers = source.current_rows_sql(
            connection,
            table_contract(&contract.places.bridge)?,
            &["code"],
            &format!("unit = '{}'", parcels.unit),
        )?;
        connection.execute_batch(&format!(
            "CREATE TEMP TABLE other_codes AS {};",
            other_codes_sql(&codes, &format!("(SELECT code AS pnu FROM ({numbers}))"))
        ))?;
    }
    if behind(&[COMPLEX_EDGE, COMPLEX_REGION]) {
        complexes::shapes_into(connection, complexes, &at(&complexes.shapes)?)?;
    }
    if behind(&[COMPLEX_EDGE]) {
        complexes::edges_into(connection, "complex_edges")?;
        connection.execute_batch(&format!(
            "CREATE TEMP TABLE complex_names AS {};",
            complexes::newest_rows(
                &complexes.profiles,
                &at(&complexes.profiles)?,
                &["complex_id", "name"]
            )?
        ))?;
    }
    if behind(&[COMPLEX_REGION, ROAD_ADDRESS]) {
        standing_into(connection, source, contract)?;
    }
    if behind(&[ROAD_ADDRESS]) {
        let parts = code_parts(connection, "standing", "pnu", PLACE_PART_DIGITS)?;
        road_addresses(connection, addresses, &at(addresses)?, &parts)?;
        write_roads(connection, "roads", "standing", &parts)?;
    }
    if behind(&[COMPLEX_REGION]) {
        parcels_have_points(connection, "standing")?;
        complexes::regions_into(
            connection,
            complexes,
            &at,
            &codes,
            "standing",
            "complex_regions",
        )?;
    }
    Ok(())
}

/// Leaves `moved`: the codes no longer in force, each with the one it became or none, of the code table `codes`.
pub(crate) fn moved_into(connection: &Connection, codes: &str) -> anyhow::Result<()> {
    Ok(connection.execute_batch(&format!(
        "CREATE TEMP TABLE moved AS \
           SELECT code, current_code AS now FROM {codes} WHERE current_code IS DISTINCT FROM code;"
    ))?)
}

/// Leaves `named`: the regions the search names, by every code.
pub(crate) fn named_into(
    connection: &Connection,
    source: &Source<'_>,
    contract: &IndexContract,
) -> anyhow::Result<()> {
    Ok(connection.execute_batch(&format!(
        "CREATE TEMP TABLE named AS {};",
        source.current_rows_sql(
            connection,
            table_contract(&contract.table)?,
            &["legal_dong_code", "name", "display_name", "lat", "lon"],
            &format!("kind = '{}'", contract.regions.kind),
        )?
    ))?)
}

/// Leaves `standing`: the number and the id of every parcel that stands, with the point of its marker or none. Those born
/// in one 시도 at a time: the nation's points at once are more than the memory holds.
fn standing_into(
    connection: &Connection,
    source: &Source<'_>,
    contract: &IndexContract,
) -> anyhow::Result<()> {
    let parcels = &contract.parcels;
    connection.execute_batch(
        "CREATE TEMP TABLE standing (pnu VARCHAR, place_id VARCHAR, lat DOUBLE, lon DOUBLE);",
    )?;
    for sido in regions_held(connection, &source.current(&parcels.registry)?)? {
        let places = source.current_rows_sql(
            connection,
            table_contract(&parcels.registry)?,
            &["current_code", "place_id", "status"],
            &format!("unit = '{}' AND scope = '{sido}'", parcels.unit),
        )?;
        let born = sidos_range("place_unit", &[&sido]);
        let points = source.current_rows_sql(
            connection,
            table_contract(&parcels.markers)?,
            &["place_id", "marker_lat", "marker_lon"],
            &born.with_context(|| format!("{sido} is no 시도"))?,
        )?;
        connection.execute_batch(&format!(
            "INSERT INTO standing \
               SELECT current_code, place_id, round(marker_lat, 6), round(marker_lon, 6) \
               FROM ({places}) LEFT JOIN ({points}) USING (place_id) \
               WHERE status = '{}' AND current_code IS NOT NULL;",
            parcels.status
        ))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
