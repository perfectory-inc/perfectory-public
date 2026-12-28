//! The shape of each parcel that stands today: the served edition's, or for a parcel that edition
//! does not hold, the one of the last edition that held its place.
//!
//! A parcel an edition left out keeps its place while the ledger holds it
//! (`place_id_join::leave_current_places`), so it keeps its last shape, and the row names the edition
//! the shape is of. A place under a new code finds its shape under any code it held. One no edition
//! ever held has none.

use std::collections::BTreeSet;

use anyhow::{ensure, Context};
use duckdb::Connection;
use foundation_shared_kernel::pnu::sido_range;
use lakehouse_domain::industrial_complex_lakehouse_contracts;

use crate::input_source::Source;
use crate::kind_versions_stage::{is_plain, sidos_of};
use crate::place_id_join::{leave_codes_of_places, BRIDGE_SOURCE, PLACES_SOURCE};

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "1";

/// The parcels of every edition, with their shapes.
pub const PARCEL_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name;

/// The tables a stage that reads shapes names among its inputs.
pub const INPUTS: [lakehouse_domain::TableName; 3] = [PLACES_SOURCE, BRIDGE_SOURCE, PARCEL_SOURCE];

/// The shapes of the parcels the served edition does not hold, `pnu, geometry_wkb,
/// geometry_checksum_sha256, source_snapshot_id`: what [`leave_elsewhere`] leaves (with the read's
/// suffix).
pub const ELSEWHERE: &str = "shapes_elsewhere";

/// The rows of `silver.parcel_boundary` that hold a shape.
pub(crate) fn held() -> anyhow::Result<&'static str> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == PARCEL_SOURCE)
        .and_then(|contract| contract.current_row_predicate)
        .context("silver.parcel_boundary names its current rows by a predicate")
}

/// `served<suffix>` of `sido` as the shared read spooled it under `dir_text`.
fn served_spool(dir_text: &str, suffix: &str, sido: &str) -> String {
    format!(
        "read_parquet('{dir_text}/served{suffix}/sido={sido}/*.parquet', hive_partitioning = false)"
    )
}

