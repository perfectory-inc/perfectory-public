//! `GET /v1/regions?parent=`: the 시도, a 시도's 시군구, a 시군구's 읍면동 or an 읍면동's 리, with their names.
//! `GET /v1/regions:lookup?codes=`: the regions many codes stand for today.
//!
//! The regions in force and the codes that are not any more are few, so they lie in memory. A parent asked for by a code
//! that was renumbered answers with the children of the code it became.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use arrow_array::{Array as _, Float64Array, RecordBatch};
use axum::{extract::Query, http::StatusCode, response::Response};
use foundation_serving_files::shape::{texts, KEY};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    refusal::Refusal,
    routes::told,
    serving::{numbers, Of, Reading, Table, OTHER_CODE, REGION, REGION_MOVE},
};

/// The query.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RegionParams {
    /// A 시도 (2 digits), 시군구 (5) or 읍면동 (8) code; none for the 시도.
    pub parent: Option<String>,
}

/// The children of a region.
#[derive(Debug, Serialize, ToSchema)]
pub struct RegionsResponse {
    /// The parent as asked for.
    pub parent: Option<String>,
    /// The code the parent was renumbered into, when it was (SSOT item 1).
    pub resolved_parent: Option<String>,
    /// By code.
    pub regions: Vec<Region>,
}

/// A region.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct Region {
    /// The code as the `admin_code` filter takes it: 2, 5, 8 or 10 digits by level.
    pub code: String,
    /// The 10-digit legal-dong code.
    pub legal_dong_code: String,
    /// `sido`, `sigungu`, `legal_dong` or `ri`.
    pub level: &'static str,
    /// The name.
    pub name: String,
    /// The name with the regions above it.
    pub full_name: String,
    /// Its centre; of a 시도 or a 시군구, that of the 읍면동 nearest its middle.
    pub lat: Option<f64>,
    /// Longitude of the same point.
    pub lon: Option<f64>,
}

/// The query of a lookup.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct RegionLookupParams {
    /// 10-digit legal-dong codes separated by commas, at most 200; a PNU starts with its own.
    pub codes: String,
}

/// The regions asked for by code.
#[derive(Debug, Serialize, ToSchema)]
pub struct RegionLookupResponse {
    /// One for each code asked for, in the order first asked.
    pub found: Vec<FoundRegion>,
}

/// What one code stands for today.
#[derive(Debug, Serialize, ToSchema)]
pub struct FoundRegion {
    /// The code as asked for.
    pub asked: String,
    /// The region in force: the one the code was renumbered into, when it was. None when no region
    /// has the code or it split into several.
    pub region: Option<Region>,
    /// The one code that became the region's when the region was renumbered whole. None when it never was, or when
    /// several codes became it.
    pub former_code: Option<String>,
    /// The codes the place registry has the parcels of `asked` under, when those are others and the region changed its
    /// code whole: a PNU under `asked` no place ever had names the parcel with the same other nine digits under these,
    /// and none when two parcels have them.
    pub registered_codes: Vec<String>,
}

/// How many codes one lookup takes.
const LOOKUP_CODES: usize = 200;

/// A level of the legal-dong codes: how long its codes are as a prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    /// 시도.
    Sido,
    /// 시군구.
    Sigungu,
    /// 읍면동.
    LegalDong,
    /// 리.
    Ri,
}

impl Level {
    /// The level whose prefix is `length` digits long.
    #[must_use]
    pub const fn of_prefix(length: usize) -> Option<Self> {
        match length {
            2 => Some(Self::Sido),
            5 => Some(Self::Sigungu),
            8 => Some(Self::LegalDong),
            10 => Some(Self::Ri),
            _ => None,
        }
    }

    /// The level a 10-digit code is of: the zeros it ends in.
    #[must_use]
    pub fn of_code(code: &str) -> Self {
        if code.ends_with("00000000") {
            Self::Sido
        } else if code.ends_with("00000") {
            Self::Sigungu
        } else if code.ends_with("00") {
            Self::LegalDong
        } else {
            Self::Ri
        }
    }

