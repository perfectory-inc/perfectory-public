//! `GET /v1/search`: names by kind from the search engine, lot numbers and road addresses from the
//! serving files, in one answer per keystroke (owner 2026-12-20: a road address is found as a lot
//! number is).

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::Arc,
};

use anyhow::Context as _;
use arrow_array::{cast::AsArray as _, types::Int64Type};
use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::Response,
};
use foundation_outbox::object_storage::SaidNames;
use foundation_serving_files::{
    read::Keys,
    shape::{texts, KEY},
};
use meilisearch_sdk::{
    client::Client,
    search::{MatchingStrategies, SearchQuery, SearchResult, SearchResults},
};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{
    lot,
    parcel::route::DONG_DIGITS,
    refusal::Refusal,
    regions::{Region, Regions},
    routes::told,
    serving::{numbers, Reading, PARCEL_NUMBER, ROAD_ADDRESS},
};

/// The longest query taken, in characters.
const MAX_QUERY_CHARS: usize = 100;
/// Names per kind when the caller names no limit, and the most it may ask.
const DEFAULT_LIMIT: usize = 5;
const MAX_LIMIT: usize = 20;
/// Dongs a lot number is looked up in, and roads a building number: the best few the engine found
/// for the words before it.
const LOT_DONGS: usize = 3;

/// The search engine beside the service, and the names it was given.
#[derive(Clone, Debug)]
pub struct Engine {
    /// The way to it.
    pub client: Client,
    /// The index of the names.
    pub index: Arc<str>,
    /// The kinds of name in it, in the order an answer tells them.
    pub kinds: Arc<[String]>,
    /// The kind of a road.
    pub road_kind: Arc<str>,
    /// The words said for the regions in the index.
    pub synonyms: Arc<SaidNames>,
}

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
fn fit(place: &str, names: &[String], synonyms: &SaidNames) -> Option<LotMatch> {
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
    fn found_by(self, query: &str, synonyms: &SaidNames) -> NameHit {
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

/// Searches names and lot numbers.
///
/// # Errors
/// An empty or too long query or half a centre (400), or the engine or the files did not answer (503).
#[utoipa::path(
    get,
    path = "/v1/search",
    security(()),
    params(SearchParams),
    responses(
        (status = 200, description = "Names by kind and the parcels of a lot number", body = SearchResponse),
        (status = 400, description = "An empty or too long query, or half a centre"),
        (status = 503, description = "The search engine or the files did not answer")
    )
)]
pub async fn search(
    State(engine): State<Engine>,
    reading: Reading,
    Query(params): Query<SearchParams>,
) -> Result<Response, Refusal> {
    let Read { query, near, limit } = read(&params)?;
    let typed_lot = lot::parse(&query);

    // One request to the engine: a query per kind, and one for the dongs of a lot number.
    let index = engine.client.index(engine.index.as_ref());
    let filters: Vec<String> = engine
        .kinds
        .iter()
        .map(|kind| format!("kind = \"{kind}\""))
        .collect();
    let region_filter = "kind = \"region\"".to_owned();
    let road_filter = format!("kind = \"{}\"", engine.road_kind);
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
    let mut multi = engine.client.multi_search();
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
    let groups: Vec<SearchGroup> = engine
        .kinds
        .iter()
        .zip(results.by_ref())
        .map(|(kind, found)| SearchGroup {
            kind: kind.clone(),
            hits: found
                .hits
                .into_iter()
                .map(|hit| hit.result.found_by(&query, &engine.synonyms))
                .collect(),
        })
        .collect();
    let dongs =
        typed_parcel.and_then(|typed| Some(dongs_of(results.next()?, typed, &engine.synonyms)));
    let roads = road_words
        .as_ref()
        .and_then(|words| Some(roads_of(results.next()?, words, &engine.synonyms)));
    let open = reading.open();
    let road = road_words
        .as_ref()
        .map(|words| under(&open.regions, words, &engine.synonyms, near));
    let (dongs, roads) = (dongs.unwrap_or_default(), roads.unwrap_or_default());
    let lots = match &typed_lot {
        Some(typed) => lots(&reading, typed, &dongs, road, roads, limit)
            .await
            .map_err(|error| Refusal::unread(&error))?,
        None => Lots::default(),
    };
    Ok(told(SearchResponse {
        query,
        groups,
        lots: lots.standing,
        ended_lots: lots.ended,
    }))
}

