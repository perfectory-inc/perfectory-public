//! Where each 실거래 deal belongs, in `DuckDB` inside the publisher.
//!
//! An unmasked lot is the parcel its address names (`deals.sql`), found among every number a parcel standing today has
//! had (`resolve.sql`, over `gold.place_number`: [`crate::place_door`]). A masked lot (`3**`) is scored by the
//! Fellegi-Sunter weights the 실거래 contract holds (`scoring`, rendered from `place_inference`) and takes its linked
//! parcel or its listed candidates. A parcel gone since (merged, divided) is a candidate and no place: a deal on it stays
//! unplaced (`placed.sql`).

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{ensure, Context as _};
use lakehouse_domain::industrial_complex_lakehouse_contracts;
use lakehouse_domain::{
    LakehouseTableContract, CURRENT_ROWS_COLUMNS, CURRENT_ROWS_FILTER, CURRENT_ROWS_SOURCE,
};
use serde_json::Value;

use crate::{input_source::Source, place_door::door_sql};

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "10";

/// The 실거래 Silver.
pub const RT_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_REAL_TRANSACTION.table_name;
/// Each code's resolution the crosswalk is read from (SSOT item 1).
pub const CODE_CURRENT_SOURCE: lakehouse_domain::TableName =
    crate::place_identity_stage::CODE_CURRENT_TABLE;
/// The code snapshots an address is looked up in.
pub const LEGAL_DONG_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;
/// The land register (지목, 면적, 용도지역).
pub const LAND_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_CHARACTERISTIC.table_name;
/// The building register titles.
pub const TITLE_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_BUILDING_REGISTER_TITLES.table_name;
/// The land owners.
pub const OWNERSHIP_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_OWNERSHIP.table_name;
/// The 토지이동이력: a parcel's 지목 and area over the days each held.
pub const LAND_HISTORY_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_LAND_TRANSFER.table_name;
/// The building registers' 부속지번: a register's site is its main parcel and these.
pub const SUB_PARCEL_SOURCE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_BUILDING_REGISTER_SUB_PARCEL.table_name;
/// The HUB family lane whose table is the 주택인허가 행위개요: each housing project's 단지명 and
/// 대표지번, which an apartment deal no parcel takes is linked to (`complex.sql`).
const PERMIT_LANE: &str = "housing-permit-act-outline";

/// The 주택인허가 행위개요 table, [`PERMIT_LANE`]'s. When the family files cannot be read it is the
/// lane id, a name nothing pins, so the read fails rather than skips (the contract tests refuse the
/// files first).
#[must_use]
pub fn permit_source() -> &'static str {
    lakehouse_domain::hub_family_lane_by_id(PERMIT_LANE)
        .map_or(PERMIT_LANE, |lane| lane.table.table_name.as_str())
}

/// The PNU-keyed inputs and the tables `place` reads them as.
pub const PNU_INPUTS: [(&str, &str); 5] = [
    (LAND_SOURCE.as_str(), "land"),
    (TITLE_SOURCE.as_str(), "titles"),
    (OWNERSHIP_SOURCE.as_str(), "ownership"),
    (LAND_HISTORY_SOURCE.as_str(), "land_history"),
    (SUB_PARCEL_SOURCE.as_str(), "sub_parcels"),
];
/// The key a 법정동 name is looked up by, the one rule for both sides.
///
/// Both the code list's full names (`address_code_table_from`) and a deal's address (`deals.sql`,
/// `lots.sql`, `api_pages`) are keyed by it. A full-width parenthesis is read as `(`/`)`, the whitespace before and inside a parenthesis is
/// dropped, and every other run of whitespace (Unicode's, so a no-break or ideographic space too) is
/// one space: the list writes a 리 two places share with its hanja, `가리(加)`, where MOLIT writes
/// `가리 (加)` (W121g 2026-12-10: 3,736 deals rejected as not found).
pub const ADDRESS_KEY_MACRO: &str = "CREATE OR REPLACE MACRO rt_address_key(a) AS \
    trim(regexp_replace(regexp_replace(regexp_replace( \
      replace(replace(coalesce(a, ''), '（', '('), '）', ')'), \
      '[\\s\\pZ]*\\([\\s\\pZ]*', '(', 'g'), '[\\s\\pZ]+\\)', ')', 'g'), '[\\s\\pZ]+', ' ', 'g'))";

/// A deal's 본번 as the provider wrote it, and the group of lots it can name.
///
/// `rt_lot_number`: the 본번 (`312`, from the provider's column, else from its 지번 text) or its mask
/// (`3**`); empty for a 지번 that names none. `deals.sql` and `masked.sql` both read it.
///
/// `rt_lot_group`: a 법정동, 산 or not, and the 본번's number of digits and first digit. A mask keeps
/// both, so every parcel a masked deal may be placed on is in the deal's own group: that is what a
/// build of the changed deals alone reads (`real_transaction_versions_stage`). `rt_pnu_lot_group` is a
/// PNU's. The 법정동 is the caller's: its current code.
pub const LOT_MACROS: &str = "CREATE OR REPLACE MACRO rt_lot_number(jibun, bon) AS \
      CASE WHEN contains(coalesce(jibun, ''), '*') \
           THEN regexp_extract(trim(jibun), '^(산\\s*)?([1-9]\\d*\\*+)$', 2) \
           WHEN coalesce(TRY_CAST(regexp_extract(trim(coalesce(bon, '')), '^\\d+$') AS INTEGER), 0) > 0 \
           THEN CAST(TRY_CAST(trim(bon) AS INTEGER) AS VARCHAR) \
           ELSE coalesce(CAST(TRY_CAST(regexp_extract(trim(coalesce(jibun, '')), \
             '^(산\\s*)?(\\d{1,4})(?:-(\\d{1,4}))?$', 2) AS INTEGER) AS VARCHAR), '') END; \
    CREATE OR REPLACE MACRO rt_lot_group(dong, mountain, lot) AS \
      CASE WHEN lot <> '' THEN dong || mountain || length(lot) || left(lot, 1) END; \
    CREATE OR REPLACE MACRO rt_pnu_lot_group(dong, pnu) AS \
      rt_lot_group(dong, substr(pnu, 11, 1), CAST(TRY_CAST(substr(pnu, 12, 4) AS INTEGER) AS VARCHAR))";

