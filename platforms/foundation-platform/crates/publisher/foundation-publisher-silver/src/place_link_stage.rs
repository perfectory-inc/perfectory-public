//! Placing the building register's titles, in the three steps of root ADR-0646: the first slice.
//!
//! 1. **The source's PNU** (§1): the hub's own codes (`register_parcel_key`: 시군구, 법정동,
//!    대지구분, 본번, 부번) composed into the standard PNU as they are. No crosswalk rewrites them
//!    toward the served edition: that is the bridge's work alone (§1.6). A key that composes no PNU
//!    states why (`block_lot`, `no_source_code`, `unparsed`).
//! 2. **(PNU, date) → place id** (§2): the bridge read as of the row's date (§0: a title has no date
//!    of its own, so the day its Bronze was extracted). The period that covers the date gives the id;
//!    with none, the code's one id; a code only a code pair carries gives the pair's id (method
//!    `code_change_official`); a redirected id is followed to its end. Every row leaves one line of
//!    `gold.place_link`: an id and the method that placed it, or the reason none did.
//! 3. **Joins on place id only** (§3): the panel reads the links and the titles through relations
//!    that hold no PNU column ([`ensure_no_pnu_column`]), so a join on a PNU does not bind.
//!
//! The methods are the place lines of the one method list (`parcel-lineage.contract.json`,
//! §2.3), named here and never restated.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use duckdb::Connection;

use crate::parcel_lineage_stage::PLACE_STAGE;
use crate::parcel_nearby_stage::{current_rows, Source};
pub use crate::place_id_join::BRIDGE_SOURCE;
use crate::place_id_release_stage::PAIR_SOURCE;

/// The source this slice places (the `source` column of `gold.place_link`).
pub const SOURCE: &str = "building_register_title";
/// The building register titles.
pub const TITLE_SOURCE: &str = "silver.building_register_title";
/// The place-id registry: where a redirected id leads.
pub const REGISTRY_SOURCE: &str = "gold.place_id_registry";
/// The method of a PNU the bridge holds a period of.
pub const SOURCE_PNU_METHOD: &str = "source_pnu";
/// The method of a code only a bridge code pair carries (the official code change table's).
pub const CODE_PAIR_METHOD: &str = "code_change_official";
/// The version of this stage's rules, before each method's.
pub const RULES_VERSION: &str = "place-link.v1";

const METHODS_CONTRACT: &str =
    include_str!("../../../../infra/lakehouse/contracts/parcel-lineage.contract.json");

/// A method line this stage places with.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PlaceMethod {
    /// The method's name.
    pub name: String,
    /// `official` or `inferred`.
    pub kind: String,
    /// The method's version.
    pub version: u32,
}

/// The methods this stage places with, in the order it tries them, from the contract.
///
/// # Errors
/// As [`parse_place_methods`].
pub fn place_methods() -> anyhow::Result<Vec<PlaceMethod>> {
    parse_place_methods(
        &serde_json::from_str(METHODS_CONTRACT)
            .context("parcel-lineage.contract.json is not JSON")?,
    )
}

/// [`SOURCE_PNU_METHOD`] and [`CODE_PAIR_METHOD`] as `contract`'s `link_methods` states them.
///
/// # Errors
/// Either line is missing, [`SOURCE_PNU_METHOD`] is not a place line, a line is not official (both
/// read official records), or its version is not positive.
pub fn parse_place_methods(contract: &serde_json::Value) -> anyhow::Result<Vec<PlaceMethod>> {
    let listed = contract["link_methods"]
        .as_array()
        .context("link_methods is not a list")?;
    [SOURCE_PNU_METHOD, CODE_PAIR_METHOD]
        .into_iter()
        .map(|name| {
            let entry = listed
                .iter()
                .find(|entry| entry["method"].as_str() == Some(name))
                .with_context(|| format!("the method list has no {name} line"))?;
            ensure!(
                name != SOURCE_PNU_METHOD || entry["stage"].as_str() == Some(PLACE_STAGE),
                "{name} is not a {PLACE_STAGE} line"
            );
            ensure!(
                entry["kind"].as_str() == Some("official"),
                "{name} reads an official record but is declared {}",
                entry["kind"]
            );
            let version = entry["version"]
                .as_u64()
                .filter(|version| *version > 0)
                .and_then(|version| u32::try_from(version).ok())
                .with_context(|| format!("{name} has no positive version"))?;
            Ok(PlaceMethod {
                name: name.to_owned(),
                kind: "official".to_owned(),
                version,
            })
        })
        .collect()
}