/// Leaves [`ELSEWHERE`] for the parcels spooled as `served<suffix>` under `dir_text` that `edition`
/// does not hold; returns the 시도 of the parcels.
///
/// The edition's PNUs are read a 시도 at a time, no shape with them.
///
/// # Errors
/// Returns an error when the edition is not plain, an input is not pinned or `DuckDB` cannot read
/// it.
pub fn leave_elsewhere(
    connection: &Connection,
    source: &Source<'_>,
    edition: &str,
    suffix: &str,
    dir_text: &str,
) -> anyhow::Result<BTreeSet<String>> {
    ensure!(
        is_plain(edition),
        "the edition {edition:?} is not a plain snapshot id"
    );
    let (parcels, held) = (source.of(PARCEL_SOURCE.as_str())?, held()?);
    let sidos = sidos_of(
        connection,
        &format!("read_parquet('{dir_text}/served{suffix}/*/*.parquet')"),
    )?;
    connection.execute_batch("CREATE OR REPLACE TEMP TABLE shape_missing (pnu VARCHAR);")?;
    for sido in &sidos {
        connection
            .execute_batch(&format!(
                "INSERT INTO shape_missing SELECT pnu FROM {served} WHERE pnu NOT IN ( \
                   SELECT pnu FROM {parcels} WHERE source_snapshot_id = '{edition}' AND ({held}) \
                     AND geometry_wkb IS NOT NULL AND pnu IS NOT NULL AND {range});",
                served = served_spool(dir_text, suffix, sido),
                range = sido_range("pnu", sido).with_context(|| format!("{sido:?} is no 시도"))?,
            ))
            .with_context(|| {
                format!("finding the parcels of 시도 {sido} {edition} does not hold")
            })?;
    }
    leave_codes_of_places(connection, source, "shape_missing", "shape_codes")?;
    connection
        .execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE shape_at AS \
             SELECT pnu, code, source_snapshot_id FROM ( \
               SELECT c.pnu, c.code, s.source_snapshot_id, row_number() OVER (PARTITION BY c.pnu \
                 ORDER BY s.source_snapshot_id DESC, c.code = c.pnu DESC, c.code DESC) AS newest \
               FROM {parcels} s JOIN shape_codes c ON s.pnu = c.code \
               WHERE s.source_snapshot_id <= '{edition}' AND ({held}) AND s.geometry_wkb IS NOT NULL) \
             WHERE newest = 1; \
             CREATE OR REPLACE TEMP TABLE {ELSEWHERE}{suffix} AS \
             SELECT a.pnu, s.geometry_wkb, s.geometry_checksum_sha256, \
               CAST(s.source_snapshot_id AS VARCHAR) AS source_snapshot_id \
             FROM {parcels} s JOIN shape_at a \
               ON s.pnu = a.code AND s.source_snapshot_id = a.source_snapshot_id \
             WHERE ({held});"
        ))
        .context("reading the shapes of the parcels the served edition does not hold")?;
    let (missing, found): (i64, i64) = connection.query_row(
        &format!(
            "SELECT (SELECT count(*) FROM shape_missing), (SELECT count(*) FROM {ELSEWHERE}{suffix})"
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    ensure!(
        found <= missing,
        "{found} shapes were found for {missing} parcels {edition} does not hold"
    );
    tracing::info!(
        edition,
        missing,
        found,
        "parcels the served edition does not hold"
    );
    connection
        .execute_batch("DROP TABLE shape_missing; DROP TABLE shape_codes; DROP TABLE shape_at;")?;
    Ok(sidos)
}

/// The shapes of the parcels `served`: the text a ranged read fills.
///
/// It gives `pnu, geometry_wkb, geometry_checksum_sha256, source_snapshot_id` of `served` (a relation
/// of `pnu`) among the PNUs `@range@` names, the served edition `@edition@` read from `@table@`.
///
/// # Errors
/// The contract of `silver.parcel_boundary` names no current rows.
pub fn shapes_template(served: &str, suffix: &str) -> anyhow::Result<String> {
    Ok(format!(
        "SELECT pnu, geometry_wkb, geometry_checksum_sha256, \
           CAST(source_snapshot_id AS VARCHAR) AS source_snapshot_id FROM @table@ \
         WHERE source_snapshot_id = '@edition@' AND ({held}) AND geometry_wkb IS NOT NULL \
           AND (@range@) AND pnu IN (SELECT pnu FROM {served}) \
         UNION ALL SELECT pnu, geometry_wkb, geometry_checksum_sha256, source_snapshot_id \
         FROM {ELSEWHERE}{suffix} WHERE (@range@)",
        held = held()?
    ))
}

/// The shapes of the parcels of `sido` spooled as `served<suffix>` under `dir_text`, after
/// [`leave_elsewhere`].
///
/// # Errors
/// As [`leave_elsewhere`].
pub fn shapes_of_sido_sql(
    source: &Source<'_>,
    edition: &str,
    suffix: &str,
    dir_text: &str,
    sido: &str,
) -> anyhow::Result<String> {
    Ok(crate::kind_versions_stage::fill(
        &shapes_template(&served_spool(dir_text, suffix, sido), suffix)?,
        &[
            ("table", &source.of(PARCEL_SOURCE.as_str())?),
            ("edition", edition),
            (
                "range",
                &sido_range("pnu", sido).with_context(|| format!("{sido:?} is no 시도"))?,
            ),
        ],
    ))
}

/// The place table and the bridge a test's shapes are read by: each parcel a place of its own code.
#[cfg(test)]
#[must_use]
pub fn test_places_with_codes(current: &[&str], retired: &[&str]) -> String {
    format!(
        "{} {} INSERT INTO gold_place_id_bridge \
           SELECT 'parcel', '99', place_id, place_id, '2099-01-01', NULL, 'r', TIMESTAMP '2099-01-01', 1 \
           FROM gold_place_id_registry;",
        crate::place_id_join::test_places(current, retired),
        crate::place_id_join::TEST_BRIDGE,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A parcel the served edition holds, one it left out, one renumbered since, and one no edition
    /// ever held; a retired parcel the edition still draws has no shape.
    #[test]
    fn a_parcel_the_edition_left_out_keeps_its_last_shape_under_any_code_it_held(
    ) -> anyhow::Result<()> {
        let (drawn, left_out, renumbered, never, retired) = (
            "9999910100100010000",
            "9999910100100020000",
            "9999910300100030000",
            "9999910100100040000",
            "9999910100100050000",
        );
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(&format!(
            "{places} \
             INSERT INTO gold_place_id_bridge VALUES ('parcel', '99', '{renumbered}', '9999910200100030000', \
               '2098-01-01', '2099-01-01', 'r', TIMESTAMP '2099-01-01', 1); \
             CREATE TABLE silver_parcel_boundary (pnu VARCHAR, geometry_wkb BLOB, \
               geometry_checksum_sha256 VARCHAR, source_snapshot_id VARCHAR, valid_to_utc TIMESTAMP); \
             INSERT INTO silver_parcel_boundary VALUES \
               ('{drawn}', '\\x01'::BLOB, 'old', 'parcel-01', NULL), \
               ('{drawn}', '\\x01'::BLOB, 'new', 'parcel-03', NULL), \
               ('{left_out}', '\\x01'::BLOB, 'first', 'parcel-01', NULL), \
               ('{left_out}', '\\x01'::BLOB, 'last', 'parcel-02', NULL), \
               ('{left_out}', '\\x01'::BLOB, 'later', 'parcel-04', NULL), \
               ('9999910200100030000', '\\x01'::BLOB, 'under-old-code', 'parcel-02', NULL), \
               ('{retired}', '\\x01'::BLOB, 'retired', 'parcel-03', NULL);",
            places =
                test_places_with_codes(&[drawn, left_out, renumbered, never], &[retired]),
        ))?;
        let dir = tempfile::tempdir()?;
        let dir_text = crate::kind_versions_stage::sql_dir(dir.path())?;
        crate::kind_versions_stage::spool_current_places(
            &connection,
            &Source::Local,
            "",
            &dir_text,
        )?;
        let sidos = leave_elsewhere(&connection, &Source::Local, "parcel-03", "", &dir_text)?;
        assert_eq!(sidos, BTreeSet::from(["99".to_owned()]));
        let shapes = connection
            .prepare(&format!(
                "SELECT pnu, geometry_checksum_sha256, source_snapshot_id FROM ({}) ORDER BY pnu",
                shapes_of_sido_sql(&Source::Local, "parcel-03", "", &dir_text, "99")?
            ))?
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
            .collect::<Result<Vec<(String, String, String)>, _>>()?;
        let of = |pnu: &str, shape: &str, edition: &str| {
            (pnu.to_owned(), shape.to_owned(), edition.to_owned())
        };
        assert_eq!(
            shapes,
            [
                of(drawn, "new", "parcel-03"),
                of(left_out, "last", "parcel-02"),
                of(renumbered, "under-old-code", "parcel-02"),
            ]
        );
        Ok(())
    }
}
