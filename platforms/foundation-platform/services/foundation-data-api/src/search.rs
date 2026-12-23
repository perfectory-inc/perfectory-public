//! `GET /v1/search`: names by kind from the search engine, lot numbers and road addresses from the
//! parcel copy, in one answer per keystroke (owner 2026-12-20: a road address is found as a lot
//! number is).

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use meilisearch_sdk::search::{MatchingStrategies, SearchQuery, SearchResults};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{lot, AppState};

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
}

/// How the typed words name a lot's dong or an address's road.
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
    /// The former names a region is found by.
    #[serde(default)]
    aliases: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct Geo {
    lat: f64,
    lng: f64,
}

impl From<NameDocument> for NameHit {
    fn from(document: NameDocument) -> Self {
        Self {
            name_id: document.name_id,
            name: document.name,
            display_name: document.display_name,
            sido: document.sido,
            sigungu: document.sigungu,
            legal_dong_code: document.legal_dong_code,
            place_id: document.place_id,
            complex_id: document.complex_id,
            lat: document.geo.as_ref().map(|geo| geo.lat),
            lon: document.geo.as_ref().map(|geo| geo.lng),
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
        .map(|(lat, lon)| vec![format!("_geo({lat}, {lon}):asc")])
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
    let answered = multi.execute::<NameDocument>().await.map_err(|error| {
        tracing::warn!(%error, "the search engine did not answer");
        Refusal(
            StatusCode::SERVICE_UNAVAILABLE,
            "search is unavailable".to_owned(),
        )
    })?;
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
                .map(|hit| hit.result.into())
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
        road_words,
        roads.unwrap_or_default(),
        limit,
    )
    .await?;
    Ok(Json(SearchResponse {
        query,
        groups,
        lots,
    }))
}

/// The parcels of a typed number: its lot in each of `dongs`, then its building on the road `road_words` name and on
/// each of `roads`, the engine's.
async fn lots(
    state: &AppState,
    typed_lot: Option<lot::Lot>,
    dongs: Vec<(String, String, LotMatch)>,
    road_words: Option<String>,
    roads: Vec<Road>,
    limit: usize,
) -> Result<Vec<LotHit>, Refusal> {
    Ok(match (typed_lot, state.copy.now()) {
        (Some(typed), Some(parcels)) => {
            let state = state.clone();
            tokio::task::spawn_blocking(move || {
                let tables = LotTables {
                    parcels: &state.parcel_table,
                    moves: &state.regions.moves_table,
                    regions: &state.regions.table,
                    codes: &state.places.codes_table,
                    places: &state.places.current_table,
                    unit: &state.parcel_unit,
                    status: &state.parcel_status,
                };
                let mut hits = lots_of(&parcels, &tables, &dongs, &typed, limit)?;
                let left = limit.saturating_sub(hits.len());
                let mut named = match road_words {
                    Some(words) => roads_under(
                        &parcels,
                        &state.road_table,
                        &state.regions.table,
                        &words,
                        &state.synonyms,
                    )?,
                    None => Vec::new(),
                };
                for road in roads {
                    if !named
                        .iter()
                        .any(|had| had.sigungu == road.sigungu && had.name == road.name)
                    {
                        named.push(road);
                    }
                }
                let roads = named;
                hits.extend(addresses_of(
                    &parcels,
                    &state.road_table,
                    &roads,
                    &typed,
                    left,
                )?);
                // The answers before the candidates, each kind in the engine's order.
                hits.sort_by_key(|hit| hit.matched);
                anyhow::Ok(hits)
            })
            .await
            .map_err(|error| Refusal(StatusCode::INTERNAL_SERVER_ERROR, error.to_string()))?
            .map_err(|error| {
                tracing::warn!(%error, "the parcel copy did not answer");
                Refusal(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "lot numbers are unavailable".to_owned(),
                )
            })?
        }
        _ => Vec::new(),
    })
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
        .with_limit(limit);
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
/// A code that moved into a dong is asked too: the one PNU-to-place rule (`codes`) names the place
/// each of its lot numbers was, shown by that place's code and dong in force; a place no longer
/// served (split or merged away) is not shown.
///
/// # Errors
/// The copy cannot be read.
pub fn lots_of(
    parcels: &Arc<Mutex<duckdb::Connection>>,
    tables: &LotTables<'_>,
    dongs: &[(String, String, LotMatch)],
    typed: &lot::Lot,
    limit: usize,
) -> anyhow::Result<Vec<LotHit>> {
    let connection = parcels
        .lock()
        .map_err(|_| anyhow::anyhow!("the parcel copy's lock is poisoned"))?;
    let LotTables {
        parcels: table,
        moves,
        regions,
        codes,
        places,
        unit,
        status,
    } = tables;
    let mut statement = connection.prepare(&format!(
        "SELECT pnu, place_id FROM {table} WHERE pnu >= ? AND pnu < ? ORDER BY pnu LIMIT ?"
    ))?;
    let mut moved = connection.prepare(&format!(
        "SELECT code FROM {moves} WHERE current_code = ? AND code <> current_code ORDER BY code"
    ))?;
    let mut earlier = connection.prepare(&format!(
        "SELECT place_id FROM {codes} WHERE pnu >= ? AND pnu < ? ORDER BY pnu"
    ))?;
    // One place at a time by the order its table is in: a join to the parcels reads every parcel of the nation.
    let mut served = connection.prepare(&format!(
        "SELECT p.current_code, r.full_name FROM {places} p \
         LEFT JOIN {regions} r ON r.code = left(p.current_code, 10) \
         WHERE p.place_id = ? AND p.unit = ? AND p.status = ? AND p.current_code IS NOT NULL"
    ))?;
    let mut hits: Vec<LotHit> = Vec::new();
    for (code, shown, matched) in dongs {
        let from = lot::prefix(code, typed);
        // ':' follows '9': every code with the prefix sorts below it.
        let until = format!("{from}:");
        let left = i64::try_from(limit.saturating_sub(hits.len()))?;
        if left == 0 {
            break;
        }
        let rows = statement.query_map(duckdb::params![from, until, left], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        for row in rows {
            let (pnu, place_id) = row?;
            let label = lot::written(&pnu)
                .map_or_else(|| pnu.clone(), |number| format!("{shown} {number}"));
            hits.push(LotHit {
                pnu,
                place_id,
                label,
                matched: *matched,
            });
        }
        let olds = moved
            .query_map([code], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        for old in olds {
            let from = lot::prefix(&old, typed);
            let until = format!("{from}:");
            let were = earlier
                .query_map([from, until], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            for place_id in were {
                if hits.len() >= limit {
                    break;
                }
                // Most lots kept their number: the new code's range has given their place already.
                if hits.iter().any(|hit| hit.place_id == place_id) {
                    continue;
                }
                let now = served
                    .query_map(duckdb::params![place_id, unit, status], |row| {
                        Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
                    })?
                    .next()
                    .transpose()?;
                let Some((pnu, dong)) = now else {
                    continue;
                };
                let dong = dong.as_deref().unwrap_or(shown);
                let label = lot::written(&pnu)
                    .map_or_else(|| pnu.clone(), |number| format!("{dong} {number}"));
                hits.push(LotHit {
                    pnu,
                    place_id,
                    label,
                    matched: *matched,
                });
            }
        }
    }
    drop((statement, moved, earlier, served));
    drop(connection);
    Ok(hits)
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

/// The road the last of `words` names in each 시군구 the words before it name, where it has a building.
///
/// Read of the copy, not asked of the engine: it cannot tell `가나대로` from `가나대로1길` … under a region typed in
/// part, so the road itself was past the few it is asked for (2026-12-24). A road with no region typed is the engine's.
///
/// # Errors
/// The copy cannot be read.
pub fn roads_under(
    parcels: &Arc<Mutex<duckdb::Connection>>,
    table: &str,
    regions: &str,
    words: &str,
    synonyms: &BTreeMap<String, Vec<String>>,
) -> anyhow::Result<Vec<Road>> {
    let Some((above, name)) = words
        .rsplit_once(' ')
        .filter(|(_, name)| name.ends_with(['로', '길']))
    else {
        return Ok(Vec::new());
    };
    let connection = parcels
        .lock()
        .map_err(|_| anyhow::anyhow!("the parcel copy's lock is poisoned"))?;
    let mut under = connection
        .prepare(&format!(
            "SELECT left(code, 5), full_name FROM {regions} \
             WHERE right(code, 5) = '00000' AND substr(code, 3, 3) <> '000' ORDER BY code"
        ))?
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    under.retain(|(_, full_name)| lot::names(above, full_name, synonyms));
    let (Some((first, _)), Some((last, _))) = (under.first(), under.last()) else {
        return Ok(Vec::new());
    };
    let holding = connection
        .prepare(&format!(
            "SELECT DISTINCT sigungu FROM {table} WHERE sigungu BETWEEN ? AND ? AND road_name = ?"
        ))?
        .query_map([first.as_str(), last.as_str(), name], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(connection);
    Ok(under
        .into_iter()
        .filter(|(sigungu, _)| holding.contains(sigungu))
        .map(|(sigungu, full_name)| Road {
            sigungu,
            name: name.to_owned(),
            shown: format!("{full_name} {name}"),
            matched: LotMatch::Exact,
        })
        .collect())
}

/// The parcels of the building number `typed` on each of `roads`, at most `limit` in all.
///
/// # Errors
/// The copy cannot be read.
pub fn addresses_of(
    parcels: &Arc<Mutex<duckdb::Connection>>,
    table: &str,
    roads: &[Road],
    typed: &lot::Lot,
    limit: usize,
) -> anyhow::Result<Vec<LotHit>> {
    let connection = parcels
        .lock()
        .map_err(|_| anyhow::anyhow!("the parcel copy's lock is poisoned"))?;
    let mut statement = connection.prepare(&format!(
        "SELECT pnu, place_id, sub_no, underground FROM {table} \
         WHERE sigungu = ? AND road_name = ? AND main_no = ? AND sub_no = coalesce(?, sub_no) \
           AND (underground OR NOT ?) \
         ORDER BY underground, sub_no, pnu LIMIT ?"
    ))?;
    let mut hits = Vec::new();
    let sub = typed.sub.map(i32::from);
    for road in roads {
        let left = i64::try_from(limit.saturating_sub(hits.len()))?;
        if left == 0 {
            break;
        }
        let rows = statement.query_map(
            duckdb::params![
                road.sigungu,
                road.name,
                i32::from(typed.main),
                sub,
                typed.underground,
                left
            ],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i32>(2)?,
                    row.get::<_, bool>(3)?,
                ))
            },
        )?;
        for row in rows {
            let (pnu, place_id, sub_no, underground) = row?;
            let number = if sub_no == 0 {
                typed.main.to_string()
            } else {
                format!("{}-{sub_no}", typed.main)
            };
            // An underground building's address says so (도로명주소 "지하 12").
            let number = if underground {
                format!("지하 {number}")
            } else {
                number
            };
            hits.push(LotHit {
                pnu,
                place_id,
                label: format!("{} {number}", road.shown),
                matched: road.matched,
            });
        }
    }
    drop(statement);
    drop(connection);
    Ok(hits)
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
               pnu AS current_code FROM parcel_codes ORDER BY place_id;"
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
    fn a_lot_number_finds_the_parcels_of_its_prefix_in_each_dong() -> anyhow::Result<()> {
        let connection = copy(
            "('9999910100100120000', 'p1'), ('9999910100100120003', 'p2'), \
             ('9999910100100130000', 'p3'), ('9999910100200120000', 'p4'), \
             ('9999910200100120000', 'p5')",
        )?;
        let parcels = Arc::new(Mutex::new(connection));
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
        let hits = lots_of(&parcels, &TABLES, &dongs, &typed, 10)?;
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
        let hits = lots_of(&parcels, &TABLES, &dongs[..1], &typed, 10)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].label, "가상시 가동 산 12");
        let typed = lot::parse("가동 12").ok_or_else(|| anyhow::anyhow!("not a lot"))?;
        assert_eq!(lots_of(&parcels, &TABLES, &dongs, &typed, 1)?.len(), 1);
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
             INSERT INTO place_current VALUES ('p4', 'parcel', 'retired', '9999910300100150000');",
        )?;
        let parcels = Arc::new(Mutex::new(connection));
        let dongs = vec![(
            "9999910100".to_owned(),
            "가상시 가동".to_owned(),
            LotMatch::Exact,
        )];
        let found = |typed: &str| -> anyhow::Result<Vec<(String, String)>> {
            let typed = lot::parse(typed).ok_or_else(|| anyhow::anyhow!("not a lot"))?;
            Ok(lots_of(&parcels, &TABLES, &dongs, &typed, 10)?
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
    fn a_road_under_a_region_typed_in_part_is_that_road_not_its_side_streets() -> anyhow::Result<()>
    {
        let connection = copy("('9999910100100120000', 'p1')")?;
        connection.execute_batch(
            "INSERT INTO regions VALUES ('9900000000', '가상도', '가상도'), \
               ('9991100000', '나상시', '가상도 나상시'), ('9992200000', '다상시', '가상도 다상시'), \
               ('9993300000', '라상군', '가상도 라상군'), ('9991110100', '가동', '가상도 나상시 가동'); \
             CREATE TABLE road_addresses AS SELECT * FROM (VALUES \
               ('99911', '가나대로'), ('99911', '가나대로1길'), ('99933', '가나대로'), ('99922', '다른길')) \
               AS t(sigungu, road_name);",
        )?;
        let parcels = Arc::new(Mutex::new(connection));
        let synonyms = BTreeMap::new();
        let found = |words: &str| -> anyhow::Result<Vec<String>> {
            Ok(
                roads_under(&parcels, "road_addresses", "regions", words, &synonyms)?
                    .into_iter()
                    .map(|road| road.shown)
                    .collect(),
            )
        };
        assert_eq!(found("나상시 가나대로")?, ["가상도 나상시 가나대로"]);
        assert_eq!(
            found("가상도 가나대로")?,
            ["가상도 나상시 가나대로", "가상도 라상군 가나대로"]
        );
        assert!(found("다상시 가나대로")?.is_empty(), "no building of it");
        assert!(found("가나대로")?.is_empty(), "no region typed");
        Ok(())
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
        let parcels = Arc::new(Mutex::new(connection));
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
        let typed = lot::parse("가나대로 12").ok_or_else(|| anyhow::anyhow!("not a number"))?;
        let found: Vec<(String, String)> =
            addresses_of(&parcels, "road_addresses", &roads, &typed, 10)?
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
        let typed = lot::parse("가나대로 12-3").ok_or_else(|| anyhow::anyhow!("not a number"))?;
        let found = addresses_of(&parcels, "road_addresses", &roads, &typed, 10)?;
        assert_eq!(found.len(), 1, "a sub number names its building only");
        assert_eq!(found[0].pnu, "9999910100100020000");
        let typed = lot::parse("가나대로 12").ok_or_else(|| anyhow::anyhow!("not a number"))?;
        assert_eq!(
            addresses_of(&parcels, "road_addresses", &roads, &typed, 2)?.len(),
            2
        );
        let typed =
            lot::parse("가나대로 지하 12").ok_or_else(|| anyhow::anyhow!("not a number"))?;
        let found = addresses_of(&parcels, "road_addresses", &roads, &typed, 10)?;
        assert_eq!(found.len(), 1, "지하 names the underground building only");
        assert_eq!(found[0].label, "가상도 하나시 가나대로 지하 12");
        Ok(())
    }
}