/// `deals.sql`: the deals with their address codes, `row_id` and source PNU.
pub const DEALS_SQL: &str = include_str!("real_transaction_placement_stage/deals.sql");
/// `resolve.sql`: each deal at the parcel its address names.
pub const RESOLVE_SQL: &str = include_str!("real_transaction_placement_stage/resolve.sql");
/// `masked.sql`: the masked lots as the inference reads them.
pub const MASKED_SQL: &str = include_str!("real_transaction_placement_stage/masked.sql");

/// 본번 per bin of the candidate join.
pub const LOT_BIN: u32 = 10;

/// The pairs one statement of the scoring weighs. Its windows hold some 250 bytes a pair until the last is weighed, and
/// where a masked deal may be any of a thousand lots a 시군구's deals pass the engine's memory and its spill together.
const SCORED_PAIRS: u64 = 20_000_000;

mod scoring;
pub use scoring::{
    pairs_sql, scoring, Scoring, CANDIDATE, LINKED, MEASURED, SCORED_GRADE, SOLE, UNMEASURED,
};

/// `complex.sql`: an apartment deal no parcel takes, linked to its 주택인허가 project by an exact key.
pub const COMPLEX_SQL: &str = include_str!("real_transaction_placement_stage/complex.sql");

/// `placed.sql`: every deal with the place it is on.
pub const PLACED_SQL: &str = include_str!("real_transaction_placement_stage/placed.sql");

/// What one placement counted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlacementCounts {
    /// Deals read.
    pub deals: u64,
    /// Rows `placed` holds (a masked deal is a row per candidate or parcel sold with it).
    pub placed_rows: u64,
    /// Deals placed on at least one parcel.
    pub placed_deals: u64,
    /// Apartment deals no parcel takes that an exact key links to one 주택인허가 project.
    pub complex_linked: u64,
}

fn count(connection: &duckdb::Connection, sql: &str) -> anyhow::Result<u64> {
    let value: i64 = connection.query_row(sql, [], |row| row.get(0))?;
    Ok(u64::try_from(value)?)
}

/// The code crosswalk as tables (`crosswalk`, `ambiguous`, `served_forms`): the one place-identity
/// resolver's (`place_identity_stage::reference_from_current`), read back for the
/// address codes from the code snapshot `names` and the codes' resolution `current`
/// (`silver.legal_dong_code_current`'s columns).
pub(crate) fn crosswalk_tables_from(
    connection: &duckdb::Connection,
    names: &str,
    current: &str,
) -> anyhow::Result<(BTreeMap<String, String>, BTreeSet<String>)> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE place_dong_names AS SELECT * FROM {names};"
    ))?;
    crate::place_identity_stage::reference_from_current(connection, current)?;
    connection.execute_batch(
        "CREATE OR REPLACE TABLE crosswalk AS SELECT old_code, current_code FROM place_remap;
         CREATE OR REPLACE TABLE ambiguous AS SELECT code AS amb_code FROM place_ambiguous;
         CREATE OR REPLACE TABLE served_forms AS
           SELECT code10 AS _code10, form10 AS _form10, rank::INTEGER AS _rank FROM place_forms;",
    )?;
    let remap = connection
        .prepare("SELECT old_code, current_code FROM crosswalk")?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<BTreeMap<String, String>, _>>()?;
    let ambiguous = connection
        .prepare("SELECT amb_code FROM ambiguous")?
        .query_map([], |row| row.get(0))?
        .collect::<Result<BTreeSet<String>, _>>()?;
    Ok((remap, ambiguous))
}

/// Full 법정동 name → code, from `(code, its name's address key, status)` rows of one code snapshot.
///
/// `rt_molit_real_transaction.dong_index` (the 실거래 load's own reading of a deal's 시군구 and 법정동
/// names, not `address_pnu`'s): a current (`존재`) code wins over an abolished one, and a name two
/// codes of the same standing share is left out. 시도·시군구 rows (`…00000`) are not 법정동s, nor is
/// an 읍·면 with 리 under it (`…00` whose first eight digits a 리 code shares): its lots are its 리's,
/// so an address that stops at it names no lot's 법정동 (`legal_dong_not_found`, coordinator 12-18).
fn dong_index<'a>(
    rows: impl IntoIterator<Item = (&'a str, &'a str, &'a str)>,
) -> BTreeMap<String, String> {
    let rows = rows
        .into_iter()
        .filter(|(code, _, _)| code.len() == 10 && code.bytes().all(|b| b.is_ascii_digit()))
        .collect::<Vec<_>>();
    let with_ri = rows
        .iter()
        .filter(|(code, _, _)| &code[8..] != "00")
        .map(|(code, _, _)| &code[..8])
        .collect::<BTreeSet<_>>();
    let mut by_rank: BTreeMap<String, BTreeMap<u8, BTreeSet<&str>>> = BTreeMap::new();
    for (code, name, status) in rows {
        if &code[5..] == "00000" || (&code[8..] == "00" && with_ri.contains(&code[..8])) {
            continue;
        }
        let rank = u8::from(status != crate::legal_dong_code_snapshot_stage::EXISTS);
        by_rank
            .entry(name.to_owned())
            .or_default()
            .entry(rank)
            .or_default()
            .insert(code);
    }
    by_rank
        .into_iter()
        .filter_map(|(key, ranks)| {
            let codes = ranks.into_values().next()?;
            (codes.len() == 1)
                .then(|| (key, codes.into_iter().next().unwrap_or_default().to_owned()))
        })
        .collect()
}

