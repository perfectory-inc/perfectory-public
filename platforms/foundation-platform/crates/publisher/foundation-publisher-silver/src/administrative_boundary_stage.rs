//! `silver.administrative_boundary`: one collection round of the 읍면동 boundaries (V-World dataset
//! 30603), the work of the AWS lane `admin_boundary_release` (B4c of the Basin move, root ADR-0635
//! addendum). It ports the host's `rounds.py`, `convert.sh`, `merge.py` and
//! `administrative_boundaries_handoff_to_silver.py` (root ADR-0236, ADR-0113 §9), with the views of
//! `legal_dong_code_change_views.py` the id needs.
//!
//! The table is migrated state (`config/lakekeeper-prod.contract.json` `migrated_state`): its ids are
//! served, so the lane only goes forward, appending a round the table does not hold.
//!
//! - **Round**: the newest `YYYYMM` the ZIP members name (`LSMD_ADM_SECT_UMD_<시도>_<YYYYMM>.shp`), one
//!   ZIP per 시도; Bronze keeps every round side by side, so the round is read from the members.
//! - **Merge**: the official code list (the newest snapshot of `silver.legal_dong_code`) names the
//!   시도 a round must cover, the codes that exist and the 시군구 names; a row it does not admit is
//!   counted, not loaded.
//! - **Id**: a dong keeps its id; a renumbered one takes its predecessor's (the code change table's
//!   pairs, merged dongs weighed by the lots each held); a new place gets the v5 of its first code.
//! - **Geometry**: the reader's EPSG:4326 `GeoJSON`, made valid in `DuckDB` (GEOS `MakeValid`, then
//!   its polygons as a multipolygon): `ogr2ogr -makevalid -nlt PROMOTE_TO_MULTI` did that on the
//!   host, and the two agree on every vertex of the 467 dongs of 서울 202611 (2026-12-04).
use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, ensure, Context};
use lakehouse_domain::LakehouseTableContract;

use crate::duckdb_parquet_stage::{create_contract_table, DuckDbParquetStage};

/// The table the lane appends to.
pub const TABLE: &str = "silver.administrative_boundary";
/// The Bronze source of the boundary ZIPs.
pub const SOURCE_SLUG: &str = "vworldkr__boundary_emd";
/// A round's `source_snapshot_id` is this and its `YYYYMM`.
pub const SNAPSHOT_PREFIX: &str = "vworldkr__boundary_emd-30603-";
/// The stage table that holds the round's rows, in the table's columns.
pub const ROUND_ROWS: &str = "ab_round";
/// The levels parcels are numbered under (the 읍면동 in a city, the 리 in the country).
pub const LEAF_LEVELS: [&str; 2] = ["eupmyeondong", "ri"];
/// The code list status of a code in force.
const EXISTS: &str = "존재";
const SCOPE_KIND: &str = "legal_dong";
const SEED_PREFIX: &str = "scope:legal-dong:";
const GEOMETRY_SRID: i32 = 4326;
/// About 5,100 legal dongs are collected; two orders of magnitude more is another source.
const MAX_ROWS: usize = 100_000;
const MEMBER_PREFIX: &str = "LSMD_ADM_SECT_UMD_";
const STEWARD_SOURCE: &str = "steward:";

/// The newest round the ZIPs hold and the one ZIP of each of its 시도.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Round {
    /// `YYYYMM`.
    pub round: String,
    /// 시도 code -> the ZIP's object key.
    pub files: BTreeMap<String, String>,
}

impl Round {
    /// The round's `source_snapshot_id`.
    #[must_use]
    pub fn snapshot_id(&self) -> String {
        format!("{SNAPSHOT_PREFIX}{}", self.round)
    }
}

/// (시도, round) of a boundary layer member, `LSMD_ADM_SECT_UMD_41_202609.shp` in any directory or case.
fn member_round(name: &str) -> Option<(String, String)> {
    let base = name.rsplit('/').next()?;
    let upper = base.to_ascii_uppercase();
    let rest = upper.strip_prefix(MEMBER_PREFIX)?.strip_suffix(".SHP")?;
    let (sido, round) = rest.split_once('_')?;
    let digits = |text: &str, length: usize| {
        text.len() == length && text.bytes().all(|b| b.is_ascii_digit())
    };
    (digits(sido, 2) && digits(round, 6)).then(|| (sido.to_owned(), round.to_owned()))
}

