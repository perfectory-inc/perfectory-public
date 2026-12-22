//! What the 경매 and the 공매 by-PNU documents share, in `DuckDB`.
//!
//! That is where an auction's rows are served, and how a document's columns, entries and `built` rows
//! are read and written. What a document holds is its kind's own (`court_kind_stage`,
//! `onbid_kind_stage`).
//!
//! The twin of `onbid_public_auction_silver_to_gold.placed`, `parcels_named` and
//! `place_identity_resolver.served_form_candidates`, which the 공매 and the 경매 Gold both place
//! by.
//!
//! A row comes with `source_pnu`, the PNU it is located by on this build (the load's resolved PNU,
//! else the source's own, carried to the current legal-dong code: [`LOCATED_PNU`]). It is served
//!
//! - under that PNU when the served parcel edition holds it (`attached_via` null);
//! - else under every current successor the parcel lineage carries it to over the official 1:1 links
//!   (`lineage_carry_stage`, the path in `attached_via`; a split or merge carries nothing), or
//!   under the served parcel an earlier form of its code names when the served edition predates
//!   the code change (`code_served_edition`);
//! - else under itself, flagged `lineage_missing`: kept in the placement's counts, never served
//!   ([`SERVABLE_SQL`]), since no document of the host lane answers that PNU.
//!
//! The rows are an auction's (tens of thousands of rounds): they are placed once for the nation and
//! the result is split by 시도 with the kind's other spools. The served parcels are read from the
//! spool (`served/sido=*/`), cut to the PNUs a row or its lineage names, never held whole.

use std::time::Instant;

use anyhow::{ensure, Context};
use duckdb::Connection;
use lakehouse_domain::LakehouseTableContract;
use serde_json::Value;

use crate::duckdb_parquet_stage::with_contract_columns;
use crate::kind_versions_stage::{elapsed, fill, is_plain, PLACE_IDS};
use crate::parcel_nearby_stage::Source;

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "2";

/// A located PNU's SQL (`place_identity_resolver.located` and `carried_to_current`).
///
/// `@pnu@` (the load's resolved PNU) else `@raw@` when it is 19 digits, with its legal-dong code
/// carried to the current one through `crosswalk(old_code, current_code)`; its lot is kept.
pub const LOCATED_PNU: &str = "\
CASE WHEN cw.current_code IS NOT NULL THEN cw.current_code || substr(lp.located, 11, 9) ELSE lp.located END";

/// Each code's resolution the crosswalk is read from (SSOT item 1).
pub const CODE_CURRENT_SOURCE: lakehouse_domain::TableName =
    crate::place_identity_stage::CODE_CURRENT_TABLE;

/// The path of a row served under an earlier form of its code (`SERVED_EDITION_GRADE`).
pub const SERVED_EDITION_GRADE: &str = "code_served_edition";
/// The flag of a row no lineage path leaves (`onbid.LINEAGE_MISSING`).
pub const LINEAGE_MISSING: &str = "lineage_missing";

/// `located(<columns>, source_pnu)` from `@source@`: every row with its located PNU in place of
/// `@pnu@` (`rounds` renames the located `pnu` to `source_pnu`).
const LOCATED_SQL: &str = "\
CREATE OR REPLACE TEMP TABLE located AS \
SELECT lp.* EXCLUDE (located, @pnu@), @located_pnu@ AS source_pnu FROM ( \
  SELECT s.*, coalesce(s.@pnu@, CASE WHEN is_pnu(s.@raw@) THEN s.@raw@ END) AS located \
  FROM @source@ s) lp \
LEFT JOIN crosswalk cw ON substr(lp.located, 1, 10) = cw.old_code";