/// `(address key, its code in the snapshot, its current code or None)` for every named 법정동: the code
/// carried through the pairs in force; a code whose chain splits has no current code.
fn address_codes(
    index: &BTreeMap<String, String>,
    remap: &BTreeMap<String, String>,
    ambiguous: &BTreeSet<String>,
) -> Vec<(String, String, Option<String>)> {
    index
        .iter()
        .map(|(name, code)| {
            let current =
                (!ambiguous.contains(code)).then(|| remap.get(code).unwrap_or(code).clone());
            (name.clone(), code.clone(), current)
        })
        .collect()
}

/// `address_codes` from the code snapshot `code_names` names (`region_cd`, `full_name`, `status`:
/// the newest code snapshot).
pub(crate) fn address_code_table_from(
    connection: &duckdb::Connection,
    code_names: &str,
    remap: &BTreeMap<String, String>,
    ambiguous: &BTreeSet<String>,
) -> anyhow::Result<()> {
    connection.execute_batch(ADDRESS_KEY_MACRO)?;
    connection.execute_batch(LOT_MACROS)?;
    let names: Vec<(String, String, String)> = connection
        .prepare(&format!(
            "SELECT region_cd, rt_address_key(full_name), coalesce(status, '') FROM {code_names}"
        ))?
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?
        .collect::<Result<_, _>>()?;
    let index = dong_index(
        names
            .iter()
            .map(|(c, n, s)| (c.as_str(), n.as_str(), s.as_str())),
    );
    connection.execute_batch(
        "CREATE OR REPLACE TABLE address_codes (_address VARCHAR, source_legal_dong VARCHAR, legal_dong VARCHAR);",
    )?;
    let mut appender = connection.appender("address_codes")?;
    for (name, code, current) in address_codes(&index, remap, ambiguous) {
        appender.append_row(duckdb::params![name, code, current])?;
    }
    Ok(())
}

/// The newest code snapshot, whole, as [`code_tables_into`] leaves it.
pub(crate) const CODE_NAMES: &str = "rt_code_names";
/// The codes' resolution ([`CODE_CURRENT_SOURCE`]), whole, beside it.
pub(crate) const CODE_CURRENT: &str = "rt_code_current";

/// Leaves the newest code snapshot and the codes' resolution, whole (small), and what an address is read by
/// ([`address_tables`]).
///
/// # Errors
/// A pin missing or a SQL error.
pub fn code_tables_into(
    connection: &duckdb::Connection,
    source: &Source<'_>,
) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {CODE_NAMES} AS \
           SELECT region_cd, full_name, status FROM {names} \
           WHERE snapshot_date = (SELECT max(snapshot_date) FROM {names}); \
         CREATE OR REPLACE TABLE {CODE_CURRENT} AS SELECT * FROM {current};",
        names = source.of(LEGAL_DONG_SOURCE.as_str())?,
        current = source.of(CODE_CURRENT_SOURCE.as_str())?,
    ))?;
    address_tables(connection)
}

/// Leaves the crosswalk, the codes that split and the address codes, of the tables [`code_tables_into`] leaves.
pub(crate) fn address_tables(connection: &duckdb::Connection) -> anyhow::Result<()> {
    let (remap, ambiguous) = crosswalk_tables_from(connection, CODE_NAMES, CODE_CURRENT)?;
    address_code_table_from(connection, CODE_NAMES, &remap, &ambiguous)
}

/// Leaves `place_numbers` ([`door_sql`]): the places of the numbers the relations `written` hold in their `pnu`.
///
/// # Errors
/// A pin missing or a SQL error.
pub fn place_numbers_of(
    connection: &duckdb::Connection,
    source: &Source<'_>,
    written: &[&str],
) -> anyhow::Result<()> {
    let door = door_sql(connection, source, written)?;
    Ok(connection.execute_batch(&format!("CREATE OR REPLACE TABLE place_numbers AS {door};"))?)
}

/// [`place_numbers_of`] the numbers the registers ([`REGISTERS`]), which the caller loaded, are written under.
///
/// # Errors
/// As [`place_numbers_of`].
pub fn place_numbers_of_registers(
    connection: &duckdb::Connection,
    source: &Source<'_>,
) -> anyhow::Result<()> {
    let written =
        REGISTERS.map(|(table, number, _)| format!("(SELECT {number} AS pnu FROM {table})"));
    place_numbers_of(connection, source, &written.each_ref().map(String::as_str))
}

