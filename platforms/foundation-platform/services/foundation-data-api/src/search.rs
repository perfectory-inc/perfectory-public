//! `GET /v1/search`: names by kind from the search engine, lot numbers and road addresses from the
//! parcel copy, in one answer per keystroke (owner 2026-12-20: a road address is found as a lot
//! number is).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use meilisearch_sdk::search::{MatchingStrategies, SearchQuery, SearchResult, SearchResults};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{lot, places::with_copy, AppState};

/// The longest query taken, in characters.
const MAX_QUERY_CHARS: usize = 100;
/// Names per kind when the caller names no limit, and the most it may ask.
const DEFAULT_LIMIT: usize = 5;
const MAX_LIMIT: usize = 20;
/// Dongs a lot number is looked up in, and roads a building number: the best few the engine found
/// for the words before it.
const LOT_DONGS: usize = 3;

/// The query.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct SearchParams {
    /// What was typed so far.
    pub q: String,
    /// The map's centre: names nearest it first.
    pub lat: Option<f64>,
    /// The map's centre: names nearest it first.
    pub lon: Option<f64>,
    /// Names per kind (default 5, at most 20).
    pub limit: Option<usize>,
}

/// The answer: names grouped by kind, and the parcels a lot number or a road address names.
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchResponse {
    /// The query as read.
    pub query: String,
    /// One group per kind, in the contract's order, each nearest first when a centre was given.
    pub groups: Vec<SearchGroup>,
    /// The parcels of the number the query ends with: as a lot number in the dongs its words name,
    /// then as a building number on the roads they name.
    pub lots: Vec<LotHit>,
    /// The parcels that ended (split, merged) under the very lot number typed, when no parcel standing has or had it.
    pub ended_lots: Vec<LotHit>,
}

/// The names of one kind.
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchGroup {
    /// `complex`, `region` or `factory`.
    pub kind: String,
    /// Best first.
    pub hits: Vec<NameHit>,
}

/// A name found.
#[derive(Debug, Serialize, ToSchema)]
pub struct NameHit {
    /// The name's id (`<kind>:<source key>`).
    pub name_id: String,
    /// The name.
    pub name: String,
    /// The name as shown, with what tells it apart.
    pub display_name: String,
    /// Its 시도 code.
    pub sido: Option<String>,
    /// Its 시군구 code.
    pub sigungu: Option<String>,
    /// Its legal-dong code.
    pub legal_dong_code: Option<String>,
    /// The place it names.
    pub place_id: Option<String>,
    /// The industrial complex it names.
    pub complex_id: Option<String>,
    /// Where it is.
    pub lat: Option<f64>,
    /// Where it is.
    pub lon: Option<f64>,
    /// What the factory register says of a factory whose parcel was not found: it has no place and no point.
    pub register: Option<FactoryRegister>,
    /// Exact: the words typed are all of its name, a former one or one it goes by (`lot::is_name`). Similar: a near one.
    pub matched: LotMatch,
}

/// A factory as its register writes it.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct FactoryRegister {
    /// Its address, as written.
    pub address: Option<String>,
    /// The industrial complex it names.
    pub complex_name: Option<String>,
    /// What it makes.
    pub products: Option<String>,
}

/// How the typed words name a name, a lot's dong or an address's road.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum LotMatch {
    /// Word for word (`lot::names`): the answer.
    Exact,
    /// Its last word only near what was typed, the words above it exact (`lot::names_above`): a
    /// candidate to offer apart from the answer.
    Similar,
}

/// A parcel a lot number or a road address names.
#[derive(Debug, Serialize, ToSchema)]
pub struct LotHit {
    /// The parcel's PNU.
    pub pnu: String,
    /// Its place.
    pub place_id: String,
    /// The dong's name and the lot number, or the road's and the building number, as a person
    /// writes it.
    pub label: String,
    /// Exact: the dong or road the words name. Similar: a near one under the regions typed.
    pub matched: LotMatch,
    /// The parcel's earlier PNU, when that is the number typed and `pnu` the one it has now.
    pub was: Option<String>,
    /// Of a parcel that ended: the place standing on its spot today (`GET /v1/places/{place_id}` `now_at`), where to
    /// look and not the same land; none when the map draws no parcel there now.
    pub now_at: Option<String>,
}

/// What a lot number names: apart, so that no screen takes a lot that ended for one that stands.
#[derive(Debug, Default)]
pub struct Lots {
    /// The parcels standing today.
    pub standing: Vec<LotHit>,
    /// The parcels that ended under the very number typed, when no parcel standing has or had it.
    pub ended: Vec<LotHit>,
}

/// How `place` names a hit whose whole names are `names`: exact, near under the regions it gives,
/// or not at all (another region's same number is never offered).
fn fit(
    place: &str,
    names: &[String],
    synonyms: &BTreeMap<String, Vec<String>>,
) -> Option<LotMatch> {
    if names.iter().any(|name| lot::names(place, name, synonyms)) {
        Some(LotMatch::Exact)
    } else if names
        .iter()
        .any(|name| lot::names_above(place, name, synonyms))
    {
        Some(LotMatch::Similar)
    } else {
        None
    }
}