/// The candidates and the parcels a placement asks about, from `located`, `carry`,
/// `served_forms(_code10, _form10, _rank)` and the served parcels `@served@`.
const NAMED_SQL: &str = "\
CREATE OR REPLACE TEMP TABLE named_sources AS \
  SELECT DISTINCT source_pnu FROM located WHERE source_pnu IS NOT NULL; \
CREATE OR REPLACE TEMP TABLE source_parcels AS \
  SELECT DISTINCT pnu FROM @served@ WHERE pnu IN (SELECT source_pnu FROM named_sources); \
CREATE OR REPLACE TEMP TABLE form_asked AS \
  SELECT source_pnu FROM named_sources \
  WHERE substr(source_pnu, 1, 10) IN (SELECT _code10 FROM served_forms) \
    AND source_pnu NOT IN (SELECT source_pnu FROM carry) \
    AND source_pnu NOT IN (SELECT pnu FROM source_parcels); \
CREATE OR REPLACE TEMP TABLE form_found AS \
  SELECT a.source_pnu, f._rank, f._form10 || substr(a.source_pnu, 11, 9) AS form \
  FROM form_asked a JOIN served_forms f ON substr(a.source_pnu, 1, 10) = f._code10; \
CREATE OR REPLACE TEMP TABLE form_held AS \
  SELECT source_pnu, _rank, count(*) AS n, min(form) AS form FROM ( \
    SELECT * FROM form_found WHERE form IN (SELECT pnu FROM @served@ WHERE pnu IN (SELECT form FROM form_found))) \
  GROUP BY source_pnu, _rank; \
CREATE OR REPLACE TEMP TABLE candidates AS \
  SELECT successor_pnu, source_pnu, hop, path FROM carry \
  UNION ALL \
  SELECT form AS successor_pnu, source_pnu, 0 AS hop, '@served_edition@' AS path FROM ( \
    SELECT source_pnu, form, n FROM form_held QUALIFY row_number() OVER (PARTITION BY source_pnu ORDER BY _rank) = 1) \
  WHERE n = 1; \
CREATE OR REPLACE TEMP TABLE named AS \
  SELECT source_pnu AS pnu FROM named_sources \
  UNION SELECT successor_pnu FROM candidates WHERE source_pnu IN (SELECT source_pnu FROM named_sources); \
CREATE OR REPLACE TEMP TABLE current_parcels AS \
  SELECT DISTINCT pnu FROM @served@ WHERE pnu IN (SELECT pnu FROM named)";

/// `placed`: every located row on each PNU it is served under, with `attached_via` (`onbid.placed`).
const PLACED_SQL: &str = "\
CREATE OR REPLACE TEMP TABLE placed AS \
WITH known AS ( \
  SELECT l.*, l.source_pnu IN (SELECT pnu FROM current_parcels) AS _current \
  FROM located l WHERE l.source_pnu IS NOT NULL), \
own AS ( \
  SELECT * EXCLUDE (_current), source_pnu AS pnu, CAST(NULL AS VARCHAR) AS attached_via \
  FROM known WHERE _current), \
retired AS (SELECT * EXCLUDE (_current) FROM known WHERE NOT _current), \
successors AS ( \
  SELECT source_pnu, successor_pnu AS pnu, path AS attached_via FROM candidates \
  WHERE successor_pnu IN (SELECT pnu FROM current_parcels)), \
followed AS (SELECT r.*, s.pnu, s.attached_via FROM retired r JOIN successors s USING (source_pnu)), \
stranded AS ( \
  SELECT *, source_pnu AS pnu, '@missing@' AS attached_via FROM retired \
  WHERE source_pnu NOT IN (SELECT source_pnu FROM followed)) \
SELECT * FROM own UNION ALL BY NAME SELECT * FROM followed UNION ALL BY NAME SELECT * FROM stranded";

/// The placed rows a document carries: every one but `lineage_missing` (`onbid.servable`).
pub const SERVABLE_SQL: &str =
    "SELECT * FROM placed WHERE attached_via IS DISTINCT FROM 'lineage_missing'";