/// Leaves `resolved` (`resolve.sql`): each deal of `deals_raw`, what `deals.sql` reads and the caller's own columns, at
/// the parcel its address names, for a reader that places no masked lot.
///
/// # Errors
/// A pin missing or a SQL error.
pub fn resolve_addresses(
    connection: &duckdb::Connection,
    source: &Source<'_>,
) -> anyhow::Result<()> {
    code_tables_into(connection, source)?;
    connection.execute_batch(DEALS_SQL)?;
    place_numbers_of(connection, source, &["deals"])?;
    connection.execute_batch(RESOLVE_SQL)?;
    connection.execute_batch("DROP TABLE deals;")?;
    Ok(())
}

/// `registers.sql` for the number `@number@` of one register (`@table@`): the `@lot@` it is of.
const REGISTERS_SQL: &str = include_str!("real_transaction_placement_stage/registers.sql");

/// 공장·창고, whose deals an area a little off leaves without a parcel are counted.
const INDUSTRIAL: &str = "real_transaction_industrial_trade";

/// Each number a register writes, and the column [`REGISTERS_SQL`] tells its lot in.
const REGISTERS: [(&str, &str, &str); 6] = [
    ("land", "pnu", "lot"),
    ("titles", "pnu", "lot"),
    ("ownership", "pnu", "lot"),
    ("land_history", "pnu", "lot"),
    ("sub_parcels", "pnu", "lot"),
    ("sub_parcels", "sub_pnu", "sub_lot"),
];

const INFERRED_SQL: &str = "
CREATE OR REPLACE TABLE inferred (row_id VARCHAR, lot VARCHAR, lots VARCHAR[],
  place_identity_grade VARCHAR, place_tier VARCHAR, place_accuracy DOUBLE, place_accuracy_state VARCHAR, place_area_as_of DATE,
  place_zone_as_of DATE, place_candidate_count BIGINT, place_probability DOUBLE);";

/// Places every deal and leaves `placed`.
///
/// The caller has loaded `deals_raw` (the Silver's current rows, the job's `DEAL_COLUMNS`),
/// `code_names` (the newest code snapshot), `code_current_read` (the codes' resolution), `place_numbers` (`pnu`,
/// `place_id`, `shown_pnu`: every number a parcel standing today has had, with the one it shows), `land` (`pnu`,
/// `land_category`, `area_m2`, `zone_name_1`, `data_reference_date`), `titles` (the main buildings' `pnu`,
/// `approval_year`, `floor_area_m2`), `ownership` (every edition's `pnu`, `ownership_changed_on`,
/// `ownership_change_reason`, `data_reference_date`: the sales), `land_history` (`pnu`, `land_category`, `area_m2`, `moved_at`,
/// `erased_at`), `sub_parcels` (`mgmt_key`, `pnu`, `sub_pnu`: a register's site) and `permits`
/// (`mgm_hsrgst_pk`, `pnu`, `cmplx_nm`: the housing projects, [`permit_rows_into`]). The registers are left with the `lot` of
/// each row (`registers.sql`).
///
/// # Errors
/// A malformed `place_inference` or a SQL error.
pub fn place(
    connection: &duckdb::Connection,
    inference: &Value,
) -> anyhow::Result<PlacementCounts> {
    place_from(connection, inference, "code_names", "code_current_read")
}

/// The deals and their candidates as [`place`] scores them, without scoring them.
///
/// Leaves `masked_all` (every masked deal) and `score_candidates` (with the `score_*` tables they
/// are built from) and returns the contract's scoring. The training's export reads the pairs of these
/// ([`pairs_sql`]), so a model is trained on the candidates it scores. `place_numbers` needs no `shown_pnu` here.
///
/// # Errors
/// As [`place`].
pub fn candidates_from(
    connection: &duckdb::Connection,
    inference: &Value,
    code_names: &str,
    code_current: &str,
) -> anyhow::Result<Scoring> {
    let (remap, ambiguous) = crosswalk_tables_from(connection, code_names, code_current)?;
    address_code_table_from(connection, code_names, &remap, &ambiguous)?;
    for (table, number, lot) in REGISTERS {
        connection.execute_batch(&crate::kind_versions_stage::fill(
            REGISTERS_SQL,
            &[("table", table), ("number", number), ("lot", lot)],
        ))?;
    }
    connection.execute_batch(DEALS_SQL)?;
    connection.execute_batch(RESOLVE_SQL)?;
    connection.execute_batch(MASKED_SQL)?;
    let scoring = scoring(inference)?;
    connection.execute_batch(&scoring::candidates_sql(&scoring))?;
    Ok(scoring)
}

/// [`place`] with the code tables under the names given.
///
/// The code snapshot and the codes' resolution.
///
/// # Errors
/// As [`place`].
pub fn place_from(
    connection: &duckdb::Connection,
    inference: &Value,
    code_names: &str,
    code_current: &str,
) -> anyhow::Result<PlacementCounts> {
    let scoring = candidates_from(connection, inference, code_names, code_current)?;
    connection.execute_batch(INFERRED_SQL)?;
    score(connection, &scoring, SCORED_PAIRS)?;
    log_tiers(connection, scoring.max_candidates)?;
    log_taken(connection)?;
    connection.execute_batch(COMPLEX_SQL)?;
    connection.execute_batch(PLACED_SQL)?;
    Ok(PlacementCounts {
        deals: count(connection, "SELECT count(*) FROM deals")?,
        placed_rows: count(connection, "SELECT count(*) FROM placed")?,
        placed_deals: count(
            connection,
            "SELECT count(DISTINCT row_id) FROM placed WHERE place_id IS NOT NULL",
        )?,
        complex_linked: count(connection, "SELECT count(*) FROM complex_links")?,
    })
}