/// [`RULES_VERSION`], `+`, each method's name and version: a link line carries it, so a method's
/// new version is seen on every line it placed.
#[must_use]
pub fn rules_version(methods: &[PlaceMethod]) -> String {
    let listed = methods
        .iter()
        .map(|method| format!("{}.{}", method.name, method.version))
        .collect::<Vec<_>>();
    format!("{RULES_VERSION}+{}", listed.join(","))
}

/// The SHA-256 of the rules: this file and the method list.
#[must_use]
pub fn code_version() -> String {
    use sha2::{Digest, Sha256};
    let mut hash = Sha256::new();
    for text in [include_str!("place_link_stage.rs"), METHODS_CONTRACT] {
        hash.update(text.as_bytes());
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

/// The title columns step 3 may read: the row key and the document, no code.
const TITLE_DOCUMENT_COLUMNS: [&str; 9] = [
    "dong_name_raw",
    "main_or_annex_kind",
    "purpose_name_raw",
    "building_area_m2",
    "floor_area_m2",
    "ground_floor_count",
    "basement_floor_count",
    "approval_date_raw",
    "register_kind_name_raw",
];

/// Seoul's offset from UTC in microseconds: Korea keeps no daylight saving, so the Seoul day of an
/// instant is the UTC day of the instant nine hours on (no time zone database needed).
const SEOUL_OFFSET_US: i64 = 9 * 3_600 * 1_000_000;

/// What [`load_inputs`] read.
#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Loaded {
    /// Current title rows read, before the 시도 filter.
    pub title_rows: u64,
    /// Title keys kept (one row each; a key's tied current rows count once).
    pub titles: u64,
    /// Title keys whose current rows tie (the contract keeps ties): the first by the hub key wins.
    pub tied_keys: u64,
    /// Parcel rows of the bridge kept.
    pub bridge_rows: u64,
    /// Redirected ids of the registry.
    pub redirects: u64,
}

/// Reads the inputs at `source` into `titles`, `bridge_rows` and `redirects`; with `sido`, only the
/// titles whose own code lies in that 시도 and the bridge codes of it (a title's PNU lies in its
/// code's 시도).
///
/// A title's date (§0) is the Seoul day of `ingested_at_utc`, the extraction of its Bronze. A
/// 시군구 code that names a whole 시도 (`..000`, the hub's "no 시군구") composes no PNU, nor does a
/// 법정동 of zeros.
///
/// # Errors
/// An input cannot be read, `sido` is not two digits, or `DuckDB` refuses a statement.
pub fn load_inputs(
    connection: &Connection,
    source: &Source<'_>,
    sido: Option<&str>,
) -> anyhow::Result<Loaded> {
    if let Some(sido) = sido {
        ensure!(
            sido.len() == 2 && sido.bytes().all(|byte| byte.is_ascii_digit()),
            "the 시도 {sido:?} is not two digits"
        );
    }
    let in_sido = |column: &str| {
        sido.map_or_else(
            || "TRUE".to_owned(),
            |sido| format!("substr({column}, 1, 2) = '{sido}'"),
        )
    };
    let mut title_columns = vec!["mgm_bldrgst_pk", "register_parcel_key", "ingested_at_utc"];
    title_columns.extend(TITLE_DOCUMENT_COLUMNS);
    let titles = current_rows(
        connection,
        source,
        TITLE_SOURCE,
        &title_columns,
        "title_current",
    )?;
    let documents = TITLE_DOCUMENT_COLUMNS.join(", ");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE titles AS \
         SELECT mgm_bldrgst_pk AS row_key, substr(register_parcel_key, 1, 2) AS scope, \
           register_parcel_key, \
           CAST(make_timestamp(epoch_us(ingested_at_utc) + {SEOUL_OFFSET_US}) AS DATE) AS vintage_date, {documents} \
         FROM ({titles}) \
         WHERE {} \
         QUALIFY row_number() OVER (PARTITION BY mgm_bldrgst_pk \
           ORDER BY register_parcel_key, ingested_at_utc DESC) = 1;",
        in_sido("register_parcel_key")
    ))?;
    let bridge = current_rows(
        connection,
        source,
        BRIDGE_SOURCE,
        &["unit", "place_id", "code", "valid_from", "valid_to"],
        "bridge_current",
    )?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE bridge_rows AS \
         SELECT place_id, code, valid_from, valid_to FROM ({bridge}) \
         WHERE unit = 'parcel' AND {};",
        in_sido("code")
    ))?;
    let registry = current_rows(
        connection,
        source,
        REGISTRY_SOURCE,
        &["unit", "place_id", "status", "redirect_to"],
        "registry_current",
    )?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE redirects AS \
         SELECT place_id, redirect_to FROM ({registry}) \
         WHERE unit = 'parcel' AND status = 'redirected' AND redirect_to IS NOT NULL;"
    ))?;
    let count = |sql: &str| -> anyhow::Result<u64> {
        let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
        Ok(u64::try_from(value)?)
    };
    let loaded = Loaded {
        title_rows: count("SELECT count(*) FROM title_current")?,
        titles: count("SELECT count(*) FROM titles")?,
        tied_keys: count(
            "SELECT count(*) FROM (SELECT mgm_bldrgst_pk FROM title_current \
             GROUP BY ALL HAVING count(*) > 1)",
        )?,
        bridge_rows: count("SELECT count(*) FROM bridge_rows")?,
        redirects: count("SELECT count(*) FROM redirects")?,
    };
    connection.execute_batch(
        "DROP TABLE title_current; DROP TABLE bridge_current; DROP TABLE registry_current;",
    )?;
    Ok(loaded)
}