/// The parcel lineage a row on a retired PNU is carried by.
pub const LINEAGE_SOURCE: lakehouse_domain::TableName = crate::parcel_lineage_stage::LINEAGE_TABLE;
/// The lineage's run markers, read with it (`current_lineage`).
pub const LINEAGE_RUN_SOURCE: lakehouse_domain::TableName =
    crate::parcel_lineage_stage::LINEAGE_RUN_TABLE;
/// What a document's items may take: its 256 KiB ceiling less the envelope it keeps.
pub const ITEMS_BYTES: u64 = 256 * 1024 - 1024;
/// The kinds' spool: one row per served item and PNU, with its rendered parts.
pub const ENTRIES: &str = "entries";

/// A `built` row of each of a kind's `documents(pnu, @section@, attached_via)`.
const BUILT_ROW_SQL: &str = "\
SELECT d.pnu, d.@section@, d.attached_via, p.place_id, \
  sha256('{\"pnu\":' || to_json(d.pnu)::VARCHAR \
    || ',\"@section@\":' || to_json(d.@section@)::VARCHAR \
    || CASE WHEN d.attached_via IS NULL THEN '' ELSE ',\"attached_via\":' || to_json(d.attached_via)::VARCHAR END \
    || CASE WHEN p.place_id IS NULL THEN '' ELSE ',\"place_id\":' || to_json(p.place_id)::VARCHAR END || '}') \
    AS row_digest, \
  '@source_snapshot_id@' AS source_snapshot_id, '@published_at_utc@' AS published_at_utc \
FROM documents d LEFT JOIN @place_ids@ p USING (pnu)";

/// What a placement found.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct Placed {
    /// Rows with a located PNU.
    pub located: u64,
    /// Rows served under their own PNU.
    pub own: u64,
    /// Rows served under a successor or an earlier form.
    pub carried: u64,
    /// Rows no path leaves (`lineage_missing`), counted and not served.
    pub stranded: u64,
}

fn plain(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

/// Leaves `crosswalk(old_code, current_code)` and `served_forms(_code10, _form10, _rank)`.
///
/// They come from `current` (the codes' resolution, `silver.legal_dong_code_current` at the run's
/// pin): the one place-identity resolver's (`place_identity_stage`), which `place_identity_resolver.crosswalk_of` and `served_forms` read in Spark. No 법정동 name is read: an auction row names its code, not its
/// address.
///
/// # Errors
/// Returns a `DuckDB` failure.
pub fn crosswalk(connection: &Connection, current: &str) -> anyhow::Result<()> {
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE place_dong_names \
           (region_cd VARCHAR, full_name VARCHAR, status VARCHAR);",
    )?;
    crate::place_identity_stage::reference_from_current(connection, current)?;
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE crosswalk AS SELECT old_code, current_code FROM place_remap; \
         CREATE OR REPLACE TEMP TABLE served_forms AS \
           SELECT code10 AS _code10, form10 AS _form10, rank::INTEGER AS _rank FROM place_forms;",
    )?;
    Ok(())
}

/// Leaves `located`: the rows of `source` (a table) with `source_pnu`, the PNU each is located by:
/// its `pnu` column, else its `raw` column when 19 digits, carried through `crosswalk`.
///
/// # Errors
/// Returns an error when a name is not plain or `DuckDB` refuses the statement.
pub fn locate(connection: &Connection, source: &str, pnu: &str, raw: &str) -> anyhow::Result<()> {
    ensure!(
        [source, pnu, raw].iter().all(|name| plain(name)),
        "the located table or its columns are not plain names"
    );
    connection.execute_batch(&fill(
        LOCATED_SQL,
        &[
            ("located_pnu", LOCATED_PNU),
            ("source", source),
            ("pnu", pnu),
            ("raw", raw),
        ],
    ))?;
    Ok(())
}