/// A name as the engine holds it.
#[derive(Debug, Deserialize)]
struct NameDocument {
    name_id: String,
    name: String,
    display_name: String,
    sido: Option<String>,
    sigungu: Option<String>,
    legal_dong_code: Option<String>,
    place_id: Option<String>,
    complex_id: Option<String>,
    #[serde(rename = "_geo")]
    geo: Option<Geo>,
    #[serde(default)]
    register: Option<FactoryRegister>,
    /// The former names a region is found by.
    #[serde(default)]
    aliases: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Geo {
    lat: f64,
    lng: f64,
}

impl NameDocument {
    /// The name as `query`, the words typed, finds it.
    fn found_by(self, query: &str, synonyms: &BTreeMap<String, Vec<String>>) -> NameHit {
        // A region is shown after the regions it lies in; any other name has nothing above it.
        let above = self
            .display_name
            .strip_suffix(&self.name)
            .unwrap_or_default();
        let exact = std::iter::once(&self.name)
            .chain(&self.aliases)
            .any(|name| lot::is_name(query, above, name, synonyms));
        NameHit {
            matched: if exact {
                LotMatch::Exact
            } else {
                LotMatch::Similar
            },
            name_id: self.name_id,
            name: self.name,
            display_name: self.display_name,
            sido: self.sido,
            sigungu: self.sigungu,
            legal_dong_code: self.legal_dong_code,
            place_id: self.place_id,
            complex_id: self.complex_id,
            lat: self.geo.as_ref().map(|geo| geo.lat),
            lon: self.geo.as_ref().map(|geo| geo.lng),
            register: self.register,
        }
    }
}

/// A refusal, as JSON.
pub struct Refusal(pub(crate) StatusCode, pub(crate) String);

impl IntoResponse for Refusal {
    fn into_response(self) -> Response {
        (self.0, Json(serde_json::json!({ "error": self.1 }))).into_response()
    }
}

/// Searches names and lot numbers.
///
/// # Errors
/// An empty or too long query or half a centre (400), or the engine or the parcel copy did not
/// answer (503).
#[utoipa::path(
    get,
    path = "/v1/search",
    security(()),
    params(SearchParams),
    responses(
        (status = 200, description = "Names by kind and the parcels of a lot number", body = SearchResponse),
        (status = 400, description = "An empty or too long query, or half a centre"),
        (status = 503, description = "The search engine did not answer")
    )
)]
pub async fn search(
    State(state): State<AppState>,
    Query(params): Query<SearchParams>,
) -> Result<Json<SearchResponse>, Refusal> {
    let Read { query, near, limit } = read(&params)?;
    let typed_lot = lot::parse(&query);

    // One request to the engine: a query per kind, and one for the dongs of a lot number.
    let index = state.search.index(state.index.as_ref());
    let filters: Vec<String> = state
        .kinds
        .iter()
        .map(|kind| format!("kind = \"{kind}\""))
        .collect();
    let region_filter = "kind = \"region\"".to_owned();
    let road_filter = format!("kind = \"{}\"", state.road_kind);
    // A building number has no 산: `산 12` is a lot number only; `지하 12` is a building number only.
    let road_words = typed_lot
        .as_ref()
        .filter(|typed| !typed.mountain)
        .and_then(|typed| lot::road_words(&typed.place));
    let typed_parcel = typed_lot.as_ref().filter(|typed| !typed.underground);
    let sort: Vec<String> = near
        .map(|centre| vec![nearest_first(centre)])
        .unwrap_or_default();
    let sort: Vec<&str> = sort.iter().map(String::as_str).collect();
    let mut multi = state.search.multi_search();
    for filter in &filters {
        multi.with_search_query(named(&index, &query, filter, limit, &sort, false));
    }
    if let Some(typed) = typed_parcel {
        multi.with_search_query(named(
            &index,
            &typed.place,
            &region_filter,
            LOT_DONGS * 2,
            &sort,
            true,
        ));
    }
    if let Some(words) = &road_words {
        multi.with_search_query(named(
            &index,
            words,
            &road_filter,
            LOT_DONGS * 2,
            &sort,
            true,
        ));
    }
    let mut answered = multi.execute::<NameDocument>().await.map_err(|error| {
        tracing::warn!(%error, "the search engine did not answer");
        Refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "search is unavailable".to_owned(),
        )
    })?;
    leave_out_lesser_typos(&mut answered.results);
    let mut results = answered.results.into_iter();
    let groups: Vec<SearchGroup> = state
        .kinds
        .iter()
        .zip(results.by_ref())
        .map(|(kind, found)| SearchGroup {
            kind: kind.clone(),
            hits: found
                .hits
                .into_iter()
                .map(|hit| hit.result.found_by(&query, &state.synonyms))
                .collect(),
        })
        .collect();
    let dongs =
        typed_parcel.and_then(|typed| Some(dongs_of(results.next()?, typed, &state.synonyms)));
    let roads = road_words
        .as_ref()
        .and_then(|words| Some(roads_of(results.next()?, words, &state.synonyms)));
    let lots = lots(
        &state,
        typed_lot,
        dongs.unwrap_or_default(),
        road_words.is_some(),
        roads.unwrap_or_default(),
        near,
        limit,
    )
    .await?;
    Ok(Json(SearchResponse {
        query,
        groups,
        lots: lots.standing,
        ended_lots: lots.ended,
    }))
}

/// The parcels of a typed number: its lot in each of `dongs`, then, when it may be a building's (`on_a_road`), its building
/// on the road typed and on each of `roads`, the engine's.
async fn lots(
    state: &AppState,
    typed_lot: Option<lot::Lot>,
    dongs: Vec<(String, String, LotMatch)>,
    on_a_road: bool,
    roads: Vec<Road>,
    near: Option<(f64, f64)>,
    limit: usize,
) -> Result<Lots, Refusal> {
    let Some(typed) = typed_lot.filter(|_| state.copy.now().is_some()) else {
        return Ok(Lots::default());
    };
    with_copy(state, move |state, connection| {
        let tables = LotTables {
            parcels: &state.parcel_table,
            moves: &state.regions.moves_table,
            regions: &state.regions.table,
            codes: &state.places.codes_table,
            places: &state.places.current_table,
            unit: &state.parcel_unit,
            status: &state.parcel_status,
        };
        let Lots {
            standing: mut hits,
            ended,
        } = lots_of(connection, &tables, &dongs, &typed, limit)?;
        let mut roads = roads;
        let named = if on_a_road {
            let regions = &state.regions.table;
            under(connection, regions, &typed.place, &state.synonyms, near)?
        } else {
            Vec::new()
        };
        // Shown in every region the words name.
        roads.retain(|road| {
            road.matched != LotMatch::Exact || named.iter().all(|named| named.name != road.name)
        });
        let asked: BTreeSet<&str> = named
            .iter()
            .map(|road| road.name.as_str())
            .chain(roads.iter().map(|road| road.name.as_str()))
            .collect();
        let addresses = addresses(connection, &state.road_table, &asked, &typed)?;
        hits.extend(addresses_under(&addresses, &named, &typed, limit));
        hits.extend(addresses_of(&addresses, &roads, &typed, limit));
        Ok(Lots {
            standing: best(hits, limit),
            ended,
        })
    })
    .await
}

/// The first `limit` of `hits`, each address once: the answers before the candidates, each in the order found.
fn best(mut hits: Vec<LotHit>, limit: usize) -> Vec<LotHit> {
    let mut seen = HashSet::new();
    hits.sort_by_key(|hit| hit.matched);
    hits.retain(|hit| seen.insert((hit.pnu.clone(), hit.label.clone())));
    hits.truncate(limit);
    hits
}

/// The dongs a lot number may lie in: the region hits with a legal-dong code `typed` names
/// (`fit`), the exact ones first.
fn dongs_of(
    found: SearchResults<NameDocument>,
    typed: &lot::Lot,
    synonyms: &BTreeMap<String, Vec<String>>,
) -> Vec<(String, String, LotMatch)> {
    let mut dongs: Vec<(String, String, LotMatch)> = found
        .hits
        .into_iter()
        .filter_map(|hit| {
            let names = lot::region_names(&hit.result.display_name, &hit.result.aliases);
            let matched = fit(&typed.place, &names, synonyms)?;
            let code = hit.result.legal_dong_code?;
            lot::is_dong_code(&code).then_some((code, hit.result.display_name, matched))
        })
        .collect();
    dongs.sort_by_key(|dong| dong.2);
    dongs.truncate(LOT_DONGS);
    dongs
}