/// Fills `inferred` with the scored rows of every masked deal, about `most_pairs` pairs a statement: a deal is scored by
/// its own pairs alone, so deals drawn by the hash of their names are scored as all of them at once are.
fn score(
    connection: &duckdb::Connection,
    scoring: &Scoring,
    most_pairs: u64,
) -> anyhow::Result<()> {
    for (dataset, model) in &scoring.models {
        let masked = format!(
            "CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all WHERE dataset_slug = {}",
            scoring::quoted(dataset)
        );
        connection.execute_batch(&masked)?;
        let slices = count(connection, &scoring::pairs_count_sql())? / most_pairs + 1;
        let mut near_area_only = 0;
        for slice in 0..slices {
            connection.execute_batch(&format!(
                "{masked} AND hash(row_id) % {slices} = {slice};
                 INSERT INTO inferred {};",
                scoring::scored_sql(scoring, model, scoring::AREA_APART)
            ))?;
            if dataset == INDUSTRIAL {
                near_area_only += count(
                    connection,
                    &format!(
                        "SELECT count(DISTINCT row_id) FROM ({}) WHERE row_id NOT IN (SELECT row_id FROM inferred)",
                        scoring::scored_sql(scoring, model, scoring::AREA_NEAR)
                    ),
                )?;
            }
        }
        if dataset == INDUSTRIAL {
            tracing::info!(
                near_area_only,
                "industrial deals no parcel of their exact area takes"
            );
        }
    }
    Ok(())
}

/// Logs, of each dataset's deals with a masked lot, how many have one parcel, several candidates (and
/// more than are listed) or none; the shares, which are not scored, and the units of a building
/// (집합) with none are told apart: neither reports a parcel's area.
fn log_tiers(connection: &duckdb::Connection, most: u32) -> anyhow::Result<()> {
    let mut statement = connection.prepare(&format!(
        "WITH masked AS (
           SELECT dataset_slug, tier, candidates, building_type,
                  coalesce(share_dealing_type, '') = '지분' AS share
           FROM deals LEFT JOIN (SELECT row_id, any_value(place_tier) AS tier,
                                        max(place_candidate_count) AS candidates FROM inferred GROUP BY row_id)
             USING (row_id)
           WHERE contains(rt_lot_number(jibun_raw, bonbun), '*')
         )
         SELECT dataset_slug, count(*), count(*) FILTER (WHERE tier = '{LINKED}'),
                count(*) FILTER (WHERE tier = '{SOLE}'), count(*) FILTER (WHERE tier = '{CANDIDATE}'),
                count(*) FILTER (WHERE candidates > {most}), count(*) FILTER (WHERE share),
                count(*) FILTER (WHERE tier IS NULL AND NOT share AND building_type = '집합'),
                count(*) FILTER (WHERE tier IS NULL AND NOT share AND building_type IS DISTINCT FROM '집합')
         FROM masked GROUP BY ALL ORDER BY ALL"
    ))?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let dataset: String = row.get(0)?;
        let mut counts = [0_i64; 8];
        for (at, count) in counts.iter_mut().enumerate() {
            *count = row.get(at + 1)?;
        }
        let [masked, linked, sole, several, over_listed, shares, units_none, none] = counts;
        tracing::info!(
            dataset,
            masked,
            linked,
            sole,
            several,
            over_listed,
            shares,
            units_none,
            none,
            "masked deals placed"
        );
    }
    Ok(())
}

/// What the registers say of the deals given one parcel, before a document is baked from them: how many had their
/// parcel's owner change how long after the deal, and a few deals of each dataset beside their parcel's area, floor
/// area and newest owner change. No parcel number is logged.
fn log_taken(connection: &duckdb::Connection) -> anyhow::Result<()> {
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE taken AS
         WITH lots AS (
           SELECT row_id, place_tier, unnest(lots) AS lot
           FROM (SELECT DISTINCT row_id, place_tier, coalesce(lots, [lot]) AS lots
                 FROM inferred WHERE place_tier IN ('{LINKED}', '{SOLE}'))
         )
         SELECT l.row_id, any_value(l.place_tier) AS tier, count(*) AS parcels, sum(v.area) AS area,
                sum(t.floor_sum) AS floors, max(o.last_change) AS changed, min(o.known_until) AS known_until
         FROM lots l JOIN deals d USING (row_id)
         LEFT JOIN score_versions v ON v.lot = l.lot AND v.valid_from <= d.deal_date AND d.deal_date < v.valid_to
         LEFT JOIN score_titles t ON t.lot = l.lot
         LEFT JOIN score_owner_changed o ON o.lot = l.lot
         GROUP BY l.row_id;"
    ))?;
    let log = |sql: &str, what: &str| -> anyhow::Result<()> {
        let mut statement = connection.prepare(sql)?;
        let mut rows = statement.query([])?;
        while let Some(row) = rows.next()? {
            let said: String = row.get(0)?;
            tracing::info!(said, "{what}");
        }
        Ok(())
    };
    log(
        "SELECT CAST({'dataset': dataset_slug, 'tier': tier, 'deals': count(*),
                      'before': count(*) FILTER (WHERE days < -60), 'to_60': count(*) FILTER (WHERE days BETWEEN -60 AND 60),
                      'to_120': count(*) FILTER (WHERE days BETWEEN 61 AND 120),
                      'to_400': count(*) FILTER (WHERE days BETWEEN 121 AND 400),
                      'to_800': count(*) FILTER (WHERE days BETWEEN 401 AND 800),
                      'later': count(*) FILTER (WHERE days > 800)} AS VARCHAR)
         FROM (SELECT dataset_slug, tier, changed - deal_date AS days FROM taken JOIN deals USING (row_id))
         GROUP BY dataset_slug, tier ORDER BY dataset_slug, tier",
        "days from a placed deal to its parcel's newest owner change",
    )?;
    log(
        &format!(
            "SELECT CAST({{'dataset': dataset_slug, 'deal': deal_date, 'parcels': parcels, 'land': land_area_m2, 'register_land': area,
                           'floor': building_area_m2, 'register_floors': floors, 'owner_changed': changed,
                           'known_until': known_until}} AS VARCHAR)
             FROM taken JOIN deals USING (row_id) WHERE tier = '{SOLE}'
             QUALIFY row_number() OVER (PARTITION BY dataset_slug ORDER BY hash(row_id)) <= 5"
        ),
        "a deal beside the one parcel it is given",
    )
}