/// Leaves `placed` from `located`, `carry` and `served_forms`, the served parcels read
/// through `served` (a table reference: the spool's served PNUs); returns what it found.
///
/// # Errors
/// Returns an error when `DuckDB` refuses a statement.
pub fn place(connection: &Connection, served: &str) -> anyhow::Result<Placed> {
    for template in [NAMED_SQL, PLACED_SQL] {
        connection.execute_batch(&fill(
            template,
            &[
                ("served", served),
                ("served_edition", SERVED_EDITION_GRADE),
                ("missing", LINEAGE_MISSING),
            ],
        ))?;
    }
    let count = |sql: &str| -> anyhow::Result<u64> {
        let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
        Ok(u64::try_from(value)?)
    };
    Ok(Placed {
        located: count("SELECT count(*) FROM located WHERE source_pnu IS NOT NULL")?,
        own: count("SELECT count(*) FROM placed WHERE attached_via IS NULL")?,
        carried: count(&format!(
            "SELECT count(*) FROM placed WHERE attached_via IS NOT NULL AND attached_via <> '{LINEAGE_MISSING}'"
        ))?,
        stranded: count(&format!(
            "SELECT count(*) FROM placed WHERE attached_via = '{LINEAGE_MISSING}'"
        ))?,
    })
}

pub(crate) fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    lakehouse_domain::industrial_complex_lakehouse_contract_by_table_name(table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// The logical type of `column` of `table`, if the table has it.
pub(crate) fn column_type(table: &str, column: &str) -> anyhow::Result<Option<&'static str>> {
    Ok(contract(table)?
        .columns
        .iter()
        .find(|candidate| candidate.name == column)
        .map(|candidate| candidate.logical_type))
}

/// The SQL value of `alias.column` as the document writes it: an instant as `YYYY-MM-DDTHH:MM:SSZ`
/// (whatever the session's time zone), every other type as `DuckDB`'s `to_json` writes it.
pub(crate) fn value(alias: &str, column: &str, logical_type: &str) -> String {
    if logical_type == "timestamp" {
        format!("strftime(make_timestamp(epoch_us({alias}.{column})), '%Y-%m-%dT%H:%M:%SZ')")
    } else {
        format!("{alias}.{column}")
    }
}

/// The properties of the registry's `schema` at `path` (each step a property, `[]` an array's items).
pub(crate) fn shape(schema: &str, path: &[&str]) -> anyhow::Result<Value> {
    let schema: Value = serde_json::from_str(schema)?;
    let mut at = &schema;
    for step in path {
        at = if *step == "[]" {
            &at["items"]
        } else {
            &at["properties"][*step]
        };
    }
    ensure!(
        !at.is_null(),
        "the registry's document has no {}",
        path.join(".")
    );
    Ok(at.clone())
}

/// The current rows of `table` at `source` into the temporary table `into` (the contract's one
/// rendering): every column of its contract.
pub(crate) fn load_current(
    connection: &Connection,
    source: &Source<'_>,
    table: &str,
    into: &str,
) -> anyhow::Result<u64> {
    let at = Instant::now();
    let contract = contract(table)?;
    let latest = contract
        .current_row_latest()
        .with_context(|| format!("{table} keeps no versions per key"))?;
    let read = with_contract_columns(connection, contract, &source.current(table)?)?;
    let columns: Vec<&str> = contract.columns.iter().map(|column| column.name).collect();
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE {into} AS {}",
        latest.current_rows_sql(&read, &columns, "TRUE")
    ))?;
    if !latest.keep_ties {
        let key = latest.key.join(", ");
        let (rows, keys): (i64, i64) = connection.query_row(
            &format!("SELECT count(*), count(DISTINCT ({key})) FROM {into}"),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        ensure!(
            rows == keys,
            "{table} holds {} current rows tied on their version order",
            rows - keys
        );
    }
    Ok(elapsed(at))
}