/// The roads a building number may stand on: the road hits with their sigungu `words`
/// (`lot::road_words`) name (`fit`), the exact ones first.
fn roads_of(
    found: SearchResults<NameDocument>,
    words: &str,
    synonyms: &BTreeMap<String, Vec<String>>,
) -> Vec<Road> {
    let mut roads: Vec<Road> = found
        .hits
        .into_iter()
        .filter_map(|hit| {
            let matched = fit(
                words,
                std::slice::from_ref(&hit.result.display_name),
                synonyms,
            )?;
            Some(Road {
                sigungu: hit.result.sigungu?,
                name: hit.result.name,
                shown: hit.result.display_name,
                matched,
            })
        })
        .collect();
    roads.sort_by_key(|road| road.matched);
    roads.truncate(LOT_DONGS);
    roads
}

/// The engine's sort by distance from `(lat, lon)`: the field is `_geo`, the expression `_geoPoint`.
fn nearest_first((lat, lon): (f64, f64)) -> String {
    format!("_geoPoint({lat}, {lon}):asc")
}

/// Leaves out of every group the hits found by a typo that match no more words than a hit found as typed does: beside
/// 가산동 itself 구산동 is no answer. With no hit as typed, or on more words, a typo is forgiven.
fn leave_out_lesser_typos(results: &mut [SearchResults<NameDocument>]) {
    let as_typed = results
        .iter()
        .flat_map(|found| &found.hits)
        .map(words_and_typos)
        .filter(|(_, typos)| *typos == 0)
        .map(|(words, _)| words)
        .max();
    let Some(as_typed) = as_typed else {
        return;
    };
    for found in results {
        found.hits.retain(|hit| {
            let (words, typos) = words_and_typos(hit);
            typos == 0 || words > as_typed
        });
    }
}

/// How many of the typed words `hit` matches and with how many typos, as the engine counted them; 0 of what it did
/// not say.
fn words_and_typos(hit: &SearchResult<NameDocument>) -> (u64, u64) {
    let count = |rule: &str, of: &str| {
        hit.ranking_score_details
            .as_ref()
            .and_then(|details| details.get(rule)?.get(of)?.as_u64())
            .unwrap_or_default()
    };
    (count("words", "matchingWords"), count("typo", "typoCount"))
}

/// One query of the multi-search: the words among the names of one filter, nearest first when a
/// centre came. The words of an address drop their most common first when not all match
/// (`경기 안산 고잔동` keeps 고잔동), a name's its last.
fn named<'a, Http: meilisearch_sdk::request::HttpClient>(
    index: &'a meilisearch_sdk::indexes::Index<Http>,
    words: &'a str,
    filter: &'a str,
    limit: usize,
    sort: &'a [&'a str],
    address: bool,
) -> SearchQuery<'a, Http> {
    let mut query = SearchQuery::new(index);
    query
        .with_query(words)
        .with_filter(filter)
        .with_limit(limit)
        // What `leave_out_lesser_typos` reads.
        .with_show_ranking_score_details(true);
    if address {
        query.with_matching_strategy(MatchingStrategies::FREQUENCY);
    }
    if !sort.is_empty() {
        query.with_sort(sort);
    }
    query.build()
}

/// The query as read.
struct Read {
    /// The words.
    query: String,
    /// The centre (latitude, longitude), if one came.
    near: Option<(f64, f64)>,
    /// Names per kind.
    limit: usize,
}

/// The query as read, or why it is refused.
fn read(params: &SearchParams) -> Result<Read, Refusal> {
    let query = params.q.trim().to_owned();
    if query.is_empty() || query.chars().count() > MAX_QUERY_CHARS {
        return Err(Refusal(
            StatusCode::BAD_REQUEST,
            format!("q must be 1 to {MAX_QUERY_CHARS} characters"),
        ));
    }
    let near = match (params.lat, params.lon) {
        (Some(lat), Some(lon))
            if (-90.0..=90.0).contains(&lat) && (-180.0..=180.0).contains(&lon) =>
        {
            Some((lat, lon))
        }
        (None, None) => None,
        _ => {
            return Err(Refusal(
                StatusCode::BAD_REQUEST,
                "lat and lon come together, as degrees".to_owned(),
            ))
        }
    };
    let limit = params.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    Ok(Read { query, near, limit })
}

/// The copy's tables a lot number reads.
pub struct LotTables<'a> {
    /// The registry's current parcel codes.
    pub parcels: &'a str,
    /// The 법정동 codes that moved, and where.
    pub moves: &'a str,
    /// The regions in force with their names.
    pub regions: &'a str,
    /// Every parcel code's place, by the one PNU-to-place rule.
    pub codes: &'a str,
    /// Every place's current row, sorted by place.
    pub places: &'a str,
    /// The unit and status of a served parcel among them.
    pub unit: &'a str,
    /// See `unit`.
    pub status: &'a str,
}

/// The parcels of `typed` in each of `dongs` (code, shown name), at most `limit` in all, by code.
///
/// A code that moved into a dong is asked too, and the very number typed among the dong's own earlier
/// ones: the one PNU-to-place rule (`codes`) names the place each of them was, shown by that place's
/// code and dong in force. A place no longer served (split or merged away) stands apart (`Lots::ended`).
///
/// # Errors
/// The copy cannot be read.
pub fn lots_of(
    connection: &duckdb::Connection,
    tables: &LotTables<'_>,
    dongs: &[(String, String, LotMatch)],
    typed: &lot::Lot,
    limit: usize,
) -> anyhow::Result<Lots> {
    let LotTables {
        regions,
        places,
        unit,
        status,
        ..
    } = tables;
    let read = LotRead::of(connection, tables, dongs, typed)?;
    // One place at a time by the order its table is in: a join to the parcels reads every parcel of the nation.
    let mut served = connection.prepare(&format!(
        "SELECT CASE WHEN status = ? THEN current_code END FROM {places} WHERE place_id = ? AND unit = ?"
    ))?;
    // A place's code in force, if it stands today.
    let mut code_now = |place_id: &str| -> anyhow::Result<Option<String>> {
        Ok(served
            .query_map(duckdb::params![status, place_id, unit], |row| row.get(0))?
            .next()
            .transpose()?
            .flatten())
    };
    let mut region = connection.prepare(&format!(
        "SELECT full_name FROM {regions} WHERE code = left(?, 10)"
    ))?;
    let mut hits: Vec<LotHit> = Vec::new();
    let mut ended: Vec<LotHit> = Vec::new();
    for (code, shown, matched) in dongs {
        let left = limit.saturating_sub(hits.len());
        hits.extend(
            read.now_in(code)
                .take(left)
                .map(|(pnu, place_id)| LotHit::of(pnu, place_id, shown, *matched)),
        );
        for (old, place_id) in read.earlier_in(code) {
            if hits.len() >= limit {
                break;
            }
            // Most lots kept their number: the new code's range has given their place already.
            if hits.iter().any(|hit| hit.place_id == *place_id) {
                continue;
            }
            let Some(pnu) = code_now(place_id)? else {
                continue;
            };
            let elsewhere = if pnu.starts_with(code.as_str()) {
                None
            } else {
                region
                    .query_map([&pnu], |row| row.get::<_, String>(0))?
                    .next()
                    .transpose()?
            };
            let dong = elsewhere.as_deref().unwrap_or(shown);
            hits.push(LotHit {
                was: (*old != pnu).then(|| old.clone()),
                ..LotHit::of(&pnu, place_id, dong, *matched)
            });
        }
        if *matched != LotMatch::Exact || read.now_in(code).any(|(pnu, _)| read.is_typed(pnu)) {
            continue;
        }
        let mut gone: Vec<LotHit> = Vec::new();
        let mut stands = false;
        for (old, place_id) in read.earlier_in(code).filter(|(old, _)| read.is_typed(old)) {
            stands |= code_now(place_id)?.is_some();
            gone.push(LotHit {
                now_at: crate::places::now_at(connection, places, (*unit, *status), place_id)?,
                ..LotHit::of(old, place_id, shown, *matched)
            });
        }
        if !stands {
            ended.append(&mut gone);
        }
    }
    ended.truncate(limit);
    Ok(Lots {
        standing: hits,
        ended,
    })
}