/// The newest round of `zips` (object key, member names) and its ZIP per 시도; `None` when no ZIP holds
/// a boundary layer (`rounds.py`).
///
/// # Errors
/// The newest round names a 시도 in two ZIPs: which one holds it is not guessed.
pub fn newest_round(zips: &[(String, Vec<String>)]) -> anyhow::Result<Option<Round>> {
    let mut found = BTreeMap::<String, BTreeMap<String, BTreeSet<&str>>>::new();
    for (key, members) in zips {
        for (sido, round) in members.iter().filter_map(|member| member_round(member)) {
            found
                .entry(round)
                .or_default()
                .entry(sido)
                .or_default()
                .insert(key);
        }
    }
    let Some((round, sidos)) = found.into_iter().next_back() else {
        return Ok(None);
    };
    let twice = sidos
        .iter()
        .filter(|(_, keys)| keys.len() > 1)
        .map(|(sido, _)| sido.as_str())
        .collect::<Vec<_>>();
    ensure!(
        twice.is_empty(),
        "round {round} has more than one ZIP for 시도 {twice:?}; refusing to guess"
    );
    let files = sidos
        .into_iter()
        .filter_map(|(sido, keys)| keys.into_iter().next().map(|key| (sido, key.to_owned())))
        .collect();
    Ok(Some(Round { round, files }))
}

/// The member names of a ZIP: what [`newest_round`] reads.
///
/// # Errors
/// The bytes are not a ZIP.
pub fn zip_members(bytes: &[u8]) -> anyhow::Result<Vec<String>> {
    let archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        .context("failed to open a boundary ZIP")?;
    archive
        .file_names()
        .map(|name| name.map(std::borrow::Cow::into_owned))
        .collect::<Result<_, _>>()
        .context("failed to decode a boundary ZIP's member names")
}

/// The features of one 시도's ZIP: its one shapefile in EPSG:4326 (the shared reader; the DBF in the
/// encoding its `.cst` names), each feature's `EMD_CD`, `EMD_NM` and `COL_ADM_SE`.
///
/// # Errors
/// The ZIP is not one complete shapefile, or a feature cannot be read.
pub fn zip_features(bytes: Vec<u8>) -> anyhow::Result<Vec<BoundaryFeature>> {
    let mut reader = foundation_shapefile::ZipShapefileReader::new(std::io::Cursor::new(bytes))?;
    let mut features = Vec::new();
    reader.for_each_feature(|feature| {
        let text = |name: &str| -> anyhow::Result<String> {
            Ok(feature.optional_text(name)?.unwrap_or_default().to_owned())
        };
        features.push(BoundaryFeature {
            emd_cd: text("EMD_CD")?,
            emd_nm: text("EMD_NM")?,
            parent: text("COL_ADM_SE")?,
            geometry: feature.geometry().to_string(),
        });
        Ok(())
    })?;
    Ok(features)
}

/// The lakehouse id of a legal dong: RFC 4122 v5 of its stable key under `NAMESPACE_URL`.
#[must_use]
pub fn administrative_unit_id(canonical_code: &str) -> String {
    uuid::Uuid::new_v5(
        &uuid::Uuid::NAMESPACE_URL,
        format!("{SEED_PREFIX}{canonical_code}").as_bytes(),
    )
    .to_string()
}

/// A row of `silver.legal_dong_code_change`, the columns the id reads.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct ChangeRow {
    /// `pair` or `supersession`.
    pub kind: String,
    /// The code before.
    pub old_code: String,
    /// The code after.
    pub new_code: String,
    /// `eupmyeondong`, `ri`, ...
    pub level: String,
    /// The day it took effect, when known.
    pub effective_date: Option<String>,
    /// Its evidence.
    pub source: String,
}

/// Every (old, new) a `supersession` row withdraws (root ADR-0329 §1).
fn superseded_pairs(rows: &[ChangeRow]) -> BTreeSet<(&str, &str)> {
    rows.iter()
        .filter(|row| {
            row.kind == "supersession" && !row.old_code.is_empty() && !row.new_code.is_empty()
        })
        .map(|row| (row.old_code.as_str(), row.new_code.as_str()))
        .collect()
}