/// The Silver columns a deal is placed and served from (the job's `DEAL_COLUMNS`); never the Silver's
/// own `pnu`, `legal_dong_code` or grade.
pub const DEAL_COLUMNS: [&str; 27] = [
    "dataset_slug",
    "deal_ym",
    "row_key",
    "deal_date",
    "deal_amount_10k_krw",
    "deposit_10k_krw",
    "monthly_rent_10k_krw",
    "rent_kind",
    "address_raw",
    "jibun_raw",
    "bonbun",
    "bubun",
    "building_type",
    "building_use",
    "building_name",
    "building_area_m2",
    "building_area_kind",
    "land_area_m2",
    "land_area_kind",
    "floor",
    "build_year",
    "land_use",
    "jimok",
    "share_dealing_type",
    "dealing_gbn",
    "cancelled",
    "cancel_date",
];

fn contract_of(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no lakehouse contract for {table}"))
}

/// The rows the newest-per-key window ranks at once: a slice of a table's versions, by a hash of its
/// first key column (a key falls in one slice whole). One window over 82M+ versions of 소유 spilled
/// past 4 GB on 2026-11-19.
const WINDOW_SLICE_ROWS: i64 = 10_000_000;

/// Builds `target` by the current-rows `template` over the local `raw` versions, a slice of
/// [`WINDOW_SLICE_ROWS`] at a time by a hash of `first_key`.
fn windowed_into(
    connection: &duckdb::Connection,
    template: &str,
    projected: &[&str],
    raw: &str,
    target: &str,
    first_key: &str,
) -> anyhow::Result<()> {
    let versions: i64 =
        connection.query_row(&format!("SELECT count(*) FROM {raw}"), [], |row| row.get(0))?;
    let slices = versions / WINDOW_SLICE_ROWS + 1;
    for slice in 0..slices {
        let rows = template
            .replace(CURRENT_ROWS_COLUMNS, &projected.join(", "))
            .replace(CURRENT_ROWS_SOURCE, raw)
            .replace(
                CURRENT_ROWS_FILTER,
                &format!("coalesce(hash({first_key}), 0) % {slices} = {slice}"),
            );
        if slice == 0 {
            connection.execute_batch(&format!("CREATE OR REPLACE TABLE {target} AS {rows}"))?;
        } else {
            connection.execute_batch(&format!("INSERT INTO {target} {rows}"))?;
        }
    }
    Ok(())
}