impl LotHit {
    /// The parcel `pnu`, shown under `dong`.
    fn of(pnu: &str, place_id: &str, dong: &str, matched: LotMatch) -> Self {
        Self {
            label: lot::written(pnu)
                .map_or_else(|| pnu.to_owned(), |number| format!("{dong} {number}")),
            pnu: pnu.to_owned(),
            place_id: place_id.to_owned(),
            matched,
            was: None,
            now_at: None,
        }
    }
}

/// What the copy holds of a typed lot number: one read of each table for every dong, sorted here (`DuckDB` reads a
/// table twice for an ORDER BY with a LIMIT).
struct LotRead {
    /// The codes in force with their places.
    now: Vec<(String, String)>,
    /// Each dong's code beside every code that moved into it, its own among them.
    moved: Vec<(String, String)>,
    /// The codes those dongs ever held with the places they were.
    earlier: Vec<(String, String)>,
    /// The last nine digits of the very number typed.
    whole: String,
}

impl LotRead {
    fn of(
        connection: &duckdb::Connection,
        tables: &LotTables<'_>,
        dongs: &[(String, String, LotMatch)],
        typed: &lot::Lot,
    ) -> anyhow::Result<Self> {
        let codes: Vec<String> = dongs.iter().map(|(code, ..)| code.clone()).collect();
        let mut moved: Vec<(String, String)> = if codes.is_empty() {
            Vec::new()
        } else {
            connection
                .prepare(&format!(
                    "SELECT current_code, code FROM {} \
                     WHERE current_code IN ({}) AND code <> current_code",
                    tables.moves,
                    vec!["?"; codes.len()].join(", ")
                ))?
                .query_map(duckdb::params_from_iter(&codes), |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })?
                .collect::<Result<_, _>>()?
        };
        moved.extend(codes.iter().map(|code| (code.clone(), code.clone())));
        moved.sort();
        let olds: Vec<String> = moved.iter().map(|(_, old)| old.clone()).collect();
        let mut whole = lot::prefix("", typed);
        if typed.sub.is_none() {
            whole.push_str("0000");
        }
        Ok(Self {
            now: in_ranges(connection, tables.parcels, &codes, typed)?,
            earlier: in_ranges(connection, tables.codes, &olds, typed)?,
            moved,
            whole,
        })
    }

    /// Whether `pnu` is the very number typed, not one that only begins as it does.
    fn is_typed(&self, pnu: &str) -> bool {
        pnu.ends_with(&self.whole)
    }

    /// The numbers in force in the dong `code`.
    fn now_in<'a>(&'a self, code: &'a str) -> impl Iterator<Item = &'a (String, String)> {
        self.now
            .iter()
            .filter(move |(pnu, _)| pnu.starts_with(code))
    }

    /// The numbers of the codes that moved into `code`, and of its own the very number typed.
    fn earlier_in<'a>(&'a self, code: &'a str) -> impl Iterator<Item = &'a (String, String)> {
        self.moved
            .iter()
            .filter(move |(current, _)| current == code)
            .flat_map(move |(_, old)| {
                self.earlier.iter().filter(move |(pnu, _)| {
                    pnu.starts_with(old.as_str()) && (old != code || self.is_typed(pnu))
                })
            })
    }
}