/// The pairs in force, one per (old, new, source), in that order: a withdrawn pair is left out unless a
/// steward recorded it, and a dated row of a pair wins over an undated one (`pair_rows`).
fn pair_rows(rows: &[ChangeRow]) -> BTreeMap<(&str, &str, &str), &ChangeRow> {
    let superseded = superseded_pairs(rows);
    let mut out = BTreeMap::<(&str, &str, &str), &ChangeRow>::new();
    for row in rows {
        if row.kind != "pair" || row.old_code.is_empty() || row.new_code.is_empty() {
            continue;
        }
        if superseded.contains(&(row.old_code.as_str(), row.new_code.as_str()))
            && !row.source.starts_with(STEWARD_SOURCE)
        {
            continue;
        }
        let key = (
            row.old_code.as_str(),
            row.new_code.as_str(),
            row.source.as_str(),
        );
        let dated = |row: &ChangeRow| {
            row.effective_date
                .as_deref()
                .is_some_and(|day| !day.is_empty())
        };
        if out.get(&key).is_some_and(|held| dated(held) || !dated(row)) {
            continue;
        }
        out.insert(key, row);
    }
    out
}

/// {old 동·리: {new 동·리: source}} for every changed leaf code (`leaf_pairs` without a window).
fn leaf_pairs(rows: &[ChangeRow]) -> BTreeMap<&str, BTreeMap<&str, &str>> {
    let mut out = BTreeMap::<&str, BTreeMap<&str, &str>>::new();
    for ((old, new, source), row) in pair_rows(rows) {
        if !LEAF_LEVELS.contains(&row.level.as_str()) || old == new {
            continue;
        }
        out.entry(old).or_default().entry(new).or_insert(source);
    }
    out
}

/// The old codes the pairs name: the ones whose lots weigh a merger.
#[must_use]
pub fn paired_old_codes(rows: &[ChangeRow]) -> BTreeSet<String> {
    leaf_pairs(rows).into_keys().map(str::to_owned).collect()
}

/// {new code: old code} for every renumbered 읍면동 and the 리 under it (ADR-0113 §9).
///
/// As `dong_predecessors`: a split code is no one's predecessor; of the old codes merged into one, the one
/// that held the most lots in `lots_before` (a tie to the smaller code); 리 pairs roll up to their
/// 읍면동, the old 읍면동 that brought the most lots being the predecessor unless that 읍면동 was paired
/// directly (a tie to the larger code).
#[must_use]
pub fn dong_predecessors(
    rows: &[ChangeRow],
    lots_before: &BTreeMap<String, u64>,
) -> BTreeMap<String, String> {
    let weight = |code: &str| lots_before.get(code).copied().unwrap_or_default();
    let pairs = leaf_pairs(rows)
        .into_iter()
        .filter(|(_, news)| news.len() == 1)
        .filter_map(|(old, news)| news.into_keys().next().map(|new| (old, new)))
        .collect::<BTreeMap<_, _>>();
    let mut best = BTreeMap::<String, (u64, String)>::new();
    for (&old, &new) in &pairs {
        if best.get(new).is_none_or(|(held, _)| weight(old) > *held) {
            best.insert(new.to_owned(), (weight(old), old.to_owned()));
        }
    }
    let mut rolled = BTreeMap::<String, BTreeMap<String, u64>>::new();
    for (&old, &new) in &pairs {
        let (Some(old_dong), Some(new_dong)) = (old.get(..8), new.get(..8)) else {
            continue;
        };
        if old_dong == new_dong {
            continue;
        }
        *rolled
            .entry(format!("{new_dong}00"))
            .or_default()
            .entry(format!("{old_dong}00"))
            .or_default() += weight(old);
    }
    for (new_dong, olds) in rolled {
        if best.contains_key(&new_dong) {
            continue;
        }
        if let Some((old_dong, carried)) = olds
            .into_iter()
            .max_by(|a, b| (a.1, &a.0).cmp(&(b.1, &b.0)))
        {
            best.insert(new_dong, (carried, old_dong));
        }
    }
    best.into_iter().map(|(new, (_, old))| (new, old)).collect()
}

