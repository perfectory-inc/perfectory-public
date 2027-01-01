//! The shape of each place that stands today.
//!
//! It is the one the served edition draws under the number the place shows, or, for a place that
//! edition does not draw, the one of the last edition that drew it under any number it has held.
//!
//! A parcel an edition left out keeps its place while the ledger holds it, so it keeps its last
//! shape, and the row names the edition the shape is of. A place no edition ever drew has none. The
//! numbers a place has held are the door's (`place_door`): no shape is compared with another.

use anyhow::{ensure, Context};
use duckdb::Connection;
use foundation_shared_kernel::pnu::{sido_range, sidos_range};
use lakehouse_domain::industrial_complex_lakehouse_contracts;

use crate::input_source::Source;
use crate::kind_versions_stage::{is_plain, sidos_of};
use crate::place_door::{CODES_SOURCE, DOOR, NUMBERS_SOURCE, SERVED};
use crate::place_id_join::PLACES_SOURCE;

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "2";

/// The parcels of every edition, with their shapes.
pub const PARCEL_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name;

/// The tables a stage that reads shapes names among its inputs: the door's three, and the editions.
pub const INPUTS: [lakehouse_domain::TableName; 4] =
    [PLACES_SOURCE, NUMBERS_SOURCE, CODES_SOURCE, PARCEL_SOURCE];

/// The shapes of the places the served edition does not draw, `place_id, geometry_wkb,
/// geometry_checksum_sha256, source_snapshot_id`: what [`leave_elsewhere`] leaves.
const ELSEWHERE: &str = "shapes_elsewhere";

/// The rows of `silver.parcel_boundary` that hold a shape.
pub(crate) fn held() -> anyhow::Result<&'static str> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == PARCEL_SOURCE)
        .and_then(|contract| contract.current_row_predicate)
        .context("silver.parcel_boundary names its current rows by a predicate")
}

/// Leaves [`ELSEWHERE`] for the places spooled under `dir_text` whose number `edition` does not draw.
///
/// The edition's numbers are read a 시도 at a time, no shape with them. The numbers such a place has
/// held are [`DOOR`]'s, which the shared read leaves before.
///
/// # Errors
/// Returns an error when the edition is not plain, an input is not pinned or `DuckDB` cannot read
/// it.
pub fn leave_elsewhere(
    connection: &Connection,
    source: &Source<'_>,
    edition: &str,
    dir_text: &str,
) -> anyhow::Result<()> {
    ensure!(
        is_plain(edition),
        "the edition {edition:?} is not a plain snapshot id"
    );
    let (parcels, held) = (source.of(PARCEL_SOURCE.as_str())?, held()?);
    let served =
        format!("read_parquet('{dir_text}/{SERVED}/*/*.parquet', hive_partitioning = false)");
    connection.execute_batch("CREATE OR REPLACE TEMP TABLE shape_missing (place_id VARCHAR);")?;
    for sido in sidos_of(connection, &served)? {
        connection
            .execute_batch(&format!(
                "INSERT INTO shape_missing \
                 SELECT place_id FROM {served} WHERE {range} AND pnu NOT IN ( \
                   SELECT pnu FROM {parcels} WHERE source_snapshot_id = '{edition}' AND ({held}) \
                     AND geometry_wkb IS NOT NULL AND pnu IS NOT NULL AND {range});",
                range = sido_range("pnu", &sido).with_context(|| format!("{sido:?} is no 시도"))?,
            ))
            .with_context(|| {
                format!("finding the places of 시도 {sido} {edition} does not draw")
            })?;
    }
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE shape_numbers AS \
             SELECT place_id, pnu, pnu = shown_pnu AS shown FROM {DOOR} \
             WHERE place_id IN (SELECT place_id FROM shape_missing); \
             CREATE OR REPLACE TEMP TABLE shape_at AS \
             SELECT place_id, pnu, source_snapshot_id FROM ( \
               SELECT n.place_id, n.pnu, s.source_snapshot_id, row_number() OVER (PARTITION BY n.place_id \
                 ORDER BY s.source_snapshot_id DESC, n.shown DESC, n.pnu DESC) AS newest \
               FROM {parcels} s JOIN shape_numbers n ON s.pnu = n.pnu \
               WHERE s.source_snapshot_id <= '{edition}' AND ({held}) AND s.geometry_wkb IS NOT NULL) \
             WHERE newest = 1; \
             CREATE OR REPLACE TEMP TABLE {ELSEWHERE} AS \
             SELECT a.place_id, s.geometry_wkb, s.geometry_checksum_sha256, \
               CAST(s.source_snapshot_id AS VARCHAR) AS source_snapshot_id \
             FROM {parcels} s JOIN shape_at a \
               ON s.pnu = a.pnu AND s.source_snapshot_id = a.source_snapshot_id \
             WHERE ({held});"
        ))
        .context("reading the shapes of the places the served edition does not draw")?;
    let (missing, found): (i64, i64) = connection.query_row(
        &format!("SELECT (SELECT count(*) FROM shape_missing), (SELECT count(*) FROM {ELSEWHERE})"),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        found <= missing,
        "{found} shapes were found for {missing} places {edition} does not draw"
    );
    tracing::info!(
        edition,
        missing,
        found,
        "places the served edition does not draw"
    );
    connection.execute_batch(
        "DROP TABLE shape_missing; DROP TABLE shape_numbers; DROP TABLE shape_at;",
    )?;
    Ok(())
}