/// Step 1 (§1): each title's PNU from the hub's own codes, or why it has none.
const STEP_ONE_SQL: &str = "CREATE OR REPLACE TABLE step_one AS \
    SELECT row_key, scope, vintage_date, \
      CASE WHEN reason IS NULL THEN substr(k, 1, 10) || CASE substr(k, 11, 1) WHEN '0' THEN '1' \
        ELSE '2' END || substr(k, 12, 8) END AS source_pnu, \
      reason \
    FROM (SELECT row_key, scope, vintage_date, register_parcel_key AS k, \
      CASE WHEN NOT regexp_full_match(coalesce(register_parcel_key, ''), '[0-9]{19}') THEN 'unparsed' \
        WHEN substr(register_parcel_key, 3, 3) = '000' THEN 'no_source_code' \
        WHEN substr(register_parcel_key, 6, 5) = '00000' THEN 'no_legal_dong' \
        WHEN substr(register_parcel_key, 11, 1) = '2' THEN 'block_lot' \
        WHEN substr(register_parcel_key, 11, 1) NOT IN ('0', '1') THEN 'unparsed' \
        WHEN substr(register_parcel_key, 12, 4) = '0000' THEN 'no_lot' \
      END AS reason FROM titles);";

/// Step 2 (§2.2): the bridge read as of each row's date, redirects followed, one line a row.
///
/// The reasons, first that holds (§2.1): step 1's; `vintage_ambiguous` (no period covers the date
/// and the code has two ids or more, or two periods do); `registry_pending` (no bridge code of the
/// row's 법정동); `lot_absent` (the 본번 has codes, the lot none); `retired_without_history`.
const STEP_TWO_SQL: &str = "CREATE OR REPLACE TABLE periods AS \
      SELECT code, place_id, TRY_CAST(valid_from AS DATE) AS from_date, \
        TRY_CAST(valid_to AS DATE) AS to_date \
      FROM bridge_rows WHERE valid_from <> '@pair@'; \
    CREATE OR REPLACE TABLE code_ids AS \
      SELECT code, count(DISTINCT place_id) AS ids, min(place_id) AS place_id FROM periods GROUP BY code; \
    CREATE OR REPLACE TABLE pair_ids AS \
      SELECT code, count(DISTINCT place_id) AS ids, min(place_id) AS place_id FROM bridge_rows \
      WHERE valid_from = '@pair@' GROUP BY code; \
    CREATE OR REPLACE TABLE known_dongs AS SELECT DISTINCT substr(code, 1, 10) AS dong FROM bridge_rows; \
    CREATE OR REPLACE TABLE known_lots AS SELECT DISTINCT substr(code, 1, 15) AS lot FROM bridge_rows; \
    CREATE OR REPLACE TABLE covering AS \
      SELECT s.row_key, count(DISTINCT p.place_id) AS ids, min(p.place_id) AS place_id \
      FROM step_one s JOIN periods p ON p.code = s.source_pnu \
        AND p.from_date <= s.vintage_date AND (p.to_date IS NULL OR s.vintage_date < p.to_date) \
      GROUP BY s.row_key; \
    CREATE OR REPLACE TABLE redirect_final AS \
      WITH RECURSIVE walk(place_id, target, hops) AS ( \
        SELECT place_id, redirect_to, 1 FROM redirects \
        UNION ALL \
        SELECT w.place_id, r.redirect_to, w.hops + 1 FROM walk w \
          JOIN redirects r ON r.place_id = w.target WHERE w.hops < 16) \
      SELECT place_id, arg_max(target, hops) AS target FROM walk GROUP BY place_id; \
    CREATE OR REPLACE TABLE placed AS \
      SELECT s.row_key, s.scope, s.vintage_date, s.source_pnu, \
        CASE WHEN s.reason IS NOT NULL THEN s.reason \
          WHEN c.ids = 1 THEN NULL \
          WHEN c.ids > 1 THEN 'vintage_ambiguous' \
          WHEN k.ids = 1 THEN NULL \
          WHEN k.ids > 1 THEN 'vintage_ambiguous' \
          WHEN q.ids = 1 THEN NULL \
          WHEN q.ids > 1 THEN 'vintage_ambiguous' \
          WHEN d.dong IS NULL THEN 'registry_pending' \
          WHEN l.lot IS NOT NULL THEN 'lot_absent' \
          ELSE 'retired_without_history' END AS reason, \
        CASE WHEN s.reason IS NOT NULL THEN NULL WHEN c.ids = 1 THEN c.place_id \
          WHEN c.ids IS NULL AND k.ids = 1 THEN k.place_id \
          WHEN c.ids IS NULL AND k.ids IS NULL AND q.ids = 1 THEN q.place_id END AS found_id, \
        CASE WHEN s.reason IS NOT NULL THEN NULL WHEN c.ids = 1 THEN '@source_pnu@' \
          WHEN c.ids IS NULL AND k.ids = 1 THEN '@source_pnu@' \
          WHEN c.ids IS NULL AND k.ids IS NULL AND q.ids = 1 THEN '@code_pair@' END AS method \
      FROM step_one s \
      LEFT JOIN covering c ON c.row_key = s.row_key \
      LEFT JOIN code_ids k ON k.code = s.source_pnu \
      LEFT JOIN pair_ids q ON q.code = s.source_pnu \
      LEFT JOIN known_dongs d ON d.dong = substr(s.source_pnu, 1, 10) \
      LEFT JOIN known_lots l ON l.lot = substr(s.source_pnu, 1, 15); \
    CREATE OR REPLACE TABLE link_rows AS \
      SELECT '@source@' AS source, p.scope, p.row_key, p.vintage_date, p.source_pnu, \
        CASE WHEN p.reason IS NULL THEN coalesce(f.target, p.found_id) END AS place_id, \
        CASE WHEN p.reason IS NULL THEN p.method END AS method, \
        CASE WHEN p.reason IS NULL THEN m.kind END AS method_kind, \
        CASE WHEN p.reason IS NULL THEN m.version END AS method_version, \
        p.reason AS unresolved_reason, '@rules@' AS rules_version \
      FROM placed p \
      LEFT JOIN redirect_final f ON f.place_id = p.found_id \
      LEFT JOIN place_methods m ON m.method = p.method;";