/// (the code a superseded pair named, the code now in force for the same old code).
///
/// In the order of the withdrawn pairs (`corrected_successors`, root ADR-0329 §3): an id the first
/// inherited belongs to the second.
#[must_use]
pub fn corrected_successors(rows: &[ChangeRow]) -> Vec<(String, String)> {
    let current = leaf_pairs(rows);
    superseded_pairs(rows)
        .into_iter()
        .filter_map(|(old, withdrawn)| {
            let news = current.get(old)?;
            if news.len() != 1 || news.contains_key(withdrawn) {
                return None;
            }
            let new = news.keys().next()?;
            Some((withdrawn.to_owned(), (*new).to_owned()))
        })
        .collect()
}

/// How each code of a round came by its id.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, serde::Serialize)]
pub struct IdCounts {
    /// The code had it before.
    pub kept: u64,
    /// From the code it was renumbered from.
    pub inherited: u64,
    /// The v5 of its own code.
    pub new: u64,
    /// An inherited or kept id another code took first.
    pub collisions: u64,
    /// Moved from the code a withdrawn pair gave it to.
    pub corrected: u64,
}

#[derive(Clone, Copy)]
enum How {
    Corrected,
    Kept,
    Inherited,
    New,
}

impl IdCounts {
    const fn add(&mut self, how: How) {
        match how {
            How::Corrected => self.corrected += 1,
            How::Kept => self.kept += 1,
            How::Inherited => self.inherited += 1,
            How::New => self.new += 1,
        }
    }
}

/// The id each code carries in this round (ADR-0113 §9, `resolve_unit_ids`).
///
/// Kept when the code had one;
/// inherited from its predecessor when renumbered; otherwise the v5 of its code. No id goes to two codes:
/// the one ordered first takes it and the other starts its own. `corrected` moves an id a withdrawn pair
/// gave to the wrong code to the code in force, and the wrong code is resolved as if it never inherited.
///
/// # Errors
/// No free id is left for a code.
pub fn resolve_unit_ids(
    codes: &BTreeSet<String>,
    predecessor_of: &BTreeMap<String, String>,
    previous_ids: &BTreeMap<String, String>,
    corrected: &[(String, String)],
) -> anyhow::Result<(BTreeMap<String, String>, IdCounts)> {
    let mut moved = BTreeMap::<&str, &str>::new();
    for (wrong, current) in corrected {
        if let Some(id) = previous_ids.get(wrong) {
            if codes.contains(current) {
                moved.insert(current.as_str(), id.as_str());
            }
        }
    }
    let released = corrected
        .iter()
        .filter(|(_, current)| moved.contains_key(current.as_str()))
        .map(|(wrong, _)| wrong.as_str())
        .collect::<BTreeSet<_>>();
    let mut ordered = codes.iter().map(String::as_str).collect::<Vec<_>>();
    ordered.sort_by_key(|code| {
        (
            !moved.contains_key(code),
            !previous_ids.contains_key(*code) || released.contains(code),
            *code,
        )
    });
    let mut ids = BTreeMap::new();
    let mut taken = BTreeSet::new();
    let mut counts = IdCounts::default();
    let pick = |code: &str| -> (String, How) {
        if let Some(id) = moved.get(code) {
            return ((*id).to_owned(), How::Corrected);
        }
        if let Some(id) = previous_ids.get(code).filter(|_| !released.contains(code)) {
            return (id.clone(), How::Kept);
        }
        if let Some(old) = predecessor_of.get(code) {
            let id = previous_ids
                .get(old)
                .cloned()
                .unwrap_or_else(|| administrative_unit_id(old));
            return (id, How::Inherited);
        }
        (administrative_unit_id(code), How::New)
    };
    for code in ordered {
        let (mut candidate, mut how) = pick(code);
        if taken.contains(&candidate) {
            candidate = administrative_unit_id(code);
            ensure!(
                !taken.contains(&candidate),
                "no free id for legal dong {code}"
            );
            how = How::New;
            counts.collisions += 1;
        }
        counts.add(how);
        taken.insert(candidate.clone());
        ids.insert(code.to_owned(), candidate);
    }
    Ok((ids, counts))
}