/// Leaves `servable`: the rows of `rows` on each PNU they are served under.
///
/// A row is located by its `pnu`, else its `raw` column; `served` reads the served parcels. Returns the milliseconds
/// the lineage took to read.
pub(crate) fn place_rows(
    connection: &Connection,
    source: &Source<'_>,
    rows: &str,
    raw: &str,
    served: &str,
) -> anyhow::Result<u64> {
    crosswalk(connection, &source.of(CODE_CURRENT_SOURCE.as_str())?)?;
    locate(connection, rows, "pnu", raw)?;
    let at = Instant::now();
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE lineage AS SELECT predecessor_pnu, successor_pnu, relation, grade, \
           evidence_kind, evidence_ref FROM {lineage}; \
         CREATE OR REPLACE TEMP TABLE carry_sources AS SELECT DISTINCT source_pnu AS pnu FROM located \
           WHERE source_pnu IS NOT NULL AND source_pnu NOT IN (SELECT pnu FROM {served});",
        lineage = crate::parcel_lineage_stage::current_lineage(
            &source.of(LINEAGE_SOURCE.as_str())?,
            Some(&source.of(LINEAGE_RUN_SOURCE.as_str())?)
        )
    ))?;
    let millis = elapsed(at);
    crate::lineage_carry_stage::carry_tables(connection)?;
    place(connection, served)?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE servable AS {SERVABLE_SQL};"
    ))?;
    Ok(millis)
}

/// `entries` of the loaded parcels: the spool's rows, or `empty`'s columns when it has none.
pub(crate) fn load_entries(
    connection: &Connection,
    read: &dyn Fn(&str) -> Option<String>,
    suffix: &str,
    empty: &str,
) -> anyhow::Result<u64> {
    // The 시도 is the spool's directory, not a column of its files.
    let body = read(&format!("{ENTRIES}{suffix}"))
        .map_or_else(|| empty.to_owned(), |read| format!("SELECT * FROM {read}"));
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE entries AS {body} WHERE pnu IN (SELECT pnu FROM served{suffix});"
    ))?;
    let rows: i64 = connection.query_row("SELECT count(*) FROM entries", [], |row| row.get(0))?;
    Ok(u64::try_from(rows)?)
}

/// The empty `built`, whose document is the column `section`.
pub(crate) fn create_built(connection: &Connection, section: &str) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE built (pnu VARCHAR, {section} VARCHAR, attached_via VARCHAR, \
         place_id VARCHAR, row_digest VARCHAR, source_snapshot_id VARCHAR, published_at_utc VARCHAR);"
    ))?;
    Ok(())
}

/// Fills `built` from the common table expressions `documents`.
///
/// They end in `documents(pnu, <section>, attached_via)` and take `values` and `datasets`.
pub(crate) fn build(
    connection: &Connection,
    section: &str,
    documents: &str,
    values: &[(&str, &str)],
    datasets: &[&str],
    [source_snapshot_id, published_at_utc]: [&str; 2],
) -> anyhow::Result<()> {
    ensure!(
        is_plain(source_snapshot_id) && is_plain(published_at_utc),
        "the stamps {source_snapshot_id:?} and {published_at_utc:?} are not plain ids"
    );
    let datasets = serde_json::to_string(datasets)?;
    let mut filled = values.to_vec();
    filled.extend([
        ("section", section),
        ("datasets", &datasets),
        ("place_ids", PLACE_IDS),
        ("source_snapshot_id", source_snapshot_id),
        ("published_at_utc", published_at_utc),
    ]);
    let at = Instant::now();
    connection
        .execute_batch(&fill(
            &format!("INSERT INTO built WITH {documents} {BUILT_ROW_SQL}"),
            &filled,
        ))
        .map_err(|error| {
            anyhow::anyhow!(
                "DuckDB refused the {section} statement after {} ms: {error}",
                elapsed(at)
            )
        })
}

/// The SQL texts a stage that places by this module folds into its code version.
pub const SQL: [&str; 4] = [LOCATED_PNU, LOCATED_SQL, NAMED_SQL, PLACED_SQL];

#[cfg(test)]
mod tests;