/// Defines `in_shown_sido(pnu)`: whether a number begins with a 시도 the numbers of `served` begin
/// with.
///
/// An edition lies by number and a 시도's places by the 동 each was born in, so the read of their
/// shapes names the 시도 of the numbers they show, as literals: a scan skips the files outside them.
///
/// # Errors
/// Returns an error when a number of `served` begins with no 시도 or `DuckDB` refuses the statement.
pub fn leave_shown_sidos(connection: &Connection, served: &str) -> anyhow::Result<()> {
    let sidos = sidos_of(connection, served)?
        .into_iter()
        .collect::<Vec<_>>();
    let range = if sidos.is_empty() {
        "FALSE".to_owned()
    } else {
        sidos_range("pnu", &sidos).with_context(|| format!("{sidos:?} are no 시도"))?
    };
    Ok(connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP MACRO in_shown_sido(pnu) AS {range};"
    ))?)
}

/// The shapes of the 시도's places: the text a ranged read fills.
///
/// It gives `place_id, place_unit, pnu` of each place of `served` `@range@` names, and `geometry_wkb,
/// geometry_checksum_sha256, source_snapshot_id` of its shape. The served edition `@edition@` is read
/// from `@table@` by the number each place shows ([`leave_shown_sidos`]).
///
/// # Errors
/// The contract of `silver.parcel_boundary` names no current rows.
pub fn shapes_template() -> anyhow::Result<String> {
    let places = "(SELECT place_id, place_unit, pnu FROM served WHERE (@range@))";
    Ok(format!(
        "SELECT p.place_id, p.place_unit, p.pnu, s.geometry_wkb, s.geometry_checksum_sha256, \
           CAST(s.source_snapshot_id AS VARCHAR) AS source_snapshot_id \
         FROM @table@ s JOIN {places} p ON p.pnu = s.pnu \
         WHERE s.source_snapshot_id = '@edition@' AND ({held}) AND s.geometry_wkb IS NOT NULL \
           AND in_shown_sido(s.pnu) \
         UNION ALL \
         SELECT p.place_id, p.place_unit, p.pnu, s.geometry_wkb, s.geometry_checksum_sha256, \
           s.source_snapshot_id \
         FROM {ELSEWHERE} s JOIN {places} p USING (place_id)",
        held = held()?
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        kind_versions_stage::fill,
        place_door::{test_codes, test_places},
    };

    /// A place the served edition draws, one it left out, one born in another 시도 and renumbered
    /// since, one it draws under a former number, one last drawn before its 동 took the code the
    /// registry knows, and one no edition ever drew. A number no place holds, which the edition
    /// still draws, is no place's shape.
    #[test]
    fn a_place_the_edition_left_out_keeps_its_last_shape_under_any_number_it_held(
    ) -> anyhow::Result<()> {
        let connection = Connection::open_in_memory()?;
        let places: [(&str, &str, &[&str]); 6] = [
            ("drawn", "9999910100", &["9999910100100010000"]),
            ("left-out", "9999910100", &["9999910100100020000"]),
            (
                "renumbered",
                "9899910200",
                &["9999910300100030000", "9999910200100030000"],
            ),
            (
                "drawn-before",
                "9999910400",
                &["9999910500100060000", "9999910400100060000"],
            ),
            ("dong-renamed", "9999910600", &["9999910600100070000"]),
            ("never", "9999910100", &["9999910100100040000"]),
        ];
        connection.execute_batch(&format!(
            "{} {} \
             CREATE TABLE silver_parcel_boundary (pnu VARCHAR, geometry_wkb BLOB, \
               geometry_checksum_sha256 VARCHAR, source_snapshot_id VARCHAR, valid_to_utc TIMESTAMP); \
             INSERT INTO silver_parcel_boundary VALUES \
               ('9999910100100010000', '\\x01'::BLOB, 'old', 'parcel-01', NULL), \
               ('9999910100100010000', '\\x01'::BLOB, 'new', 'parcel-03', NULL), \
               ('9999910100100020000', '\\x01'::BLOB, 'first', 'parcel-01', NULL), \
               ('9999910100100020000', '\\x01'::BLOB, 'last', 'parcel-02', NULL), \
               ('9999910100100020000', '\\x01'::BLOB, 'later', 'parcel-04', NULL), \
               ('9999910200100030000', '\\x01'::BLOB, 'under-old-number', 'parcel-02', NULL), \
               ('9999910400100060000', '\\x01'::BLOB, 'drawn-under-old-number', 'parcel-03', NULL), \
               ('9999910700100070000', '\\x01'::BLOB, 'before-the-registry', 'parcel-01', NULL), \
               ('9999910100100050000', '\\x01'::BLOB, 'no-place', 'parcel-03', NULL);",
            test_places(&places),
            test_codes(&[("9999910600", &["9999910700"])]),
        ))?;
        let dir = tempfile::tempdir()?;
        let dir_text = crate::kind_versions_stage::sql_dir(dir.path())?;
        crate::place_door::spool_places(&connection, &Source::Local, "", &dir_text)?;
        crate::place_door::leave_door(&connection, "", &dir_text)?;
        leave_elsewhere(&connection, &Source::Local, "parcel-03", &dir_text)?;
        // As the 시도's load leaves them.
        connection.execute_batch(
            "CREATE TABLE served AS SELECT place_id, n.place_unit, r.current_code AS pnu \
             FROM gold_place_id_registry r JOIN gold_place_number n USING (place_id) WHERE n.pnu = r.current_code;",
        )?;
        leave_shown_sidos(&connection, "served")?;
        let shapes = |range: &str| -> anyhow::Result<Vec<[String; 4]>> {
            let read = fill(
                &shapes_template()?,
                &[
                    ("table", "silver_parcel_boundary"),
                    ("edition", "parcel-03"),
                    ("range", range),
                ],
            );
            Ok(connection
                .prepare(&format!(
                    "SELECT place_id, pnu, geometry_checksum_sha256, source_snapshot_id \
                     FROM ({read}) ORDER BY place_id"
                ))?
                .query_map([], |row| {
                    Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?])
                })?
                .collect::<Result<_, _>>()?)
        };
        assert_eq!(
            shapes("(place_unit >= '99' AND place_unit < '9:')")?,
            [
                [
                    "dong-renamed",
                    "9999910600100070000",
                    "before-the-registry",
                    "parcel-01"
                ],
                ["drawn", "9999910100100010000", "new", "parcel-03"],
                [
                    "drawn-before",
                    "9999910500100060000",
                    "drawn-under-old-number",
                    "parcel-03"
                ],
                ["left-out", "9999910100100020000", "last", "parcel-02"],
            ]
        );
        // The 시도 a place was born in reads it, wherever its number lies now.
        assert_eq!(
            shapes("(place_unit >= '98' AND place_unit < '99')")?,
            [[
                "renumbered",
                "9999910300100030000",
                "under-old-number",
                "parcel-02"
            ]]
        );
        Ok(())
    }
}