    /// The level below.
    #[must_use]
    pub const fn child(self) -> Option<Self> {
        match self {
            Self::Sido => Some(Self::Sigungu),
            Self::Sigungu => Some(Self::LegalDong),
            Self::LegalDong => Some(Self::Ri),
            Self::Ri => None,
        }
    }

    /// Its digits as a prefix.
    #[must_use]
    pub const fn prefix_length(self) -> usize {
        match self {
            Self::Sido => 2,
            Self::Sigungu => 5,
            Self::LegalDong => 8,
            Self::Ri => 10,
        }
    }

    /// `code` as far as the codes of the level say anything.
    fn prefix_of(self, code: &str) -> String {
        code.chars().take(self.prefix_length()).collect()
    }

    /// Its name in the answer.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Sido => "sido",
            Self::Sigungu => "sigungu",
            Self::LegalDong => "legal_dong",
            Self::Ri => "ri",
        }
    }
}

/// The 10-digit code of a prefix: zeros after it.
pub fn padded(prefix: &str) -> String {
    format!("{prefix:0<10}")
}

/// The 법정동 of one edition: those in force, and what became of the codes that are not.
#[derive(Debug, Default)]
pub struct Regions {
    in_force: BTreeMap<String, Region>,
    /// The 시도, and a single-tier city (세종) among them, which has a 시군구 row alone.
    sidos: Vec<Region>,
    /// What became of each code no longer in force.
    moved: HashMap<String, Moved>,
    /// The codes that became each one in force.
    became: HashMap<String, BTreeSet<String>>,
    /// The other codes the parcels of a code's 동 are registered under.
    registered: HashMap<String, BTreeSet<String>>,
}

/// A code no longer in force.
#[derive(Debug)]
struct Moved {
    /// The one it became; none when it split into several.
    now: Option<String>,
    /// The whole name of its last region.
    full_name: String,
}

impl Table<3> for Regions {
    const OF: [Of; 3] = [
        (REGION, &[KEY, "name", "full_name", "lat", "lon"]),
        (REGION_MOVE, &[KEY, "now", "full_name"]),
        (OTHER_CODE, &[KEY, "code"]),
    ];

    fn of([names, moves, others]: [Vec<RecordBatch>; 3]) -> anyhow::Result<Self> {
        let mut regions = Self::default();
        for rows in &names {
            let (codes, name) = (texts(rows, KEY)?, texts(rows, "name")?);
            let full_name = texts(rows, "full_name")?;
            let (lat, lon) = (numbers(rows, "lat")?, numbers(rows, "lon")?);
            for row in 0..rows.num_rows() {
                let code = codes.value(row);
                let level = Level::of_code(code);
                let at = |degrees: &Float64Array| degrees.is_valid(row).then(|| degrees.value(row));
                let region = Region {
                    code: level.prefix_of(code),
                    legal_dong_code: code.to_owned(),
                    level: level.name(),
                    name: name.value(row).to_owned(),
                    full_name: full_name.value(row).to_owned(),
                    lat: at(lat),
                    lon: at(lon),
                };
                regions.in_force.insert(code.to_owned(), region);
            }
        }
        regions.sidos = regions.sidos();
        let former_names = pairs(&moves, "full_name")?;
        for ((code, now), (_, full_name)) in pairs(&moves, "now")?.into_iter().zip(former_names) {
            let now = Some(now).filter(|now| !now.is_empty());
            if let Some(now) = now {
                let became = regions.became.entry(now.to_owned()).or_default();
                became.insert(code.to_owned());
            }
            let (now, full_name) = (now.map(str::to_owned), full_name.to_owned());
            let code = code.to_owned();
            regions.moved.insert(code, Moved { now, full_name });
        }
        for (code, other) in pairs(&others, "code")? {
            let registered = regions.registered.entry(code.to_owned()).or_default();
            registered.insert(other.to_owned());
        }
        Ok(regions)
    }
}

/// The key of each row with its text in `column`, empty when it has none.
fn pairs<'a>(batches: &'a [RecordBatch], column: &str) -> anyhow::Result<Vec<(&'a str, &'a str)>> {
    let mut pairs = Vec::new();
    for rows in batches {
        let values = texts(rows, column)?.iter().map(Option::unwrap_or_default);
        let keys = texts(rows, KEY)?.iter().map(Option::unwrap_or_default);
        pairs.extend(keys.zip(values));
    }
    Ok(pairs)
}