/// One feature of a round's layer: its attributes and its EPSG:4326 `GeoJSON` geometry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct BoundaryFeature {
    /// `EMD_CD`: the 8-digit 읍면동 code.
    pub emd_cd: String,
    /// `EMD_NM`.
    pub emd_nm: String,
    /// `COL_ADM_SE`: the self-governing 시군구.
    pub parent: String,
    /// The geometry as `GeoJSON` text.
    pub geometry: String,
}

/// The official code list: code -> (full name, status).
pub type CodeList = BTreeMap<String, (String, String)>;

/// A round merged against the code list (`merge.py`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Merged {
    /// The rows to load (code order) and the count of each reason a row was left out.
    Complete {
        /// One per legal dong, keyed by its canonical code.
        rows: BTreeMap<String, MergedRow>,
        /// Reason -> rows left out.
        excluded: BTreeMap<&'static str, u64>,
    },
    /// The 시도 the code list has and the round has no file of: the provider uploads 시도 files apart,
    /// so the round waits.
    MissingSido(Vec<String>),
}

/// One legal dong of a merged round.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MergedRow {
    /// The 읍면동's name.
    pub display_name: String,
    /// Its 시군구 code.
    pub parent_code: String,
    /// Its 시군구 name.
    pub parent_name: String,
    /// The geometry as `GeoJSON` text.
    pub geometry: String,
}

/// The 시군구 names of the code list: `1211000000 전남광주통합특별시 목포시` -> `12110`: `목포시`; a
/// single-tier city's row (`세종특별자치시`) carries the city name alone, and that is its name.
fn sigungu_names(codes: &CodeList) -> BTreeMap<String, String> {
    codes
        .iter()
        .filter(|(code, (_, status))| {
            status == EXISTS && code.ends_with("00000") && !code.ends_with("00000000")
        })
        .filter_map(|(code, (name, _))| {
            let parts = name.split_whitespace().collect::<Vec<_>>();
            let short = if parts.len() >= 2 {
                parts[1..].join(" ")
            } else {
                name.clone()
            };
            Some((code.get(..5)?.to_owned(), short))
        })
        .collect()
}

/// Merges a round's features (by 시도) against the code list and checks each row as the table would.
///
/// # Errors
/// The code list is empty; a row's 시군구 is not its own nor its city's; a code repeats; the round holds
/// no legal dong or more than the bound.
pub fn merge_round(
    features: &BTreeMap<String, Vec<BoundaryFeature>>,
    codes: &CodeList,
) -> anyhow::Result<Merged> {
    ensure!(
        !codes.is_empty(),
        "the official code list snapshot is empty; refusing to merge without it"
    );
    let sidos = codes
        .iter()
        .filter(|(code, (_, status))| status == EXISTS && code.ends_with("00000000"))
        .filter_map(|(code, _)| code.get(..2))
        .collect::<BTreeSet<_>>();
    let missing = sidos
        .into_iter()
        .filter(|sido| !features.contains_key(*sido))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if !missing.is_empty() {
        return Ok(Merged::MissingSido(missing));
    }
    let names = sigungu_names(codes);
    let mut rows = BTreeMap::new();
    let mut excluded = BTreeMap::<&'static str, u64>::new();
    for feature in features.values().flatten() {
        let (emd_cd, emd_nm, parent) = (
            feature.emd_cd.trim(),
            feature.emd_nm.trim(),
            feature.parent.trim(),
        );
        let reason = if emd_cd.len() != 8
            || !emd_cd.bytes().all(|b| b.is_ascii_digit())
            || emd_nm.is_empty()
            || parent.len() != 5
        {
            Some("not a legal dong row (malformed code or name)")
        } else if codes
            .get(&format!("{emd_cd}00"))
            .is_none_or(|(_, status)| status != EXISTS)
        {
            Some("code not existing in the official list")
        } else if !names.contains_key(parent) {
            Some("no sigungu name")
        } else {
            None
        };
        if let Some(reason) = reason {
            *excluded.entry(reason).or_default() += 1;
            continue;
        }
        // The parent is the self-governing 시군구: a dong of a city's non-autonomous gu names the city.
        let city = format!("{}0", &emd_cd[..4]);
        ensure!(
            parent == &emd_cd[..5] || parent == city,
            "legal dong {emd_cd} does not belong to 시군구 {parent}"
        );
        let canonical = format!("{emd_cd}00");
        let row = MergedRow {
            display_name: emd_nm.to_owned(),
            parent_code: parent.to_owned(),
            parent_name: names[parent].clone(),
            geometry: feature.geometry.clone(),
        };
        if rows.insert(canonical.clone(), row).is_some() {
            bail!("legal dong {canonical} appears twice in one round");
        }
    }
    ensure!(!rows.is_empty(), "the round holds no legal dong");
    ensure!(
        rows.len() <= MAX_ROWS,
        "{} legal dongs exceed the {MAX_ROWS} bound",
        rows.len()
    );
    Ok(Merged::Complete { rows, excluded })
}

