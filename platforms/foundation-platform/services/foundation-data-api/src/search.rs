//! `GET /v1/search`: names by kind from the search engine, lot numbers from the parcel copy, in one
//! answer per keystroke (root ADR-0655 decision 10, ADR-0657 §3).

use std::sync::{Arc, Mutex};

use axum::{
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use meilisearch_sdk::search::SearchQuery;
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::{lot, AppState};

/// The longest query taken, in characters.
const MAX_QUERY_CHARS: usize = 100;
/// Names per kind when the caller names no limit, and the most it may ask.
const DEFAULT_LIMIT: usize = 5;
const MAX_LIMIT: usize = 20;
/// Dongs a lot number is looked up in: the best few the engine found for the words before it.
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

/// The answer: names grouped by kind, and the parcels a lot number names.
#[derive(Debug, Serialize, ToSchema)]
pub struct SearchResponse {
    /// The query as read.
    pub query: String,
    /// One group per kind, in the contract's order, each nearest first when a centre was given.
    pub groups: Vec<SearchGroup>,
    /// The parcels of the lot number the query ends with, in the dongs its words name.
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

/// A parcel a lot number names.
#[derive(Debug, Serialize, ToSchema)]
pub struct LotHit {
    /// The parcel's PNU.
    pub pnu: String,
    /// Its place.
    pub place_id: String,
    /// The dong's name and the lot number, as a person writes it.
    pub label: String,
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
    let sort: Vec<String> = near
        .map(|(lat, lon)| vec![format!("_geo({lat}, {lon}):asc")])
        .unwrap_or_default();
    let sort: Vec<&str> = sort.iter().map(String::as_str).collect();
    let mut multi = state.search.multi_search();
    for filter in &filters {
        let mut kind_query = SearchQuery::new(&index);
        kind_query
            .with_query(&query)
            .with_filter(filter)
            .with_limit(limit);
        if !sort.is_empty() {
            kind_query.with_sort(&sort);
        }
        multi.with_search_query(kind_query.build());
    }
    if let Some(typed) = &typed_lot {
        let mut dong_query = SearchQuery::new(&index);
        dong_query
            .with_query(&typed.place)
            .with_filter(&region_filter)
            .with_limit(LOT_DONGS * 2);
        if !sort.is_empty() {
            dong_query.with_sort(&sort);
        }
        multi.with_search_query(dong_query.build());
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
    let lots = match (typed_lot, results.next(), state.parcels.clone()) {
        (Some(typed), Some(dongs), Some(parcels)) => {
            let dongs: Vec<(String, String)> = dongs
                .hits
                .into_iter()
                .filter_map(|hit| {
                    let code = hit.result.legal_dong_code?;
                    lot::is_dong_code(&code).then_some((code, hit.result.display_name))
                })
                .take(LOT_DONGS)
                .collect();
            let table = state.parcel_table.clone();
            tokio::task::spawn_blocking(move || lots_of(&parcels, &table, &dongs, &typed, limit))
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
    };
    Ok(Json(SearchResponse {
        query,
        groups,
        lots,
    }))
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
/// # Errors
/// The copy cannot be read.
pub fn lots_of(
    parcels: &Arc<Mutex<duckdb::Connection>>,
    table: &str,
    dongs: &[(String, String)],
    typed: &lot::Lot,
    limit: usize,
) -> anyhow::Result<Vec<LotHit>> {
    let connection = parcels
        .lock()
        .map_err(|_| anyhow::anyhow!("the parcel copy's lock is poisoned"))?;
    let mut statement = connection.prepare(&format!(
        "SELECT pnu, place_id FROM {table} WHERE pnu >= ? AND pnu < ? ORDER BY pnu LIMIT ?"
    ))?;
    let mut hits = Vec::new();
    for (code, shown) in dongs {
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

    #[test]
    fn a_lot_number_finds_the_parcels_of_its_prefix_in_each_dong() -> anyhow::Result<()> {
        let connection = duckdb::Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE parcel_codes AS SELECT * FROM (VALUES \
               ('9999910100100120000', 'p1'), ('9999910100100120003', 'p2'), \
               ('9999910100100130000', 'p3'), ('9999910100200120000', 'p4'), \
               ('9999910200100120000', 'p5')) AS t(pnu, place_id) ORDER BY pnu;",
        )?;
        let parcels = Arc::new(Mutex::new(connection));
        let dongs = vec![
            ("9999910100".to_owned(), "가상시 가동".to_owned()),
            ("9999910200".to_owned(), "가상시 나동".to_owned()),
        ];
        let typed = lot::parse("가동 12").ok_or_else(|| anyhow::anyhow!("not a lot"))?;
        let hits = lots_of(&parcels, "parcel_codes", &dongs, &typed, 10)?;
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
        let typed = lot::parse("가동 산 12").ok_or_else(|| anyhow::anyhow!("not a lot"))?;
        let hits = lots_of(&parcels, "parcel_codes", &dongs[..1], &typed, 10)?;
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].label, "가상시 가동 산 12");
        let typed = lot::parse("가동 12").ok_or_else(|| anyhow::anyhow!("not a lot"))?;
        assert_eq!(
            lots_of(&parcels, "parcel_codes", &dongs, &typed, 1)?.len(),
            1
        );
        Ok(())
    }
}