impl Regions {
    /// The region in force `code`.
    #[must_use]
    pub fn named(&self, code: &str) -> Option<&Region> {
        self.in_force.get(code)
    }

    /// The region in force that `code` is or became; none when it split.
    #[must_use]
    pub fn today(&self, code: &str) -> Option<&Region> {
        let moved = self.moved.get(code);
        let today = moved.map_or(Some(code), |moved| moved.now.as_deref());
        today.and_then(|code| self.named(code))
    }

    /// The whole name of the region in force that `code` is or became, else its own last one.
    #[must_use]
    pub fn full_name(&self, code: &str) -> Option<&str> {
        let today = self.today(code).map(|region| &region.full_name);
        let last = || self.moved.get(code).map(|moved| &moved.full_name);
        let name = today.or_else(last)?;
        Some(name.as_str()).filter(|name| !name.is_empty())
    }

    /// Whether `code` became another: a deal reported under it is that one's.
    #[must_use]
    pub fn moved_away(&self, code: &str) -> bool {
        self.moved
            .get(code)
            .is_some_and(|moved| moved.now.is_some())
    }

    /// Every code that became another, with that one.
    pub fn moves(&self) -> impl Iterator<Item = (&String, &String)> {
        let moved = self.moved.iter();
        moved.filter_map(|(code, moved)| Some((code, moved.now.as_ref()?)))
    }

    /// The codes that became `code`, in order.
    pub fn became(&self, code: &str) -> impl Iterator<Item = &String> {
        self.became.get(code).into_iter().flatten()
    }

    /// The 시군구 in force, by code.
    pub fn sigungu(&self) -> impl Iterator<Item = &Region> {
        let regions = self.in_force.values();
        regions.filter(|region| Level::of_code(&region.legal_dong_code) == Level::Sigungu)
    }

    /// The other codes the parcels of the 동 `code` are registered under, in order.
    pub fn registered(&self, code: &str) -> impl Iterator<Item = &String> {
        self.registered.get(code).into_iter().flatten()
    }

    /// The 시도 in force. A 시군구 whose name has nothing above it, in a 시도 without a row, is one too.
    fn sidos(&self) -> Vec<Region> {
        let single_tier = |region: &Region| {
            let sido = padded(&Level::Sido.prefix_of(&region.legal_dong_code));
            region.full_name == region.name && !self.in_force.contains_key(&sido)
        };
        self.in_force
            .values()
            .filter(|region| match Level::of_code(&region.legal_dong_code) {
                Level::Sido => true,
                Level::Sigungu => single_tier(region),
                Level::LegalDong | Level::Ri => false,
            })
            .map(|region| Region {
                code: Level::Sido.prefix_of(&region.legal_dong_code),
                level: Level::Sido.name(),
                ..region.clone()
            })
            .collect()
    }

    /// The children of `parent` (its prefix and level; none: the 시도) and the code it was renumbered into, if it was;
    /// none when the parent is not a region in force and moved nowhere single.
    fn children(&self, parent: Option<(&str, Level)>) -> Option<(Option<String>, Vec<Region>)> {
        let Some((asked, level)) = parent else {
            return Some((None, self.sidos.clone()));
        };
        let resolved = match self.moved.get(&padded(asked)) {
            None => None,
            Some(moved) => Some(level.prefix_of(moved.now.as_ref()?)),
        };
        let prefix = resolved.as_deref().unwrap_or(asked);
        let held = self.in_force.contains_key(&padded(prefix))
            || self.sidos.iter().any(|sido| sido.code == prefix);
        let child = level.child()?;
        let children = self
            .in_force
            .range(prefix.to_owned()..)
            .take_while(|(code, _)| code.starts_with(prefix))
            .filter(|(code, _)| Level::of_code(code) == child)
            .map(|(_, region)| region.clone())
            .collect();
        held.then_some((resolved, children))
    }

    /// What `asked` stands for today.
    fn found(&self, asked: String) -> FoundRegion {
        let region = self.today(&asked);
        let former = region
            .and_then(|region| self.became.get(&region.legal_dong_code))
            .filter(|codes| codes.len() == 1);
        FoundRegion {
            region: region.cloned(),
            former_code: former.and_then(BTreeSet::first).cloned(),
            registered_codes: self.registered(&asked).cloned().collect(),
            asked,
        }
    }
}