/// Steps 1 and 2 over the loaded inputs: `link_rows`, one line a title, in `gold.place_link`'s
/// content columns before its stamps.
///
/// # Errors
/// `DuckDB` refuses a statement, or a line holds both an id and a reason, or neither.
pub fn place(connection: &Connection, methods: &[PlaceMethod]) -> anyhow::Result<()> {
    connection.execute_batch(
        "CREATE OR REPLACE TABLE place_methods (method VARCHAR, kind VARCHAR, version BIGINT);",
    )?;
    for method in methods {
        connection.execute(
            "INSERT INTO place_methods VALUES (?, ?, ?)",
            duckdb::params![method.name, method.kind, i64::from(method.version)],
        )?;
    }
    connection.execute_batch(STEP_ONE_SQL)?;
    connection.execute_batch(
        &STEP_TWO_SQL
            .replace("@pair@", PAIR_SOURCE)
            .replace("@source_pnu@", SOURCE_PNU_METHOD)
            .replace("@code_pair@", CODE_PAIR_METHOD)
            .replace("@source@", SOURCE)
            .replace("@rules@", &rules_version(methods)),
    )?;
    let broken: i64 = connection.query_row(
        "SELECT count(*) FROM link_rows \
         WHERE (place_id IS NULL) = (unresolved_reason IS NULL) \
            OR (place_id IS NOT NULL AND method_kind IS NULL)",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        broken == 0,
        "{broken} place links hold both an id and a reason, neither, or a method the list has not"
    );
    Ok(())
}