/// The parcels of a typed number: its lot in each of `dongs`, then its building on the road the words name and on each
/// of `roads`, the engine's.
async fn lots(
    reading: &Reading,
    typed: &lot::Lot,
    dongs: &[(String, String, LotMatch)],
    named: Option<NamedRoad>,
    mut roads: Vec<Road>,
    limit: usize,
) -> anyhow::Result<Lots> {
    if let Some(named) = &named {
        // Shown in every region the words name.
        roads.retain(|road| road.matched != LotMatch::Exact || road.name != named.name);
    }
    let asked: BTreeSet<&str> = named
        .iter()
        .filter(|road| !road.sigungu.is_empty())
        .map(|road| road.name.as_str())
        .chain(roads.iter().map(|road| road.name.as_str()))
        .collect();
    let (found, addresses) = tokio::try_join!(
        lots_of(reading, dongs, typed, limit),
        addresses(reading, &asked, typed)
    )?;
    let mut hits = found.standing;
    if let Some(named) = &named {
        hits.extend(addresses_under(&addresses, named, typed, limit));
    }
    hits.extend(addresses_of(&addresses, &roads, typed, limit));
    Ok(Lots {
        standing: best(hits, limit),
        ended: found.ended,
    })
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
    synonyms: &SaidNames,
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
fn roads_of(found: SearchResults<NameDocument>, words: &str, synonyms: &SaidNames) -> Vec<Road> {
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

/// The parcels of `typed` in each of `dongs` (code, shown name), at most `limit` in all, by code.
///
/// A code that moved into a dong is asked too, and the very number typed among the dong's own earlier
/// ones: the files name the place each of them was, shown by that place's number and dong in force. A place no longer
/// served (split or merged away) stands apart (`Lots::ended`).
async fn lots_of(
    reading: &Reading,
    dongs: &[(String, String, LotMatch)],
    typed: &lot::Lot,
    limit: usize,
) -> anyhow::Result<Lots> {
    let read = LotRead::of(reading, dongs, typed).await?;
    let regions = &reading.open().regions;
    let mut hits: Vec<LotHit> = Vec::new();
    let mut ended: Vec<LotHit> = Vec::new();
    for (code, shown, matched) in dongs {
        let left = limit.saturating_sub(hits.len());
        hits.extend(
            read.now_in(code)
                .take(left)
                .map(|number| LotHit::of(&number.pnu, &number.place_id, shown, *matched)),
        );
        for old in read.earlier_in(code) {
            if hits.len() >= limit {
                break;
            }
            // Most lots kept their number: the new code's range has given their place already.
            if hits.iter().any(|hit| hit.place_id == old.place_id) {
                continue;
            }
            let Some(pnu) = &old.now else {
                continue;
            };
            let elsewhere = pnu
                .get(..DONG_DIGITS)
                .filter(|dong| dong != code)
                .and_then(|dong| regions.full_name(dong));
            hits.push(LotHit {
                was: (old.pnu != *pnu).then(|| old.pnu.clone()),
                ..LotHit::of(pnu, &old.place_id, elsewhere.unwrap_or(shown), *matched)
            });
        }
        if *matched != LotMatch::Exact || read.now_in(code).any(|number| read.is_typed(number)) {
            continue;
        }
        let gone = || read.earlier_in(code).filter(|number| read.is_typed(number));
        if gone().all(|number| number.now.is_none()) {
            ended.extend(gone().map(|number| LotHit {
                now_at: number.now_at.clone(),
                ..LotHit::of(&number.pnu, &number.place_id, shown, *matched)
            }));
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

/// A number a parcel has or had.
struct Number {
    pnu: String,
    place_id: String,
    /// The number the parcel has today; none of one that ended.
    now: Option<String>,
    /// Of one that ended: the place standing on its spot today.
    now_at: Option<String>,
}

/// What the files hold of a typed lot number, read once for every dong.
struct LotRead {
    /// Each dong's code beside every code that moved into it, its own among them.
    moved: BTreeSet<(String, String)>,
    /// The numbers under those codes, in order.
    numbers: Vec<Number>,
    /// The last nine digits of the very number typed.
    whole: String,
}

impl LotRead {
    async fn of(
        reading: &Reading,
        dongs: &[(String, String, LotMatch)],
        typed: &lot::Lot,
    ) -> anyhow::Result<Self> {
        let mut whole = lot::prefix("", typed);
        if typed.sub.is_none() {
            whole.push_str("0000");
        }
        let mut moved = BTreeSet::new();
        for (code, ..) in dongs {
            let became = reading.open().regions.became(code).cloned();
            let codes = became.chain([code.clone()]);
            moved.extend(codes.map(|old| (code.clone(), old)));
        }
        let mut numbers = Vec::new();
        if !moved.is_empty() {
            let under = |(_, old): &(String, String)| Keys::Under(lot::prefix(old, typed));
            let wanted = moved.iter().map(under).collect();
            let columns = [KEY, "place_id", "pnu", "status", "now_at"];
            for rows in reading.rows(PARCEL_NUMBER, wanted, &columns).await? {
                let (pnus, places) = (texts(&rows, KEY)?, texts(&rows, "place_id")?);
                let (now, status) = (texts(&rows, "pnu")?, texts(&rows, "status")?);
                let now_at = texts(&rows, "now_at")?;
                let said = |text: &str| Some(text.to_owned()).filter(|text| !text.is_empty());
                numbers.extend((0..rows.num_rows()).map(|row| {
                    let pnu = pnus.value(row).to_owned();
                    let stands = status.value(row) == "standing";
                    Number {
                        now: stands.then(|| said(now.value(row)).unwrap_or_else(|| pnu.clone())),
                        now_at: said(now_at.value(row)),
                        place_id: places.value(row).to_owned(),
                        pnu,
                    }
                }));
            }
        }
        Ok(Self {
            moved,
            numbers,
            whole,
        })
    }

    /// Whether `number` is the very one typed, not one that only begins as it does.
    fn is_typed(&self, number: &Number) -> bool {
        number.pnu.ends_with(&self.whole)
    }

    /// The numbers in force in the dong `code`.
    fn now_in<'a>(&'a self, code: &'a str) -> impl Iterator<Item = &'a Number> {
        self.numbers.iter().filter(move |number| {
            number.pnu.starts_with(code) && number.now.as_ref() == Some(&number.pnu)
        })
    }

    /// The numbers of the codes that moved into `code`, and of its own the very number typed.
    fn earlier_in<'a>(&'a self, code: &'a str) -> impl Iterator<Item = &'a Number> {
        self.moved
            .iter()
            .filter(move |(current, _)| current == code)
            .flat_map(move |(_, old)| {
                self.numbers.iter().filter(move |number| {
                    number.pnu.starts_with(old.as_str()) && (old != code || self.is_typed(number))
                })
            })
    }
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
struct NamedRoad {
    name: String,
    sigungu: Vec<(String, String)>,
}

/// The road the last of `words` names, in each 시군구 the words before it name and in every one when none is typed,
/// the nearest to `near` first and by code without it.
///
/// Read of the files, not asked of the engine: it cannot tell `가나대로` from `가나대로1길` … under a region typed in
/// part, nor one city's `가나대로` from another's, so the road itself was past the few it is asked for (2026-12-24).
fn under(
    regions: &Regions,
    words: &str,
    synonyms: &SaidNames,
    near: Option<(f64, f64)>,
) -> NamedRoad {
    let (above, name) = words.rsplit_once(' ').unwrap_or(("", words));
    let mut sigungu: Vec<_> = regions
        .sigungu()
        .filter(|_| name.ends_with(['로', '길']))
        .filter(|region| above.is_empty() || lot::names(above, &region.full_name, synonyms))
        .collect();
    if let Some((lat, lon)) = near {
        let away = |region: &Region| {
            let at = region.lat.zip(region.lon);
            at.map_or(f64::INFINITY, |(y, x)| {
                (y - lat).hypot((x - lon) * y.to_radians().cos())
            })
        };
        sigungu.sort_by(|a, b| away(a).total_cmp(&away(b)));
    }
    let named = |region: &Region| (region.code.clone(), region.full_name.clone());
    NamedRoad {
        name: name.to_owned(),
        sigungu: sigungu.into_iter().map(named).collect(),
    }
}

/// A parcel of a building number on a road.
struct Address {
    /// In the order they are shown: above ground first, then by sub number and code.
    underground: bool,
    sub_no: i64,
    pnu: String,
    sigungu: String,
    road_name: String,
    place_id: String,
}

/// The digits a road address's key begins with: its building's main number.
const MAIN_DIGITS: usize = 5;

/// The parcels of the building number `typed` on every road called one of `names`, in the order they are shown.
async fn addresses(
    reading: &Reading,
    names: &BTreeSet<&str>,
    typed: &lot::Lot,
) -> anyhow::Result<Vec<Address>> {
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let numbered = |name: &&str| Keys::One(format!("{:0MAIN_DIGITS$}{name}", typed.main));
    let wanted = names.iter().map(numbered).collect();
    let columns = [KEY, "sigungu", "sub_no", "underground", "pnu", "place_id"];
    let mut found = Vec::new();
    for rows in reading.rows(ROAD_ADDRESS, wanted, &columns).await? {
        let (keys, sigungu) = (texts(&rows, KEY)?, texts(&rows, "sigungu")?);
        let (pnus, places) = (texts(&rows, "pnu")?, texts(&rows, "place_id")?);
        let sub_no = numbers::<Int64Type>(&rows, "sub_no")?;
        let underground = rows.column_by_name("underground");
        let underground = underground
            .and_then(|column| column.as_boolean_opt())
            .context("no truths underground")?;
        found.extend((0..rows.num_rows()).map(|row| Address {
            underground: underground.value(row),
            sub_no: sub_no.value(row),
            pnu: pnus.value(row).to_owned(),
            sigungu: sigungu.value(row).to_owned(),
            road_name: keys.value(row)[MAIN_DIGITS..].to_owned(),
            place_id: places.value(row).to_owned(),
        }));
    }
    found.retain(|address| {
        typed.sub.is_none_or(|sub| i64::from(sub) == address.sub_no)
            && (address.underground || !typed.underground)
    });
    found.sort_by(|a, b| (a.underground, a.sub_no, &a.pnu).cmp(&(b.underground, b.sub_no, &b.pnu)));
    Ok(found)
}

/// The `addresses` on `road`, at most `limit`: a building of the number itself in every 시군구 before one of its sub
/// numbers.
fn addresses_under(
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
fn building_number(typed: &lot::Lot, sub_no: i64, underground: bool) -> String {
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
    use serde_json::{json, Value};

    use super::*;
    use crate::serving::shelf::{dataset, reading};
    use crate::serving::{REGION, REGION_MOVE};

    /// A number of a parcel: one that stands and has the number `Ok` today, or that ended, `Err` the place on its spot.
    fn number(pnu: &str, place_id: &str, now: Result<&str, &str>) -> Value {
        let (status, now, now_at) = match now {
            Ok(now) if now == pnu => ("standing", "", ""),
            Ok(now) => ("standing", now, ""),
            Err(now_at) => ("ended", "", now_at),
        };
        json!({ "key": pnu, "place_id": place_id, "pnu": now, "status": status, "now_at": now_at })
    }

    /// An edition of these numbers, whose code 9999910300 moved into 9999910100.
    async fn parcels(numbers: &[Value]) -> anyhow::Result<Reading> {
        let region = |code: &str, name: &str| json!({ "key": code, "name": name, "full_name": format!("가상시 {name}"), "lat": 0.5, "lon": 0.5 });
        let moved = json!({ "key": "9999910300", "now": "9999910100", "full_name": "가상시 다동" });
        let regions = [region("9999910100", "가동"), region("9999910200", "나동")];
        reading(vec![
            dataset(PARCEL_NUMBER, numbers)?,
            dataset(REGION, &regions)?,
            dataset(REGION_MOVE, &[moved])?,
        ])
        .await
    }

    /// What `typed` finds in the dong 9999910100, which the words name by `matched`.
    async fn lots_in(
        reading: &Reading,
        typed: &str,
        matched: LotMatch,
    ) -> anyhow::Result<[Vec<LotHit>; 2]> {
        let typed = lot::parse(typed).context("not a lot")?;
        let dongs = [("9999910100".to_owned(), "가상시 가동".to_owned(), matched)];
        let found = lots_of(reading, &dongs, &typed, 10).await?;
        Ok([found.standing, found.ended])
    }

    #[test]
    fn a_lot_is_an_answer_word_for_word_a_candidate_near_under_the_regions_typed_and_never_elsewhere(
    ) {
        let synonyms = SaidNames::new();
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
            .map(|document| document.found_by(query, &SaidNames::new()).matched)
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

    #[tokio::test]
    async fn a_lot_number_finds_the_parcels_of_its_prefix_in_each_dong() -> anyhow::Result<()> {
        let stands = |pnu: &str, place_id: &str| number(pnu, place_id, Ok(pnu));
        let reading = parcels(&[
            stands("9999910100100120000", "p1"),
            stands("9999910100100120003", "p2"),
            stands("9999910100100130000", "p3"),
            stands("9999910100200120000", "p4"),
            stands("9999910200100120000", "p5"),
        ])
        .await?;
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
        let hits = lots_of(&reading, &dongs, &typed, 10).await?.standing;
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
        let hits = lots_of(&reading, &dongs[..1], &typed, 10).await?.standing;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].label, "가상시 가동 산 12");
        let typed = lot::parse("가동 12").ok_or_else(|| anyhow::anyhow!("not a lot"))?;
        let first = lots_of(&reading, &dongs, &typed, 1).await?;
        assert_eq!(first.standing.len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn a_dongs_old_code_finds_the_parcels_its_lot_numbers_became() -> anyhow::Result<()> {
        // 9999910300 moved into 9999910100: its 12 is now 9999910100100120000 (p1); its 13 is p3's earlier number, now
        // 14; its 15 was p4, split away; its 16 is p6, which lies in another dong today.
        let reading = parcels(&[
            number("9999910100100120000", "p1", Ok("9999910100100120000")),
            number("9999910100100140000", "p3", Ok("9999910100100140000")),
            number("9999910200100160000", "p6", Ok("9999910200100160000")),
            number("9999910300100120000", "p1", Ok("9999910100100120000")),
            number("9999910300100130000", "p3", Ok("9999910100100140000")),
            number("9999910300100150000", "p4", Err("")),
            number("9999910300100160000", "p6", Ok("9999910200100160000")),
        ])
        .await?;
        // Found once though both codes lead to it, shown by the number in force.
        for (typed, found) in [
            ("가동 12", Some(("p1", "가상시 가동 12"))),
            ("가동 13", Some(("p3", "가상시 가동 14"))),
            ("가동 15", None),
            ("가동 16", Some(("p6", "가상시 나동 16"))),
        ] {
            let [standing, _] = lots_in(&reading, typed, LotMatch::Exact).await?;
            let hits = standing.iter();
            let hits = hits.map(|hit| (hit.place_id.as_str(), hit.label.as_str()));
            assert_eq!(hits.collect::<Vec<_>>(), Vec::from_iter(found), "{typed}");
        }
        Ok(())
    }

    #[tokio::test]
    async fn a_number_a_lot_left_leads_to_it_and_one_that_ended_is_told_apart() -> anyhow::Result<()>
    {
        // In one dong p1 went from 12 to 20, p2 (21) ended where p1 stands and p3 has the number p4 ended under (22).
        let reading = &parcels(&[
            number("9999910100100120000", "p1", Ok("9999910100100200000")),
            number("9999910100100120001", "p1", Ok("9999910100100200000")),
            number("9999910100100200000", "p1", Ok("9999910100100200000")),
            number("9999910100100210000", "p2", Err("p1")),
            number("9999910100100210001", "p5", Err("")),
            number("9999910100100220000", "p3", Ok("9999910100100220000")),
        ])
        .await?;
        let asked = |typed: &'static str, matched: LotMatch| async move {
            let told = |hits: Vec<LotHit>| -> Vec<(String, Option<String>)> {
                hits.into_iter()
                    .map(|hit| (hit.label, hit.was.or(hit.now_at)))
                    .collect()
            };
            let [standing, ended] = lots_in(reading, typed, matched).await?;
            anyhow::Ok((told(standing), told(ended)))
        };
        let lot = |label: &str, was: Option<&str>| (label.to_owned(), was.map(str::to_owned));
        assert_eq!(
            asked("가동 12", LotMatch::Exact).await?,
            (
                vec![lot("가상시 가동 20", Some("9999910100100120000"))],
                vec![]
            )
        );
        assert_eq!(
            asked("가동 21", LotMatch::Exact).await?,
            (vec![], vec![lot("가상시 가동 21", Some("p1"))]),
            "the number typed alone, not the 21-1 that ended too, with the place standing on its spot"
        );
        assert_eq!(asked("가동 21", LotMatch::Similar).await?, (vec![], vec![]));
        assert_eq!(
            asked("가동 22", LotMatch::Exact).await?,
            (vec![lot("가상시 가동 22", None)], vec![])
        );
        Ok(())
    }

    /// The parcel `pnu` of a building on a road, above ground.
    fn building(sigungu: &str, road: &str, [main, sub]: [i64; 2], pnu: &str) -> Value {
        json!({
            "key": format!("{main:05}{road}"), "sigungu": sigungu, "sub_no": sub, "underground": false, "pnu": pnu,
            "place_id": format!("p{pnu}"),
        })
    }

    fn underground(mut building: Value) -> Value {
        building["underground"] = json!(true);
        building
    }

    /// The labels `typed` (a road and a building number) finds in an edition of three 시군구, one with a side street.
    async fn roads_found(typed: &str, near: Option<(f64, f64)>) -> anyhow::Result<Vec<String>> {
        let region = |code: &str, name: &str, at: Option<f64>| {
            let full_name = name.to_owned();
            json!({ "key": code, "name": name, "full_name": full_name, "lat": at, "lon": at })
        };
        let regions = [
            region("9900000000", "가상도", Some(1.0)),
            region("9991100000", "가상도 나상시", Some(1.0)),
            region("9991110100", "가상도 나상시 가동", None),
            region("9992200000", "가상도 다상시", Some(1.5)),
            region("9993300000", "가상도 라상군", None),
        ];
        let buildings = [
            building("99911", "가나대로", [1, 0], "1"),
            building("99911", "가나대로", [1, 2], "2"),
            building("99911", "가나대로1길", [1, 0], "3"),
            building("99922", "가나대로", [1, 0], "4"),
            building("99933", "가나대로", [1, 0], "5"),
            underground(building("99933", "가나대로", [7, 0], "6")),
        ];
        let reading = reading(vec![
            dataset(REGION, &regions)?,
            dataset(ROAD_ADDRESS, &buildings)?,
        ])
        .await?;
        let typed = lot::parse(typed).ok_or_else(|| anyhow::anyhow!("not a number"))?;
        let words = lot::road_words(&typed.place).unwrap_or_default();
        let road = under(&reading.open().regions, &words, &SaidNames::new(), near);
        let names = BTreeSet::from([road.name.as_str()]);
        let buildings = addresses(&reading, &names, &typed).await?;
        Ok(addresses_under(&buildings, &road, &typed, 4)
            .into_iter()
            .map(|hit| hit.label)
            .collect())
    }

    #[tokio::test]
    async fn a_road_under_a_region_typed_in_part_is_that_road_not_its_side_streets(
    ) -> anyhow::Result<()> {
        assert_eq!(
            roads_found("나상시 가나대로 1", None).await?,
            ["가상도 나상시 가나대로 1", "가상도 나상시 가나대로 1-2"]
        );
        assert_eq!(
            roads_found("가상도 가나대로 지하 7", None).await?,
            ["가상도 라상군 가나대로 지하 7"]
        );
        assert!(
            roads_found("마상시 가나대로 1", None).await?.is_empty(),
            "no such region"
        );
        assert!(
            roads_found("가나대로 9", None).await?.is_empty(),
            "no such building"
        );
        Ok(())
    }

    #[tokio::test]
    async fn a_road_typed_alone_is_every_region_that_has_the_building() -> anyhow::Result<()> {
        assert_eq!(
            roads_found("가나대로 1", None).await?,
            [
                "가상도 나상시 가나대로 1",
                "가상도 다상시 가나대로 1",
                "가상도 라상군 가나대로 1",
                "가상도 나상시 가나대로 1-2",
            ]
        );
        assert_eq!(
            roads_found("가나대로 1", Some((1.4, 1.4))).await?[0],
            "가상도 다상시 가나대로 1",
            "the nearest first"
        );
        Ok(())
    }

    /// Beside the lots of a dong: one that ended is told apart.
    #[tokio::test]
    async fn a_number_is_a_building_of_the_road_named_and_of_those_the_engine_found(
    ) -> anyhow::Result<()> {
        let region = |code: &str, name: &str| json!({ "key": code, "name": name, "full_name": name, "lat": 0.5, "lon": 0.5 });
        let regions = [
            region("9999900000", "가상시"),
            region("9999910100", "가상시 가동"),
        ];
        let buildings = [
            building("99999", "가나대로", [1, 0], "1"),
            building("99999", "가나대길", [1, 0], "2"),
        ];
        let reading = reading(vec![
            dataset(REGION, &regions)?,
            dataset(ROAD_ADDRESS, &buildings)?,
            dataset(
                PARCEL_NUMBER,
                &[number("9999910100100010000", "p3", Err(""))],
            )?,
        ])
        .await?;
        let typed = lot::parse("가상시 가나대로 1").context("not a number")?;
        let named = under(
            &reading.open().regions,
            "가상시 가나대로",
            &SaidNames::new(),
            None,
        );
        let road = |name: &str, shown: &str, matched: LotMatch| Road {
            sigungu: "99999".to_owned(),
            name: name.to_owned(),
            shown: shown.to_owned(),
            matched,
        };
        let engines = vec![
            road("가나대로", "옛가상시 가나대로", LotMatch::Exact),
            road("가나대길", "가상시 가나대길", LotMatch::Similar),
        ];
        let dongs = [(
            "9999910100".to_owned(),
            "가상시 가동".to_owned(),
            LotMatch::Exact,
        )];
        let found = lots(&reading, &typed, &dongs, Some(named), engines, 10).await?;
        let labels = |hits: Vec<LotHit>| hits.into_iter().map(|hit| hit.label).collect::<Vec<_>>();
        assert_eq!(
            labels(found.standing),
            ["가상시 가나대로 1", "가상시 가나대길 1"],
            "the road named once, as its region is called today"
        );
        assert_eq!(labels(found.ended), ["가상시 가동 1"]);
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

    #[tokio::test]
    async fn a_building_number_finds_its_parcels_on_each_road() -> anyhow::Result<()> {
        let buildings = [
            underground(building("99999", "가나대로", [12, 0], "5")),
            building("99999", "가나대로", [12, 0], "1"),
            building("99999", "가나대로", [12, 3], "2"),
            building("99999", "가나대로", [13, 0], "3"),
            building("99998", "가나대로", [12, 0], "4"),
        ];
        let reading = &reading(vec![dataset(ROAD_ADDRESS, &buildings)?]).await?;
        let roads = &[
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
        let hits = |typed: &'static str, limit| async move {
            let typed = lot::parse(typed).context("not a number")?;
            let names = BTreeSet::from(["가나대로"]);
            let buildings = addresses(reading, &names, &typed).await?;
            anyhow::Ok(addresses_of(&buildings, roads, &typed, limit))
        };
        let found: Vec<(String, String)> = hits("가나대로 12", 10)
            .await?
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
        let found = hits("가나대로 12-3", 10).await?;
        assert_eq!(found.len(), 1, "a sub number names its building only");
        assert_eq!(found[0].pnu, "2");
        assert_eq!(hits("가나대로 12", 2).await?.len(), 2);
        let found = hits("가나대로 지하 12", 10).await?;
        assert_eq!(found.len(), 1, "지하 names the underground building only");
        assert_eq!(found[0].label, "가상도 하나시 가나대로 지하 12");
        Ok(())
    }
}