/// The codes of `table` that `typed` names in each dong of `dongs`, with their places, in the codes' order.
fn in_ranges(
    connection: &duckdb::Connection,
    table: &str,
    dongs: &[String],
    typed: &lot::Lot,
) -> anyhow::Result<Vec<(String, String)>> {
    if dongs.is_empty() {
        return Ok(Vec::new());
    }
    let ranges = vec!["(pnu >= ? AND pnu < ?)"; dongs.len()].join(" OR ");
    // ':' follows '9': every code with the prefix sorts below it.
    let bounds = dongs.iter().flat_map(|dong| {
        let from = lot::prefix(dong, typed);
        let until = format!("{from}:");
        [from, until]
    });
    let mut found: Vec<(String, String)> = connection
        .prepare(&format!("SELECT pnu, place_id FROM {table} WHERE {ranges}"))?
        .query_map(duckdb::params_from_iter(bounds), |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?
        .collect::<Result<_, _>>()?;
    found.sort();
    Ok(found)
}

/// A road the engine found for the words before a building number.
#[derive(Debug, Clone)]
pub struct Road {
    /// Its 시군구 code.
    pub sigungu: String,
    /// Its name (도로명).
    pub name: String,
    /// Its name as shown, with its 시군구.
    pub shown: String,
    /// How the typed words name it.
    pub matched: LotMatch,
}

/// A road by its whole name in the 시군구 that may hold it: each one's code and full name, best first.
pub struct NamedRoad {
    name: String,
    sigungu: Vec<(String, String)>,
}

/// The roads `place` may name, the longest name first: its last word, and what is left of that after regions typed in it
/// with no space (`lot::roads_in`).
///
/// Each comes in the 시군구 the words before it name and in every one when none is typed, the nearest to `near` first and
/// by code without it.
///
/// Read of the copy, not asked of the engine: it cannot tell `가나대로` from `가나대로1길` … under a region typed in
/// part, nor one city's `가나대로` from another's, so the road itself was past the few it is asked for (2026-12-24).
///
/// # Errors
/// The copy cannot be read.
pub fn under(
    connection: &duckdb::Connection,
    regions: &str,
    place: &str,
    synonyms: &BTreeMap<String, Vec<String>>,
    near: Option<(f64, f64)>,
) -> anyhow::Result<Vec<NamedRoad>> {
    let mut roads: Vec<NamedRoad> = Vec::new();
    if !place.ends_with(['로', '길']) {
        return Ok(roads);
    }
    let typed: String = place.split_whitespace().collect();
    let (lat, lon) = near.unzip();
    // Each 시군구, and each dong and ri whose name is typed: a 시군구 is read by its own name and by those of it.
    let rows = connection
        .prepare(&format!(
            "SELECT left(code, 5), full_name, right(code, 5) = '00000' FROM {regions} \
             WHERE substr(code, 3, 3) <> '000' AND (right(code, 5) = '00000' OR contains(?, name)) \
             ORDER BY (lat - ?::DOUBLE) ^ 2 + ((lon - ?::DOUBLE) * cos(radians(lat))) ^ 2 NULLS LAST, code"
        ))?
        .query_map(duckdb::params![typed, lat, lon], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, bool>(2)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let (sigungu, dongs): (Vec<_>, Vec<_>) = rows.into_iter().partition(|(_, _, whole)| *whole);
    for (code, shown, _) in sigungu {
        let typed_in_it = dongs.iter().filter(|(of, _, _)| *of == code);
        let regions = typed_in_it.map(|(_, full_name, _)| full_name);
        for region in std::iter::once(&shown).chain(regions) {
            for name in lot::roads_in(place, region, synonyms) {
                let at = roads.iter().position(|road| road.name == name);
                let at = at.unwrap_or_else(|| {
                    roads.push(NamedRoad {
                        name,
                        sigungu: Vec::new(),
                    });
                    roads.len() - 1
                });
                let held = &mut roads[at].sigungu;
                if held.last().is_none_or(|(last, _)| *last != code) {
                    held.push((code.clone(), shown.clone()));
                }
            }
        }
    }
    roads.sort_by_key(|road| std::cmp::Reverse(road.name.len()));
    Ok(roads)
}

/// A parcel of a building number on a road.
struct Address {
    /// In the order they are shown: above ground first, then by sub number and code.
    underground: bool,
    sub_no: i32,
    pnu: String,
    sigungu: String,
    road_name: String,
    place_id: String,
}

/// The parcels of the building number `typed` on every road called one of `names`, in the order they are shown.
///
/// One read for them all, sorted here: the table is in the order of the roads' names, and `DuckDB` reads it twice for
/// an ORDER BY with a LIMIT.
fn addresses(
    connection: &duckdb::Connection,
    table: &str,
    names: &BTreeSet<&str>,
    typed: &lot::Lot,
) -> anyhow::Result<Vec<Address>> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let (main, sub) = (i32::from(typed.main), typed.sub.map(i32::from));
    let mut asked: Vec<&dyn duckdb::ToSql> = vec![&main, &sub, &typed.underground];
    asked.extend(names.iter().map(|name| name as &dyn duckdb::ToSql));
    let mut found = connection
        .prepare(&format!(
            "SELECT underground, sub_no, pnu, sigungu, road_name, place_id FROM {table} \
             WHERE main_no = ? AND sub_no = coalesce(?, sub_no) AND (underground OR NOT ?) \
               AND road_name IN ({})",
            vec!["?"; names.len()].join(", ")
        ))?
        .query_map(asked.as_slice(), |row| {
            Ok(Address {
                underground: row.get(0)?,
                sub_no: row.get(1)?,
                pnu: row.get(2)?,
                sigungu: row.get(3)?,
                road_name: row.get(4)?,
                place_id: row.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    found.sort_by(|a, b| (a.underground, a.sub_no, &a.pnu).cmp(&(b.underground, b.sub_no, &b.pnu)));
    Ok(found)
}

/// The `addresses` on the first of `roads` that has one, at most `limit`: a building of the number itself in every 시군구
/// before one of its sub numbers.
fn addresses_under(
    addresses: &[Address],
    roads: &[NamedRoad],
    typed: &lot::Lot,
    limit: usize,
) -> Vec<LotHit> {
    roads
        .iter()
        .map(|road| addresses_on(addresses, road, typed, limit))
        .find(|hits| !hits.is_empty())
        .unwrap_or_default()
}

/// The `addresses` on `road`, at most `limit`, in the order of [`addresses_under`].
fn addresses_on(
    addresses: &[Address],
    road: &NamedRoad,
    typed: &lot::Lot,
    limit: usize,
) -> Vec<LotHit> {
    let ranks: HashMap<&str, (usize, &str)> = road
        .sigungu
        .iter()
        .enumerate()
        .map(|(rank, (code, full_name))| (code.as_str(), (rank, full_name.as_str())))
        .collect();
    let mut found: Vec<_> = addresses
        .iter()
        .filter(|address| address.road_name == road.name)
        .filter_map(|address| Some((address, *ranks.get(address.sigungu.as_str())?)))
        .collect();
    found.sort_by_key(|(address, (rank, _))| (address.underground, address.sub_no, *rank));
    found
        .into_iter()
        .take(limit)
        .map(|(address, (_, full_name))| {
            let shown = format!("{full_name} {}", road.name);
            address.hit(&shown, LotMatch::Exact, typed)
        })
        .collect()
}

impl Address {
    fn hit(&self, road: &str, matched: LotMatch, typed: &lot::Lot) -> LotHit {
        LotHit {
            pnu: self.pnu.clone(),
            place_id: self.place_id.clone(),
            label: format!(
                "{road} {}",
                building_number(typed, self.sub_no, self.underground)
            ),
            matched,
            was: None,
            now_at: None,
        }
    }
}

/// `typed`'s building number with the sub number and 지하 its row has.
fn building_number(typed: &lot::Lot, sub_no: i32, underground: bool) -> String {
    // An underground building's address says so (도로명주소 "지하 12").
    let under = if underground { "지하 " } else { "" };
    if sub_no == 0 {
        format!("{under}{}", typed.main)
    } else {
        format!("{under}{}-{sub_no}", typed.main)
    }
}

/// The `addresses` on each of `roads`, at most `limit` in all.
fn addresses_of(
    addresses: &[Address],
    roads: &[Road],
    typed: &lot::Lot,
    limit: usize,
) -> Vec<LotHit> {
    roads
        .iter()
        .flat_map(|road| {
            addresses
                .iter()
                .filter(|address| {
                    (&address.sigungu, &address.road_name) == (&road.sigungu, &road.name)
                })
                .map(|address| address.hit(&road.shown, road.matched, typed))
        })
        .take(limit)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLES: LotTables<'static> = LotTables {
        parcels: "parcel_codes",
        moves: "region_moves",
        regions: "regions",
        codes: "place_of_code",
        places: "place_current",
        unit: "parcel",
        status: "current",
    };

    /// A copy holding `parcels` and no moves.
    fn copy(parcels: &str) -> anyhow::Result<duckdb::Connection> {
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(&format!(
            "CREATE TABLE parcel_codes AS SELECT * FROM (VALUES {parcels}) AS t(pnu, place_id) ORDER BY pnu; \
             CREATE TABLE region_moves (code VARCHAR, current_code VARCHAR, status VARCHAR); \
             CREATE TABLE regions (code VARCHAR, name VARCHAR, full_name VARCHAR); \
             CREATE TABLE place_of_code (pnu VARCHAR, place_id VARCHAR); \
             CREATE TABLE place_current AS SELECT place_id, 'parcel' AS unit, 'current' AS status, \
               pnu AS current_code, NULL::VARCHAR AS redirect_to, NULL::VARCHAR AS now_at \
             FROM parcel_codes ORDER BY place_id;"
        ))?;
        Ok(connection)
    }

    #[test]
    fn a_lot_is_an_answer_word_for_word_a_candidate_near_under_the_regions_typed_and_never_elsewhere(
    ) {
        let synonyms = BTreeMap::new();
        let named = |dong: &str| vec![dong.to_owned()];
        let typed = "가상도 나상시 다상읍 라상리";
        assert_eq!(
            fit(typed, &named("가상도 나상시 다상읍 라상리"), &synonyms),
            Some(LotMatch::Exact)
        );
        assert_eq!(
            fit(
                "가상도 나상시 다상읍 라재리",
                &named("가상도 나상시 다상읍 라상리"),
                &synonyms
            ),
            Some(LotMatch::Similar),
            "a typo of the ri under the regions typed is offered as a candidate"
        );
        // Owner report 2026-12-22: another 도's near ri with the same number is not offered at all.
        assert_eq!(
            fit(typed, &named("마상도 바상군 사상읍 라문리"), &synonyms),
            None
        );
    }

    #[test]
    fn a_name_is_an_answer_when_all_of_it_is_typed_and_a_near_one_otherwise() -> anyhow::Result<()>
    {
        let found = |query: &str, name: &str, display_name: &str| {
            serde_json::from_value::<NameDocument>(serde_json::json!({
                "name_id": "x:1", "name": name, "display_name": display_name, "aliases": ["옛상동"]
            }))
            .map(|document| document.found_by(query, &BTreeMap::new()).matched)
        };
        let region = ("다상동", "가상시 나상구 다상동");
        for query in ["다상동", "나상구 다상동", "옛상동", "가상시 옛상동"] {
            assert_eq!(
                found(query, region.0, region.1)?,
                LotMatch::Exact,
                "{query}"
            );
        }
        for query in ["다상", "나상구", "마상구 다상동"] {
            assert_eq!(
                found(query, region.0, region.1)?,
                LotMatch::Similar,
                "{query}"
            );
        }
        // A factory is shown before the complex it stands in: the complex's name is not the factory's.
        let factory = ("(주)가상", "(주)가상 · 나상산업단지");
        assert_eq!(found("(주) 가상", factory.0, factory.1)?, LotMatch::Exact);
        assert_eq!(
            found("나상산업단지", factory.0, factory.1)?,
            LotMatch::Similar
        );
        Ok(())
    }

    #[test]
    fn a_lot_number_finds_the_parcels_of_its_prefix_in_each_dong() -> anyhow::Result<()> {
        let connection = copy(
            "('9999910100100120000', 'p1'), ('9999910100100120003', 'p2'), \
             ('9999910100100130000', 'p3'), ('9999910100200120000', 'p4'), \
             ('9999910200100120000', 'p5')",
        )?;
        let dongs = vec![
            (
                "9999910100".to_owned(),
                "가상시 가동".to_owned(),
                LotMatch::Exact,
            ),
            (
                "9999910200".to_owned(),
                "가상시 나동".to_owned(),
                LotMatch::Similar,
            ),
        ];
        let typed = lot::parse("가동 12").ok_or_else(|| anyhow::anyhow!("not a lot"))?;
        let hits = lots_of(&connection, &TABLES, &dongs, &typed, 10)?.standing;
        let found: Vec<(&str, &str)> = hits
            .iter()
            .map(|hit| (hit.place_id.as_str(), hit.label.as_str()))
            .collect();
        assert_eq!(
            found,
            [
                ("p1", "가상시 가동 12"),
                ("p2", "가상시 가동 12-3"),
                ("p5", "가상시 나동 12")
            ]
        );
        let matched: Vec<LotMatch> = hits.iter().map(|hit| hit.matched).collect();
        assert_eq!(
            matched,
            [LotMatch::Exact, LotMatch::Exact, LotMatch::Similar],
            "each hit carries its dong's match"
        );
        let typed = lot::parse("가동 산 12").ok_or_else(|| anyhow::anyhow!("not a lot"))?;
        let hits = lots_of(&connection, &TABLES, &dongs[..1], &typed, 10)?.standing;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].label, "가상시 가동 산 12");
        let typed = lot::parse("가동 12").ok_or_else(|| anyhow::anyhow!("not a lot"))?;
        let first = lots_of(&connection, &TABLES, &dongs, &typed, 1)?;
        assert_eq!(first.standing.len(), 1);
        Ok(())
    }

    #[test]
    fn a_dongs_old_code_finds_the_parcels_its_lot_numbers_became() -> anyhow::Result<()> {
        // 9999910300 moved into 9999910100: its 12 is now 9999910100100120000 (p1); its 13 is p3's
        // earlier code, now 14 (the rule names p3 for it); its 15 was p4, split away (no longer served).
        let connection = copy("('9999910100100120000', 'p1'), ('9999910100100140000', 'p3')")?;
        connection.execute_batch(
            "INSERT INTO region_moves VALUES ('9999910300', '9999910100', 'current'); \
             INSERT INTO regions VALUES ('9999910100', '가동', '가상시 가동'); \
             INSERT INTO place_of_code VALUES \
               ('9999910300100120000', 'p1'), ('9999910100100120000', 'p1'), \
               ('9999910300100130000', 'p3'), ('9999910100100140000', 'p3'), \
               ('9999910300100150000', 'p4'); \
             INSERT INTO place_current VALUES ('p4', 'parcel', 'retired', '9999910300100150000', NULL, NULL);",
        )?;
        let dongs = vec![(
            "9999910100".to_owned(),
            "가상시 가동".to_owned(),
            LotMatch::Exact,
        )];
        let found = |typed: &str| -> anyhow::Result<Vec<(String, String)>> {
            let typed = lot::parse(typed).ok_or_else(|| anyhow::anyhow!("not a lot"))?;
            Ok(lots_of(&connection, &TABLES, &dongs, &typed, 10)?
                .standing
                .into_iter()
                .map(|hit| (hit.place_id, hit.label))
                .collect())
        };
        // Found once though both codes lead to it, shown by the code in force.
        assert_eq!(
            found("가동 12")?,
            [("p1".to_owned(), "가상시 가동 12".to_owned())]
        );
        assert_eq!(
            found("가동 13")?,
            [("p3".to_owned(), "가상시 가동 14".to_owned())]
        );
        assert!(found("가동 15")?.is_empty());
        Ok(())
    }

    #[test]
    fn a_number_a_lot_left_leads_to_it_and_one_that_ended_is_told_apart() -> anyhow::Result<()> {
        // In one dong p1 went from 12 to 20, p2 (21) ended where p1 stands and p3 (22) took over the number p4 ended under.
        let connection = copy("('9999910100100200000', 'p1'), ('9999910100100220000', 'p3')")?;
        connection.execute_batch(
            "INSERT INTO place_of_code VALUES \
               ('9999910100100120000', 'p1'), ('9999910100100120001', 'p1'), ('9999910100100200000', 'p1'), \
               ('9999910100100210000', 'p2'), ('9999910100100210001', 'p5'), ('9999910100100220000', 'p3'); \
             INSERT INTO place_current VALUES \
               ('p2', 'parcel', 'historic', '9999910100100210000', NULL, 'p1'), \
               ('p4', 'parcel', 'historic', '9999910100100220000', NULL, NULL), \
               ('p5', 'parcel', 'historic', '9999910100100210001', NULL, NULL);",
        )?;
        let asked = |typed: &str, matched: LotMatch| -> anyhow::Result<_> {
            let typed = lot::parse(typed).ok_or_else(|| anyhow::anyhow!("not a lot"))?;
            let dongs = [("9999910100".to_owned(), "가상시 가동".to_owned(), matched)];
            let found = lots_of(&connection, &TABLES, &dongs, &typed, 10)?;
            let told = |hits: Vec<LotHit>| -> Vec<(String, Option<String>)> {
                hits.into_iter()
                    .map(|hit| (hit.label, hit.was.or(hit.now_at)))
                    .collect()
            };
            Ok((told(found.standing), told(found.ended)))
        };
        let lot = |label: &str, was: Option<&str>| (label.to_owned(), was.map(str::to_owned));
        assert_eq!(
            asked("가동 12", LotMatch::Exact)?,
            (
                vec![lot("가상시 가동 20", Some("9999910100100120000"))],
                vec![]
            )
        );
        assert_eq!(
            asked("가동 21", LotMatch::Exact)?,
            (vec![], vec![lot("가상시 가동 21", Some("p1"))]),
            "the number typed alone, not the 21-1 that ended too, with the place standing on its spot"
        );
        assert_eq!(asked("가동 21", LotMatch::Similar)?, (vec![], vec![]));
        assert_eq!(
            asked("가동 22", LotMatch::Exact)?,
            (vec![lot("가상시 가동 22", None)], vec![])
        );
        Ok(())
    }

    /// The labels `typed` (a road and a building number) finds in a copy of three 시군구, one with a side street.
    fn roads_found(typed: &str, near: Option<(f64, f64)>) -> anyhow::Result<Vec<String>> {
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE regions AS SELECT *, string_split(full_name, ' ')[-1] AS name FROM (VALUES \
               ('9900000000', '가상도', 1.0, 1.0), ('9991100000', '가상도 나상시', 1.0, 1.0), \
               ('9992200000', '가상도 다상시', 1.5, 1.5), ('9993300000', '가상도 라상군', NULL, NULL), \
               ('9991125000', '가상도 나상시 마상읍', NULL, NULL)) AS t(code, full_name, lat, lon); \
             CREATE TABLE road_addresses AS SELECT *, pnu AS place_id FROM (VALUES \
               ('99911', '가나대로', 1, 0, false, '1'), ('99911', '가나대로', 1, 2, false, '2'), \
               ('99911', '가나대로1길', 1, 0, false, '3'), ('99922', '가나대로', 1, 0, false, '4'), \
               ('99922', '나상가나대로', 7, 0, false, '7'), ('99911', '가나대로', 7, 0, false, '8'), \
               ('99933', '가나대로', 1, 0, false, '5'), ('99933', '가나대로', 7, 0, true, '6')) \
               AS t(sigungu, road_name, main_no, sub_no, underground, pnu);",
        )?;
        let typed = lot::parse(typed).ok_or_else(|| anyhow::anyhow!("not a number"))?;
        let roads = under(&connection, "regions", &typed.place, &BTreeMap::new(), near)?;
        let names = roads.iter().map(|road| road.name.as_str()).collect();
        let buildings = addresses(&connection, "road_addresses", &names, &typed)?;
        Ok(addresses_under(&buildings, &roads, &typed, 4)
            .into_iter()
            .map(|hit| hit.label)
            .collect())
    }

    #[test]
    fn a_road_under_a_region_typed_in_part_is_that_road_not_its_side_streets() -> anyhow::Result<()>
    {
        assert_eq!(
            roads_found("나상시 가나대로 1", None)?,
            ["가상도 나상시 가나대로 1", "가상도 나상시 가나대로 1-2"]
        );
        assert_eq!(
            roads_found("가상도 가나대로 지하 7", None)?,
            ["가상도 라상군 가나대로 지하 7"]
        );
        assert!(
            roads_found("마상시 가나대로 1", None)?.is_empty(),
            "no such region"
        );
        // A dong typed between them is no word of the road's name, known to the regions or not.
        for typed in ["나상시 마상읍 가나대로 1", "나상시 바상3동 가나대로 1"] {
            assert_eq!(
                roads_found(typed, None)?,
                ["가상도 나상시 가나대로 1", "가상도 나상시 가나대로 1-2"],
                "{typed}"
            );
        }
        assert!(
            roads_found("가나대로 9", None)?.is_empty(),
            "no such building"
        );
        Ok(())
    }

    #[test]
    fn a_road_typed_alone_is_every_region_that_has_the_building() -> anyhow::Result<()> {
        assert_eq!(
            roads_found("가나대로 1", None)?,
            [
                "가상도 나상시 가나대로 1",
                "가상도 다상시 가나대로 1",
                "가상도 라상군 가나대로 1",
                "가상도 나상시 가나대로 1-2",
            ]
        );
        assert_eq!(
            roads_found("가나대로 1", Some((1.4, 1.4)))?[0],
            "가상도 다상시 가나대로 1",
            "the nearest first"
        );
        Ok(())
    }

    /// Else the word is one no road is called, and a near lot of another city is all the answer.
    #[test]
    fn a_road_typed_with_no_space_is_the_road_below_the_regions_in_the_word() -> anyhow::Result<()>
    {
        for typed in [
            "나상시가나대로 1",
            "가상도나상시가나대로1",
            "가상도 나상시가나대로 1",
            "나상가나대로 1",
            "나상시마상읍가나대로 1",
            "나상시마상읍 가나대로 1",
        ] {
            assert_eq!(
                roads_found(typed, None)?,
                ["가상도 나상시 가나대로 1", "가상도 나상시 가나대로 1-2"],
                "{typed}"
            );
        }
        assert_eq!(
            roads_found("나상가나대로 7", None)?,
            ["가상도 다상시 나상가나대로 7"],
            "a road whose own name begins as a region's"
        );
        for typed in ["바상시가나대로 1", "바상시마상읍 가나대로 1"] {
            assert!(roads_found(typed, None)?.is_empty(), "{typed}");
        }
        Ok(())
    }

    /// 2026-12-24: near dongs' lots filled the answer, and the building the road names was never looked up.
    #[test]
    fn a_centre_sorts_by_the_expression_the_engine_reads() {
        assert_eq!(nearest_first((1.5, 2.25)), "_geoPoint(1.5, 2.25):asc");
    }

    /// What is left of each group's `(name, matching words, typos)`, the counts as the engine gives them.
    fn left(groups: &[&[(&str, u64, u64)]]) -> anyhow::Result<Vec<Vec<String>>> {
        let mut results = groups
            .iter()
            .map(|hits| {
                let hits: Vec<_> = hits
                    .iter()
                    .map(|(name, words, typos)| {
                        serde_json::json!({
                            "name_id": name, "name": name, "display_name": name,
                            "_rankingScoreDetails": {
                                "words": {"order": 0, "matchingWords": words, "maxMatchingWords": 3, "score": 1.0},
                                "typo": {"order": 1, "typoCount": typos, "maxTypoCount": 2, "score": 1.0},
                            },
                        })
                    })
                    .collect();
                Ok(serde_json::from_value(serde_json::json!({
                    "hits": hits, "processingTimeMs": 0, "query": ""
                }))?)
            })
            .collect::<anyhow::Result<Vec<SearchResults<NameDocument>>>>()?;
        leave_out_lesser_typos(&mut results);
        Ok(results
            .into_iter()
            .map(|found| found.hits.into_iter().map(|hit| hit.result.name).collect())
            .collect())
    }

    #[test]
    fn a_typo_is_no_answer_beside_as_many_words_as_typed() -> anyhow::Result<()> {
        // 가산동 60-3: across the groups, the one as typed.
        assert_eq!(
            left(&[
                &[("가산동", 1, 0), ("구산동", 1, 1)],
                &[("구산동재활원", 1, 1), ("고잔동지점", 1, 2)],
            ])?,
            [vec!["가산동"], vec![]]
        );
        // 가산동 대룡테크노: a typo that matches more words stays.
        assert_eq!(
            left(&[
                &[("가산동", 1, 0), ("구산동", 1, 1)],
                &[("갈산동 대룡테크노타운", 3, 1), ("구산동재활원", 1, 1)],
            ])?,
            [vec!["가산동"], vec!["갈산동 대룡테크노타운"]]
        );
        // 남똥: nothing as typed, so the typos are the answer.
        assert_eq!(
            left(&[&[("남동", 1, 1)], &[("남동공단", 1, 1)]])?,
            [vec!["남동"], vec!["남동공단"]]
        );
        // 가산디지털1로 168: the road as typed leaves out the names near it, and none found as typed.
        assert_eq!(
            left(&[
                &[("구산동리", 1, 1)],
                &[("가산시스템", 1, 0), ("가산디지털단지지점", 3, 2)],
                &[("가산디지털1로", 4, 0), ("가산디지털2로", 4, 2)],
            ])?,
            [vec![], vec!["가산시스템"], vec!["가산디지털1로"]]
        );
        Ok(())
    }

    #[test]
    fn a_near_name_never_takes_the_answers_place() {
        let hit = |pnu: &str, matched| LotHit {
            pnu: pnu.to_owned(),
            place_id: pnu.to_owned(),
            label: pnu.to_owned(),
            matched,
            was: None,
            now_at: None,
        };
        let hits = vec![
            hit("near1", LotMatch::Similar),
            hit("near2", LotMatch::Similar),
            hit("road", LotMatch::Exact),
            hit("road", LotMatch::Exact),
        ];
        let found: Vec<String> = best(hits, 2).into_iter().map(|hit| hit.pnu).collect();
        assert_eq!(found, ["road", "near1"]);
    }

    #[test]
    fn a_building_number_finds_its_parcels_on_each_road() -> anyhow::Result<()> {
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE road_addresses AS SELECT * FROM (VALUES \
               ('99999', '가나대로', 12, 0, true, '9999910100100050000', 'p5'), \
               ('99999', '가나대로', 12, 0, false, '9999910100100010000', 'p1'), \
               ('99999', '가나대로', 12, 3, false, '9999910100100020000', 'p2'), \
               ('99999', '가나대로', 13, 0, false, '9999910100100030000', 'p3'), \
               ('99998', '가나대로', 12, 0, false, '9999910200100010000', 'p4')) \
               AS t(sigungu, road_name, main_no, sub_no, underground, pnu, place_id);",
        )?;
        let roads = vec![
            Road {
                sigungu: "99999".to_owned(),
                name: "가나대로".to_owned(),
                shown: "가상도 하나시 가나대로".to_owned(),
                matched: LotMatch::Exact,
            },
            Road {
                sigungu: "99998".to_owned(),
                name: "가나대로".to_owned(),
                shown: "가상도 두나시 가나대로".to_owned(),
                matched: LotMatch::Similar,
            },
        ];
        let hits = |typed: &str, limit| -> anyhow::Result<Vec<LotHit>> {
            let typed = lot::parse(typed).ok_or_else(|| anyhow::anyhow!("not a number"))?;
            let names = BTreeSet::from(["가나대로"]);
            let buildings = addresses(&connection, "road_addresses", &names, &typed)?;
            Ok(addresses_of(&buildings, &roads, &typed, limit))
        };
        let found: Vec<(String, String)> = hits("가나대로 12", 10)?
            .into_iter()
            .map(|hit| (hit.place_id, hit.label))
            .collect();
        let want = [
            ("p1", "가상도 하나시 가나대로 12"),
            ("p2", "가상도 하나시 가나대로 12-3"),
            ("p5", "가상도 하나시 가나대로 지하 12"),
            ("p4", "가상도 두나시 가나대로 12"),
        ];
        assert_eq!(
            found,
            want.map(|(place, label)| (place.to_owned(), label.to_owned()))
        );
        let found = hits("가나대로 12-3", 10)?;
        assert_eq!(found.len(), 1, "a sub number names its building only");
        assert_eq!(found[0].pnu, "9999910100100020000");
        assert_eq!(hits("가나대로 12", 2)?.len(), 2);
        let found = hits("가나대로 지하 12", 10)?;
        assert_eq!(found.len(), 1, "지하 names the underground building only");
        assert_eq!(found[0].label, "가상도 하나시 가나대로 지하 12");
        Ok(())
    }
}