fn literal(text: &str) -> anyhow::Result<&str> {
    ensure!(!text.contains('\''), "{text:?} holds a quote");
    Ok(text)
}

/// Puts the round's rows in [`ROUND_ROWS`] in the table's columns; how many.
///
/// Each geometry is made valid (its polygons as one multipolygon, little-endian WKB) with its checksum, the
/// round's lineage and one instant.
///
/// # Errors
/// A lineage value holds a quote, a geometry has no polygon left, or a `DuckDB` failure.
pub fn stage_round(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    rows: &BTreeMap<String, MergedRow>,
    ids: &BTreeMap<String, String>,
    (record, snapshot, ingested_at): (&str, &str, i64),
) -> anyhow::Result<u64> {
    let connection = stage.connection();
    connection.execute_batch(
        "CREATE OR REPLACE TEMP TABLE ab_read (administrative_unit_id VARCHAR, canonical_code VARCHAR, \
         display_name VARCHAR, parent_canonical_code VARCHAR, parent_display_name VARCHAR, geometry_geojson VARCHAR)",
    )?;
    {
        let mut appender = connection.appender("ab_read")?;
        for (code, row) in rows {
            let id = ids
                .get(code)
                .with_context(|| format!("legal dong {code} has no id"))?;
            appender.append_row(duckdb::params![
                id,
                code,
                row.display_name,
                row.parent_code,
                row.parent_name,
                row.geometry
            ])?;
        }
        appender.flush()?;
    }
    let empty: i64 = connection.query_row(
        "SELECT count(*) FROM (SELECT ST_CollectionExtract(ST_MakeValid(ST_GeomFromGeoJSON(geometry_geojson)), 3) AS g \
         FROM ab_read) WHERE ST_IsEmpty(g)",
        [],
        |row| row.get(0),
    )?;
    ensure!(
        empty == 0,
        "{empty} legal dongs have no polygon once made valid"
    );
    create_contract_table(connection, contract, ROUND_ROWS)?;
    let added = connection
        .execute(
            &format!(
                "INSERT INTO {ROUND_ROWS} BY NAME \
                 SELECT administrative_unit_id, '{SCOPE_KIND}' AS scope_kind, canonical_code, display_name, \
                        parent_canonical_code, parent_display_name, wkb AS geometry_wkb, \
                        {GEOMETRY_SRID} AS geometry_srid, sha256(wkb) AS geometry_checksum_sha256, \
                        '{record}' AS source_record_id, '{snapshot}' AS source_snapshot_id, \
                        to_timestamp({ingested_at}) AS ingested_at_utc \
                 FROM (SELECT *, ST_AsWKB(ST_Multi(ST_CollectionExtract(ST_MakeValid( \
                           ST_GeomFromGeoJSON(geometry_geojson)), 3))) AS wkb FROM ab_read)",
                record = literal(record)?,
                snapshot = literal(snapshot)?,
            ),
            [],
        )
        .context("DuckDB failed to stage the round's boundary rows")?;
    let added = u64::try_from(added)?;
    ensure!(
        added == u64::try_from(rows.len())?,
        "the staged round lost rows"
    );
    Ok(added)
}

#[cfg(test)]
mod tests;