/// Builds `target` from `table`'s current rows at its pin, projecting `columns`, by the contract's one
/// rendering. The pinned table is read once, into a local copy of the columns the
/// rule needs; the rule then runs over it a slice of keys at a time. A table whose rule keeps no ties
/// is refused, on the built table, when two current rows of a key tie. `rows` keeps rows before the
/// rule ranks them (a PNU range: it keeps or drops a key's rows together).
fn current_rows_into(
    connection: &duckdb::Connection,
    source: &Source<'_>,
    table: &str,
    columns: &[&str],
    target: &str,
    rows: &str,
) -> anyhow::Result<()> {
    let contract = contract_of(table)?;
    let template = contract
        .current_rows_sql_template()
        .with_context(|| format!("{table} keeps no versions per key"))?;
    let pinned = source.current(table)?;
    // A column the table gained after the pinned snapshot reads as NULL there; a missing required
    // one is refused (the one implementation, `duckdb_parquet_stage::with_contract_columns`).
    let from = crate::duckdb_parquet_stage::with_contract_columns(connection, contract, &pinned)?;
    let latest = contract
        .current_row_latest()
        .with_context(|| format!("{table} keeps no versions per key"))?;
    let raw = format!("{target}_every_row_version");
    // The key rides along for the tie check and leaves after it.
    let extra: Vec<&str> = if latest.keep_ties {
        Vec::new()
    } else {
        latest
            .key
            .iter()
            .copied()
            .filter(|column| !columns.contains(column))
            .collect()
    };
    let projected: Vec<&str> = columns
        .iter()
        .copied()
        .chain(extra.iter().copied())
        .collect();
    // One read of the pin: every column the rule or the projection names (all of them when the
    // contract selects by a predicate, whose columns are SQL this reader does not parse).
    let needed = if contract.current_row_predicate.is_some() {
        "*".to_owned()
    } else {
        projected
            .iter()
            .copied()
            .chain(latest.key.iter().copied())
            .chain(latest.newest_first.iter().copied())
            .chain(latest.removal_column)
            .collect::<BTreeSet<&str>>()
            .into_iter()
            .collect::<Vec<_>>()
            .join(", ")
    };
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {raw} AS SELECT {needed} FROM {from} WHERE {rows}"
    ))?;
    let first_key = latest
        .key
        .first()
        .context("a newest-per-key rule names its key")?;
    windowed_into(connection, &template, &projected, &raw, target, first_key)?;
    connection.execute_batch(&format!("DROP TABLE {raw}"))?;
    if !latest.keep_ties {
        let (rows, keys): (i64, i64) = connection.query_row(
            &format!(
                "SELECT count(*), count(DISTINCT ({})) FROM {target}",
                latest.key.join(", ")
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        ensure!(
            rows == keys,
            "{table} ({from}) holds {} current rows tied on their version order",
            rows - keys
        );
    }
    for column in extra {
        connection.execute_batch(&format!("ALTER TABLE {target} DROP COLUMN {column}"))?;
    }
    Ok(())
}

/// Leaves `target`: the 실거래 Silver's current rows at the pin of `source`, the job's [`DEAL_COLUMNS`].
///
/// # Errors
/// A pin missing, a tie the contract forbids, or a SQL error.
pub fn deal_rows_into(
    connection: &duckdb::Connection,
    source: &Source<'_>,
    target: &str,
) -> anyhow::Result<()> {
    current_rows_into(
        connection,
        source,
        RT_SOURCE.as_str(),
        &DEAL_COLUMNS,
        target,
        "TRUE",
    )
}

/// The 실거래 rows `masked.sql` can take: every lot it reads as masked holds a `*`.
const MASKED_LOT_ROWS: &str = "contains(jibun_raw, '*')";

/// As [`deal_rows_into`], only the deals whose lot the provider masked: all that the candidates and
/// the training's pairs ([`pairs_sql`]) read.
///
/// The rows are dropped before a deal's newest is chosen, so `source` reads the current table (one
/// row a deal): over the history, a deal no longer masked would come back as it was.
///
/// # Errors
/// As [`deal_rows_into`].
pub fn masked_deal_rows_into(
    connection: &duckdb::Connection,
    source: &Source<'_>,
    target: &str,
) -> anyhow::Result<()> {
    current_rows_into(
        connection,
        source,
        RT_SOURCE.as_str(),
        &DEAL_COLUMNS,
        target,
        MASKED_LOT_ROWS,
    )
}

/// Leaves `table` (one of [`PNU_INPUTS`]) as `place` reads it, from `input` at the pin of `source`.
///
/// A register's current rows (the owners' of every edition); `rows` keeps rows by their `pnu`
/// (`TRUE` for all, a 시도's range for the training's export).
///
/// # Errors
/// An input that is not one of [`PNU_INPUTS`], a pin missing, or a SQL error.
pub fn pnu_rows_into(
    connection: &duckdb::Connection,
    source: &Source<'_>,
    input: &str,
    table: &str,
    rows: &str,
) -> anyhow::Result<()> {
    ensure!(
        PNU_INPUTS.contains(&(input, table)),
        "{input} as {table} is not an input place reads by PNU"
    );
    match lakehouse_domain::TableName::known(input) {
        Some(LAND_SOURCE) => current_rows_into(
            connection,
            source,
            LAND_SOURCE.as_str(),
            &[
                "pnu",
                "land_category",
                "area_m2",
                "zone_name_1",
                "data_reference_date",
            ],
            table,
            rows,
        )?,
        Some(TITLE_SOURCE) => {
            current_rows_into(
                connection,
                source,
                TITLE_SOURCE.as_str(),
                &[
                    "pnu",
                    "approval_year",
                    "floor_area_m2",
                    "main_or_annex_kind",
                ],
                table,
                rows,
            )?;
            connection.execute_batch(&format!(
                "DELETE FROM {table} WHERE main_or_annex_kind IS DISTINCT FROM 'main';
                 ALTER TABLE {table} DROP COLUMN main_or_annex_kind;"
            ))?;
        }
        Some(LAND_HISTORY_SOURCE) => current_rows_into(
            connection,
            source,
            LAND_HISTORY_SOURCE.as_str(),
            &["pnu", "land_category", "area_m2", "moved_at", "erased_at"],
            table,
            rows,
        )?,
        Some(SUB_PARCEL_SOURCE) => current_rows_into(
            connection,
            source,
            SUB_PARCEL_SOURCE.as_str(),
            &["mgmt_key", "pnu", "sub_pnu"],
            table,
            rows,
        )?,
        _ => {
            // Every edition's rows: an owner a later edition replaced still names the day it bought,
            // and a sale is evidence of the deal on that day.
            let contract = contract_of(OWNERSHIP_SOURCE.as_str())?;
            let from = crate::duckdb_parquet_stage::with_contract_columns(
                connection,
                contract,
                &source.of(OWNERSHIP_SOURCE.as_str())?,
            )?;
            connection.execute_batch(&format!(
                "CREATE OR REPLACE TABLE {table} AS
                   SELECT pnu, ownership_changed_on, ownership_change_reason,
                          max(data_reference_date) AS data_reference_date FROM {from}
                   WHERE pnu IS NOT NULL AND ownership_changed_on IS NOT NULL AND {rows}
                   GROUP BY ALL;"
            ))?;
        }
    }
    Ok(())
}

/// Leaves `table` as the `permits` [`place`] reads: each housing project's current `mgm_hsrgst_pk`,
/// `pnu` (its 대표지번) and `cmplx_nm`, of the rows `rows` keeps by their `pnu`.
///
/// # Errors
/// A pin missing or a SQL error.
pub fn permit_rows_into(
    connection: &duckdb::Connection,
    source: &Source<'_>,
    table: &str,
    rows: &str,
) -> anyhow::Result<()> {
    current_rows_into(
        connection,
        source,
        permit_source(),
        &["mgm_hsrgst_pk", "pnu", "cmplx_nm"],
        table,
        rows,
    )
}

#[cfg(test)]
mod address_tests {
    //! The 실거래 load's address rule (`rt_molit_real_transaction.dong_index`), case for case.
    use super::*;

    fn map(rows: &[(&str, &str)]) -> BTreeMap<String, String> {
        rows.iter()
            .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
            .collect()
    }

    #[test]
    fn a_current_code_wins_and_a_shared_name_is_left_out() {
        let index = dong_index([
            ("9999910100", "Synth City Eastgu Adong", "존재"),
            ("9999910200", "Synth City Eastgu Adong", "폐지"),
            ("9999910300", "Synth City Eastgu Bdong", "존재"),
            ("9999910400", "Synth City Eastgu Bdong", "존재"),
            ("9999900000", "Synth City Eastgu", "존재"),
            ("99999103", "Short", "존재"),
        ]);
        assert_eq!(index, map(&[("Synth City Eastgu Adong", "9999910100")]));
    }

    /// An 읍·면 with 리 under it holds no lot of its own: an address that stops at it finds no code,
    /// its 리 and a 동 with nothing under it do.
    #[test]
    fn an_eup_or_myeon_with_ri_under_it_is_no_lot_holding_dong() {
        let index = dong_index([
            ("9999931000", "Synth City Synth Myeon", "존재"),
            ("9999931021", "Synth City Synth Myeon Ari", "존재"),
            ("9999910100", "Synth City Adong", "존재"),
        ]);
        assert_eq!(
            index,
            map(&[
                ("Synth City Adong", "9999910100"),
                ("Synth City Synth Myeon Ari", "9999931021"),
            ])
        );
    }

    /// The key, as `DuckDB` renders it for `source`.
    fn key(connection: &duckdb::Connection, source: Option<&str>) -> anyhow::Result<String> {
        Ok(connection.query_row("SELECT rt_address_key(?)", [source], |row| row.get(0))?)
    }

    /// One rule for both sides (W121g 2026-12-10): the list's `가리(加)` and MOLIT's `가리 (加)` are
    /// one key, and so is every other spacing or width of the same name.
    #[test]
    fn the_address_key_reads_a_name_the_same_however_it_is_spaced() -> anyhow::Result<()> {
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(ADDRESS_KEY_MACRO)?;
        for (source, expected) in [
            (
                "Synth Do Synth City Ari(坪沙)",
                "Synth Do Synth City Ari(坪沙)",
            ),
            (
                "Synth Do Synth City Ari (坪沙)",
                "Synth Do Synth City Ari(坪沙)",
            ),
            (
                "Synth Do Synth City Ari（平沙）",
                "Synth Do Synth City Ari(平沙)",
            ),
            (
                "Synth Do Synth City Ari \u{3000}（ 平沙 ）",
                "Synth Do Synth City Ari(平沙)",
            ),
            (
                "  Synth\tDo\u{a0}Synth   City\u{3000}Ari  ",
                "Synth Do Synth City Ari",
            ),
            (
                "Synth Do Synth City Ari (坪沙) 1",
                "Synth Do Synth City Ari(坪沙) 1",
            ),
        ] {
            assert_eq!(key(&connection, Some(source))?, expected, "{source:?}");
        }
        assert_eq!(key(&connection, None)?, "");
        Ok(())
    }

    /// The code list's side is keyed by the same macro: a 리 two places share, written with its hanja
    /// and a space, finds its own code, not the other's.
    #[test]
    fn a_source_name_with_a_spaced_hanja_finds_its_code() -> anyhow::Result<()> {
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE code_names (region_cd VARCHAR, full_name VARCHAR, status VARCHAR);
             INSERT INTO code_names VALUES
               ('9999925331', 'Synth Do Synth City Synth Eup Ari(坪沙)', '존재'),
               ('9999925332', 'Synth Do Synth City Synth Eup Ari(平沙)', '존재');",
        )?;
        address_code_table_from(
            &connection,
            "code_names",
            &BTreeMap::new(),
            &BTreeSet::new(),
        )?;
        for (source, code) in [
            ("Synth Do Synth City Synth Eup Ari (坪沙)", "9999925331"),
            ("Synth Do  Synth City Synth Eup Ari（平沙）", "9999925332"),
        ] {
            let found: Vec<String> = connection
                .prepare(
                    "SELECT source_legal_dong FROM address_codes WHERE _address = rt_address_key(?)",
                )?
                .query_map([source], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            assert_eq!(found, vec![code.to_owned()], "{source:?}");
        }
        Ok(())
    }

    #[test]
    fn an_address_takes_its_current_code_through_the_pairs_in_force() {
        let index = map(&[
            ("A", "9999910100"),
            ("B", "9999920100"),
            ("C", "9999930100"),
        ]);
        let remap = map(&[("9999910100", "9999940100")]);
        let ambiguous = BTreeSet::from(["9999920100".to_owned()]);
        assert_eq!(
            address_codes(&index, &remap, &ambiguous),
            vec![
                (
                    "A".to_owned(),
                    "9999910100".to_owned(),
                    Some("9999940100".to_owned())
                ),
                ("B".to_owned(), "9999920100".to_owned(), None),
                (
                    "C".to_owned(),
                    "9999930100".to_owned(),
                    Some("9999930100".to_owned())
                ),
            ]
        );
    }
}

#[cfg(test)]
pub(crate) mod tests;