/// The regions under a parent.
///
/// # Errors
/// Not a 시도, 시군구 or 읍면동 code (400), no such region or one that split (404), or no edition was read yet (503).
#[utoipa::path(
    get,
    path = "/v1/regions",
    security(()),
    params(RegionParams),
    responses(
        (status = 200, description = "The children of the parent, by code", body = RegionsResponse),
        (status = 400, description = "Not a 시도, 시군구 or 읍면동 code"),
        (status = 404, description = "No such region, or it split into several"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn regions(
    reading: Reading,
    Query(params): Query<RegionParams>,
) -> Result<Response, Refusal> {
    let parent = params
        .parent
        .map(|parent| parent.trim().to_owned())
        .filter(|parent| !parent.is_empty());
    let level = parent.as_deref().map(level_of).transpose()?;
    let (resolved_parent, regions) = reading
        .open()
        .regions
        .children(parent.as_deref().zip(level))
        .ok_or_else(|| {
            Refusal(
                StatusCode::NOT_FOUND,
                "no such region, or it split into several".to_owned(),
            )
        })?;
    let answer = RegionsResponse {
        parent,
        resolved_parent,
        regions,
    };
    Ok(told(answer))
}

/// The level of a parent asked for.
fn level_of(parent: &str) -> Result<Level, Refusal> {
    parent
        .bytes()
        .all(|byte| byte.is_ascii_digit())
        .then(|| Level::of_prefix(parent.len()))
        .flatten()
        .filter(|level| level.child().is_some())
        .ok_or_else(|| {
            Refusal(
                StatusCode::BAD_REQUEST,
                "parent must be a 시도 (2 digits), 시군구 (5) or 읍면동 (8) code".to_owned(),
            )
        })
}

/// The regions many codes stand for today.
///
/// # Errors
/// No code, too many, or one that is not 10 digits (400), or no edition was read yet (503).
#[utoipa::path(
    get,
    path = "/v1/regions:lookup",
    security(()),
    params(RegionLookupParams),
    responses(
        (status = 200, description = "The region in force each code stands for, if one does", body = RegionLookupResponse),
        (status = 400, description = "Not 1 to 200 legal-dong codes of 10 digits separated by commas"),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn region_lookup(
    reading: Reading,
    Query(params): Query<RegionLookupParams>,
) -> Result<Response, Refusal> {
    let mut codes: Vec<String> = Vec::new();
    for code in params.codes.split(',') {
        if !codes.iter().any(|seen| seen == code) {
            codes.push(code.to_owned());
        }
    }
    let legal_dong = |code: &String| code.len() == 10 && code.bytes().all(|b| b.is_ascii_digit());
    if codes.len() > LOOKUP_CODES || !codes.iter().all(legal_dong) {
        return Err(Refusal(
            StatusCode::BAD_REQUEST,
            format!("codes must be 1 to {LOOKUP_CODES} legal-dong codes of 10 digits, separated by commas"),
        ));
    }
    let regions = &reading.open().regions;
    let found = codes.into_iter().map(|code| regions.found(code)).collect();
    Ok(told(RegionLookupResponse { found }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_prefix_names_its_level_and_the_level_below() {
        assert_eq!(Level::of_prefix(2), Some(Level::Sido));
        assert_eq!(
            Level::of_prefix(5).and_then(Level::child),
            Some(Level::LegalDong)
        );
        assert_eq!(Level::of_prefix(8).and_then(Level::child), Some(Level::Ri));
        assert_eq!(Level::of_prefix(10).and_then(Level::child), None);
        assert_eq!(Level::of_prefix(3), None);
        assert_eq!(Level::of_code("9900000000"), Level::Sido);
        assert_eq!(Level::of_code("9999900000"), Level::Sigungu);
        assert_eq!(Level::of_code("9999910100"), Level::LegalDong);
        assert_eq!(Level::of_code("9999910121"), Level::Ri);
        assert_eq!(padded("99"), "9900000000");
        assert_eq!(padded("99999101"), "9999910100");
    }
}