/// The relations step 3 reads (§3.1): the links that placed a row, and the title documents. Neither
/// has a PNU column.
pub const STEP_THREE_RELATIONS: [&str; 2] = ["place_links", "title_documents"];

/// Refuses a relation among `relations` that has a column named `pnu` or ending in `_pnu`: after
/// step 2 a Gold reads place ids, so a join of two sources on a PNU does not bind (root ADR-0646 §3.1).
///
/// # Errors
/// A relation has such a column, or `DuckDB` cannot describe one.
pub fn ensure_no_pnu_column(connection: &Connection, relations: &[&str]) -> anyhow::Result<()> {
    for relation in relations {
        let columns = connection
            .prepare(&format!("DESCRIBE SELECT * FROM {relation}"))
            .with_context(|| format!("DuckDB could not describe {relation}"))?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        let found: Vec<&String> = columns
            .iter()
            .filter(|column| *column == "pnu" || column.ends_with("_pnu"))
            .collect();
        ensure!(
            found.is_empty(),
            "{relation} holds {found:?}: a relation after step 2 is keyed by place id, never a PNU \
             (root ADR-0646 §3)"
        );
    }
    Ok(())
}

/// Step 3's first Gold (§3): `panel_rows`, the titles of each place id, one line each in the order
/// of their keys.
///
/// # Errors
/// [`ensure_no_pnu_column`] refuses a relation, or `DuckDB` refuses a statement.
pub fn panel(connection: &Connection) -> anyhow::Result<()> {
    let documents = TITLE_DOCUMENT_COLUMNS.join(", ");
    connection.execute_batch(&format!(
        "CREATE OR REPLACE VIEW place_links AS \
           SELECT source, scope, row_key, place_id, method, method_kind FROM link_rows \
           WHERE place_id IS NOT NULL; \
         CREATE OR REPLACE VIEW title_documents AS SELECT row_key, {documents} FROM titles;"
    ))?;
    ensure_no_pnu_column(connection, &STEP_THREE_RELATIONS)?;
    connection.execute_batch(
        "CREATE OR REPLACE TABLE panel_rows AS \
         SELECT l.scope, l.place_id, count(*) AS title_count, \
           to_json(list({'mgm_bldrgst_pk': t.row_key, 'dong_name': t.dong_name_raw, \
             'register_kind': t.register_kind_name_raw, 'main_or_annex': t.main_or_annex_kind, \
             'purpose': t.purpose_name_raw, 'building_area_m2': t.building_area_m2, \
             'floor_area_m2': t.floor_area_m2, 'ground_floors': t.ground_floor_count, \
             'basement_floors': t.basement_floor_count, 'approval_date': t.approval_date_raw, \
             'method': l.method, 'method_kind': l.method_kind} ORDER BY t.row_key))::VARCHAR \
             AS buildings_json \
         FROM place_links l JOIN title_documents t USING (row_key) \
         GROUP BY l.scope, l.place_id;",
    )?;
    Ok(())
}

/// The 시도 the links hold, in order.
///
/// # Errors
/// `DuckDB` refuses the query.
pub fn scopes(connection: &Connection) -> anyhow::Result<Vec<String>> {
    Ok(connection
        .prepare("SELECT DISTINCT scope FROM link_rows ORDER BY scope")?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<_, _>>()?)
}

/// The links of each 시도 by what placed them or why none did (`method:<name>` or `reason:<name>`):
/// the run's report.
///
/// # Errors
/// `DuckDB` refuses the query.
pub fn link_counts(
    connection: &Connection,
) -> anyhow::Result<BTreeMap<String, BTreeMap<String, u64>>> {
    let mut counts: BTreeMap<String, BTreeMap<String, u64>> = BTreeMap::new();
    let mut statement = connection.prepare(
        "SELECT scope, coalesce('method:' || method, 'reason:' || unresolved_reason), count(*) \
         FROM link_rows GROUP BY ALL ORDER BY ALL",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    for row in rows {
        let (scope, outcome, count) = row?;
        counts
            .entry(scope)
            .or_default()
            .insert(outcome, u64::try_from(count)?);
    }
    Ok(counts)
}

#[cfg(test)]
mod tests;
