//! The former service over its copies and this one over an edition of the same rows, asked the same.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{ensure, Context as _, Result};
use axum::body::{to_bytes, Body};
use axum::extract::State;
use axum::http::{Request, StatusCode};
use axum::routing::post;
use axum::{Json, Router};
use meilisearch_sdk::client::Client;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::opening_beside;
use crate::serving::shelf::{dataset, Dataset};
use crate::serving::{
    COMPLEX_EDGE, COMPLEX_REGION, FACILITY, FACTORY_REGION, HIGHWAY_ACCESS, OTHER_CODE, PARCEL,
    PARCEL_ID, PARCEL_NUMBER, REGION, REGION_MOVE, ROAD_ADDRESS, STORE,
};

const A_FILE: usize = 3_000;

fn told(line: &str) {
    use std::io::Write as _;
    let _ = writeln!(std::io::stdout(), "COMPARE {line}");
}

/// The rows of `query`, in files of no more than the service reads at once; a key is in one file.
fn given(duck: &duckdb::Connection, name: &'static str, query: &str) -> Result<Dataset> {
    let mut asked = duck.prepare(&format!("SELECT to_json(r)::VARCHAR FROM ({query}) r"))?;
    let rows = asked.query_map([], |row| row.get::<_, String>(0))?;
    let mut rows = rows
        .map(|row| anyhow::Ok(serde_json::from_str::<Value>(&row?)?))
        .collect::<Result<Vec<_>>>()?;
    rows.sort_by(|a, b| a["key"].as_str().cmp(&b["key"].as_str()));
    told(&format!("{name}: {} rows", rows.len()));
    let (mut all, mut from): (Option<Dataset>, usize) = (None, 0);
    while from < rows.len() {
        let mut to = (from + A_FILE).min(rows.len());
        while to < rows.len() && rows[to]["key"] == rows[to - 1]["key"] {
            to += 1;
        }
        let part = dataset(name, &rows[from..to])?;
        match &mut all {
            None => all = Some(part),
            Some(all) => all.files.extend(part.files),
        }
        from = to;
    }
    all.with_context(|| format!("no row of {name}"))
}

fn edition(dir: &Path) -> Result<(Vec<Dataset>, Questions)> {
    let duck = duckdb::Connection::open_in_memory()?;
    for (file, name) in [
        ("parcels", "copy"),
        ("nearby", "near"),
        ("factory-points", "points"),
    ] {
        duck.execute_batch(&format!(
            "ATTACH '{}' AS {name} (READ_ONLY);",
            dir.join(format!("{file}.duckdb")).display()
        ))?;
    }
    duck.execute_batch(
        "CREATE TABLE numbers AS
           SELECT place_id, pnu, NULL::VARCHAR AS until, 2 AS nth FROM copy.parcel_codes
           UNION ALL SELECT c.place_id, c.pnu, '2026-08-01', 1 FROM copy.place_of_code c
             WHERE c.pnu NOT IN (SELECT pnu FROM copy.parcel_codes);
         CREATE TABLE lands AS
           SELECT p.place_id, p.status, p.redirect_to, p.now_at,
                  coalesce(p.current_code, n.numbers[1].pnu) AS pnu, left(n.numbers[len(n.numbers)].pnu, 10) AS born_in,
                  n.numbers, c.lat, c.lon
           FROM copy.place_current p
           JOIN (SELECT place_id, list({'pnu': pnu, 'from': NULL::VARCHAR, 'until': until} ORDER BY nth DESC) AS numbers
                 FROM numbers GROUP BY place_id) n USING (place_id)
           LEFT JOIN copy.parcel_codes c USING (place_id)
           WHERE p.unit = 'parcel';",
    )?;
    let of = |name, query: &str| given(&duck, name, query);
    let datasets = vec![
        of(
            PARCEL,
            "SELECT born_in || place_id AS key, to_json({'sections': {'place': {
                 'place_id': place_id, 'status': CASE WHEN status = 'current' THEN 'standing' ELSE 'ended' END, 'pnu': pnu,
                 'numbers': numbers, 'lon': lon, 'lat': lat, 'now_at': now_at}}, 'other_source': []::VARCHAR[]})::VARCHAR AS document
             FROM lands WHERE redirect_to IS NULL",
        )?,
        of(
            PARCEL_ID,
            "SELECT l.place_id AS key, coalesce(t.born_in, l.born_in) AS born_in, coalesce(l.redirect_to, '') AS place_id
             FROM lands l LEFT JOIN lands t ON t.place_id = l.redirect_to",
        )?,
        of(
            PARCEL_NUMBER,
            "SELECT n.pnu AS key, coalesce(t.born_in, l.born_in) AS born_in, coalesce(l.redirect_to, l.place_id) AS place_id,
                    CASE WHEN coalesce(t.pnu, l.pnu) = n.pnu THEN '' ELSE coalesce(t.pnu, l.pnu) END AS pnu,
                    CASE WHEN coalesce(t.status, l.status) = 'current' THEN 'standing' ELSE 'ended' END AS status,
                    coalesce(CASE WHEN t.place_id IS NULL AND l.status <> 'current' THEN l.now_at END, '') AS now_at
             FROM numbers n JOIN lands l USING (place_id) LEFT JOIN lands t ON t.place_id = l.redirect_to",
        )?,
        of(REGION, "SELECT code AS key, name, full_name, lat, lon FROM copy.regions")?,
        of(
            REGION_MOVE,
            "SELECT code AS key, coalesce(current_code, '') AS now, '' AS full_name FROM copy.region_moves",
        )?,
        of(OTHER_CODE, "SELECT code AS key, held AS code FROM copy.other_codes ORDER BY ALL")?,
        of(
            COMPLEX_EDGE,
            "SELECT complex_id AS key, complex_id AS name, x1, y1, x2, y2 FROM copy.complex_edges ORDER BY ALL",
        )?,
        of(
            COMPLEX_REGION,
            "SELECT complex_id AS key, code, partial, drawn FROM copy.complex_regions ORDER BY rowid",
        )?,
        of(
            ROAD_ADDRESS,
            "SELECT printf('%05d', main_no) || road_name AS key, sigungu, sub_no::BIGINT AS sub_no, underground, pnu, place_id
             FROM copy.road_addresses ORDER BY ALL",
        )?,
        of(
            FACILITY,
            "SELECT (list_position(['airport', 'railway_station', 'subway_station', 'school', 'university'], kind) - 1)::VARCHAR AS key,
                    kind, row_key, name, detail, lat, lon FROM near.nearby_facilities WHERE kind <> 'highway_access_point' ORDER BY kind, row_key",
        )?,
        of(
            HIGHWAY_ACCESS,
            "SELECT sigungu AS key, route_name, facility_name FROM near.nearby_highway_access_points",
        )?,
        of(
            STORE,
            "SELECT printf('%04d', floor(lat * 200)::INTEGER) AS key, lat, lon, stores::BIGINT AS stores
             FROM near.nearby_stores ORDER BY key, lon, lat",
        )?,
        of(
            FACTORY_REGION,
            "SELECT coalesce(code, '0000000000') AS key, unknown_industry::BIGINT AS unknown_industry, unplaced::BIGINT AS unplaced
             FROM points.factory_regions",
        )?,
    ];
    let texts = |query: &str| -> Result<Vec<String>> {
        let mut asked = duck.prepare(query)?;
        let found = asked.query_map([], |row| row.get(0))?;
        Ok(found.collect::<duckdb::Result<_>>()?)
    };
    let questions = Questions {
        standing: texts("SELECT place_id FROM lands WHERE status = 'current' ORDER BY hash(place_id) LIMIT 2000")?,
        ended: texts("SELECT place_id FROM lands WHERE status <> 'current' ORDER BY hash(place_id) LIMIT 1500")?,
        numbers: texts("SELECT pnu FROM numbers ORDER BY hash(pnu) LIMIT 3000")?,
        regions: texts("SELECT code FROM copy.regions ORDER BY code")?,
        moved: texts("SELECT code FROM copy.region_moves ORDER BY code")?,
        complexes: texts("SELECT DISTINCT complex_id FROM copy.complex_edges ORDER BY 1")?,
        cells: texts("SELECT DISTINCT floor((lon + 180) / 360 * 16384)::INTEGER || '/' ||
                        floor((1 - asinh(tan(radians(lat))) / pi()) / 2 * 16384)::INTEGER FROM copy.parcel_codes ORDER BY 1")?,
        words: texts("SELECT full_name || ' ' || ltrim(substr(p.pnu, 12, 4), '0') || CASE WHEN substr(p.pnu, 16) = '0000' THEN '' ELSE '-' || ltrim(substr(p.pnu, 16), '0') END
                      FROM (FROM copy.parcel_codes ORDER BY hash(pnu) LIMIT 250) p JOIN copy.regions r ON r.code = left(p.pnu, 10)
                      UNION ALL SELECT r.name || ' ' || ltrim(substr(p.pnu, 12, 4), '0')
                      FROM (FROM copy.parcel_codes ORDER BY hash(place_id) LIMIT 250) p JOIN copy.regions r ON r.code = left(p.pnu, 10)
                      UNION ALL (SELECT road_name || ' ' || main_no || CASE WHEN sub_no = 0 THEN '' ELSE '-' || sub_no END FROM copy.road_addresses ORDER BY hash(pnu) LIMIT 250)
                      UNION ALL (SELECT r.full_name || ' ' || a.road_name || ' ' || a.main_no FROM copy.road_addresses a JOIN copy.regions r ON r.code = a.sigungu || '00000' ORDER BY hash(pnu) LIMIT 250)
                      UNION ALL SELECT full_name FROM copy.regions WHERE code LIKE '%00'")?,
        names: texts("SELECT to_json({'name_id': 'region:' || code, 'kind': 'region', 'name': name, 'display_name': full_name, 'sido': left(code, 2),
                             'sigungu': left(code, 5), 'legal_dong_code': code, '_geo': {'lat': lat, 'lng': lon}})::VARCHAR FROM copy.regions
                      UNION ALL SELECT to_json({'name_id': 'road:' || sigungu || ':' || road_name, 'kind': 'road', 'name': road_name,
                             'display_name': r.full_name || ' ' || road_name, 'sido': left(sigungu, 2), 'sigungu': sigungu})::VARCHAR
                      FROM (SELECT DISTINCT sigungu, road_name FROM copy.road_addresses) a JOIN copy.regions r ON r.code = a.sigungu || '00000'
                      ORDER BY 1")?,
    };
    Ok((datasets, questions))
}

struct Questions {
    standing: Vec<String>,
    ended: Vec<String>,
    numbers: Vec<String>,
    regions: Vec<String>,
    moved: Vec<String>,
    complexes: Vec<String>,
    cells: Vec<String>,
    words: Vec<String>,
    names: Vec<String>,
}

fn encoded(words: &str) -> String {
    words.bytes().map(|byte| format!("%{byte:02X}")).collect()
}

impl Questions {
    fn paths(&self) -> Vec<(&'static str, String)> {
        let mut paths = Vec::new();
        let mut ask = |of, path: String| paths.push((of, path));
        for (at, id) in self.standing.iter().chain(&self.ended).enumerate() {
            ask("places", format!("/v1/places/{id}"));
            if at % 2 == 0 {
                ask("nearby", format!("/v1/places/{id}/nearby"));
            }
            if at % 10 == 0 {
                ask("nearby", format!("/v1/places/{id}/nearby?store_reach_m=3000"));
                ask("nearby", format!("/v1/places/{id}/nearby?store_reach_m=77"));
            }
        }
        for id in ["00000000-0000-5000-8000-000000000009", "p"] {
            ask("places", format!("/v1/places/{id}"));
            ask("nearby", format!("/v1/places/{id}/nearby"));
        }
        for (at, pnu) in self.numbers.iter().enumerate() {
            ask("lookup", format!("/v1/places:lookup?pnu={pnu}"));
            if at % 2 == 0 {
                for other in ["9", "8", "7", "6", "5", "4"] {
                    let under = format!("{}{other}{}", &pnu[..2], &pnu[3..]);
                    ask("lookup", format!("/v1/places:lookup?pnu={under}"));
                }
            }
        }
        for not in ["", "123", "9999999999999999999", "83110101001000a0000"] {
            ask("lookup", format!("/v1/places:lookup?pnu={not}"));
        }
        ask("regions", "/v1/regions".into());
        for code in self.regions.iter().chain(&self.moved) {
            ask("regions", format!("/v1/regions?parent={code}"));
        }
        for codes in self.moved.chunks(7).chain(self.regions.chunks(9)) {
            ask("regions", format!("/v1/regions:lookup?codes={}", codes.join(",")));
        }
        ask("regions", "/v1/regions:lookup?codes=1".into());
        ask("regions", "/v1/regions?parent=x".into());
        ask("industries", "/v1/industries".into());
        ask("queryables", "/v1/queryables".into());
        for level in ["sido", "sigungu", "dong", "legal_dong", "none"] {
            ask("industries", format!("/v1/industries/regions?level={level}"));
            for kind in ["land", "commercial", "factory", "none"] {
                ask("deal regions", format!("/v1/deals/regions?kind={kind}&level={level}"));
            }
        }
        for code in self.regions.iter().filter(|code| code.ends_with("00000")) {
            ask("industries", format!("/v1/industries/regions?level=dong&under={}", &code[..5]));
        }
        for cell in &self.cells {
            ask("cells", format!("/v1/deals/cells/14/{cell}"));
        }
        ask("cells", "/v1/deals/cells/14/1/1".into());
        ask("cells", "/v1/deals/cells/13/1/1".into());
        for kind in ["land", "commercial", "factory"] {
            let more = |at: usize| match at % 6 {
                0 => String::new(),
                1 => "&year=2026".into(),
                2 => "&year=2019".into(),
                3 => "&zone=industrial".into(),
                4 => format!("&land_use={}", encoded("자연녹지지역")),
                _ => format!("&year=2025&land_use={}", encoded("일반공업지역")),
            };
            for (at, id) in self.complexes.iter().enumerate() {
                let at_all = format!("/v1/deals?kind={kind}&complex_ids={id}");
                ask("deals of a complex", at_all.clone());
                ask("deals of a complex", format!("{at_all}{}", more(at)));
            }
            for (at, ids) in self.complexes.chunks(3).enumerate() {
                ask("deals of complexes", format!("/v1/deals?kind={kind}&complex_ids={}{}", ids.join(","), more(at)));
            }
            ask("deals of complexes", format!("/v1/deals?kind={kind}&complex_ids=none"));
            ask("deals of complexes", format!("/v1/deals?kind={kind}&complex_ids=none,{}", self.complexes[0]));
            for (at, code) in self.regions.iter().chain(&self.moved).enumerate() {
                if at % 4 == 0 || code.ends_with("00000") {
                    ask("deals of a region", format!("/v1/deals?kind={kind}&legal_dong_code={code}{}", more(at / 4)));
                }
            }
            for wrong in ["", "&legal_dong_code=1", "&complex_ids=", "&complex_ids=a&legal_dong_code=9999910100", "&legal_dong_code=8311010100&zone=residential&land_use=x"] {
                ask("deals refused", format!("/v1/deals?kind={kind}{wrong}"));
            }
        }
        for (at, words) in self.words.iter().enumerate() {
            let near = if at % 3 == 0 { "&lat=34.9&lon=126.9" } else { "" };
            ask("search", format!("/v1/search?q={}{near}", encoded(words)));
        }
        paths
    }
}

/// An engine that finds a name by its last word, or by how it begins.
async fn found(State(names): State<Arc<Vec<Value>>>, Json(asked): Json<Value>) -> Json<Value> {
    let results = asked["queries"].as_array().into_iter().flatten().map(|query| {
        let words = query["q"].as_str().unwrap_or_default();
        let filter = query["filter"].to_string();
        let last = words.split_whitespace().last().unwrap_or_default();
        let limit = query["limit"].as_u64().unwrap_or(20) as usize;
        let hits: Vec<_> = names
            .iter()
            .filter(|name| !words.is_empty() && filter.contains(name["kind"].as_str().unwrap_or("-")))
            .filter(|name| {
                let (name, whole) = (name["name"].as_str(), name["display_name"].as_str());
                name == Some(last) && whole.is_some_and(|whole| words.split_whitespace().all(|word| whole.contains(word)))
            })
            .take(limit)
            .collect();
        json!({ "indexUid": query["indexUid"], "hits": hits, "processingTimeMs": 0, "query": words, "estimatedTotalHits": 1, "limit": limit, "offset": 0 })
    });
    Json(json!({ "results": results.collect::<Vec<_>>() }))
}

async fn asked(app: &Router, path: &str) -> Result<(StatusCode, Value)> {
    let response = app.clone().oneshot(Request::get(path).body(Body::empty())?).await?;
    let status = response.status();
    let location = response.headers().get("location").map(|at| at.to_str().map(str::to_owned)).transpose()?;
    let body = to_bytes(response.into_body(), 64 << 20).await?;
    let body = if let Some(location) = location { json!({ "location": location }) } else {
        serde_json::from_slice(&body).unwrap_or_else(|_| String::from_utf8_lossy(&body).into_owned().into())
    };
    Ok((status, body))
}

/// What nobody reads and the files do not hold is left out of a place.
fn compared(of: &str, mut body: Value) -> Value {
    if of == "places" {
        if let Some(versions) = body.get_mut("history").and_then(Value::as_array_mut) {
            versions.retain(|version| !version["code"].is_null());
            *versions = versions.iter().map(|version| json!({ "code": version["code"] })).collect();
        }
    }
    body
}

/// Where the two first differ.
fn differ(a: &Value, b: &Value, at: &str) -> Option<String> {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => {
            let names: BTreeSet<_> = a.keys().chain(b.keys()).collect();
            names.into_iter().find_map(|name| differ(a.get(name).unwrap_or(&Value::Null), b.get(name).unwrap_or(&Value::Null), &format!("{at}.{name}")))
        }
        (Value::Array(a), Value::Array(b)) if a.len() == b.len() => {
            a.iter().zip(b).enumerate().find_map(|(nth, (a, b))| differ(a, b, &format!("{at}[{nth}]")))
        }
        _ if a == b => None,
        _ => Some(format!("{at}: {} -> {}", a.to_string().chars().take(160).collect::<String>(), b.to_string().chars().take(160).collect::<String>())),
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_answer_is_the_one_told_before() -> Result<()> {
    let dir = PathBuf::from(std::env::var("NATION")?);
    std::fs::write(dir.join("search.key"), "synthetic")?;
    std::fs::write(dir.join("said-names.json"), r#"{"names": {}}"#)?;
    // The rule names the place a merged one became for the numbers it had.
    duckdb::Connection::open(dir.join("parcels.duckdb"))?.execute_batch(
        "UPDATE place_of_code SET place_id = p.redirect_to FROM place_current p
         WHERE p.place_id = place_of_code.place_id AND p.redirect_to IS NOT NULL;",
    )?;
    let (datasets, questions) = edition(&dir)?;
    let names = questions.names.iter().map(|name| serde_json::from_str(name)).collect::<serde_json::Result<Vec<Value>>>()?;
    let stub = Router::new().route("/multi-search", post(found)).with_state(Arc::new(names));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move { axum::serve(listener, stub).await });

    let former = former_data_api::router(former_data_api::AppState::open(&former_data_api::DataApiSettings {
        listen: "127.0.0.1:0".to_owned(),
        search_url: url.clone(),
        serving_dir: dir.to_string_lossy().into_owned(),
        copy_store: None,
        copy_region: None,
        copy_prefix: None,
        sido: Vec::new(),
        documents_url: None,
        release: Some("r1".to_owned()),
    })?);

    let contract = crate::IndexContract::read()?;
    let engine = crate::search::Engine {
        client: Client::new(&url, Some("synthetic"))?,
        index: contract.index.as_str().into(),
        kinds: contract.kinds.clone().into(),
        road_kind: contract.roads.kind.as_str().into(),
        synonyms: Arc::default(),
    };
    let deals = crate::deal_years::Deals::open(&contract, &dir, Some("r1"))?;
    let documents = crate::building_sites::Documents::open("http://127.0.0.1:9", "/v1/parcels/")?;
    let (_shelf, keeper, app) = opening_beside(datasets, crate::beside(engine, deals, documents)).await?;
    tracing_subscriber::fmt().with_ansi(false).init();
    keeper.look().await;
    let (open, _) = asked(&app, "/v1/regions").await?;
    ensure!(open == StatusCode::OK, "no edition opened");

    let (mut same, mut other): (BTreeMap<&str, [u32; 2]>, BTreeMap<&str, Vec<String>>) = Default::default();
    let mut more = 0;
    for (of, path) in questions.paths() {
        let ((was, before), (is, mut now)) = (asked(&former, &path).await?, asked(&app, &path).await?);
        // A number more than before is right when the former leads from it to this very place.
        if let (Some(had), Some(has)) = (before["history"].as_array(), now["history"].as_array().cloned()) {
            let said = |version: &Value| had.iter().any(|one| one["code"] == version["code"]);
            let (kept, added): (Vec<_>, Vec<_>) = has.into_iter().partition(said);
            for version in &added {
                let number = version["code"].as_str().unwrap_or_default();
                let (_, leads) = asked(&former, &format!("/v1/places:lookup?pnu={number}")).await?;
                ensure!(leads["location"] == format!("/v1/places/{}", now["place_id"].as_str().unwrap_or_default()), "{path}: {number} is another's");
            }
            more += usize::from(!added.is_empty());
            now["history"] = kept.into();
        }
        let what = if was == is { differ(&compared(of, before), &compared(of, now), "") } else { Some(format!("{was} {before} -> {is} {now}")) };
        match what {
            None => same.entry(of).or_default()[usize::from(was != StatusCode::OK)] += 1,
            Some(what) => other.entry(of).or_default().push(format!("{path}: {}", what.chars().take(260).collect::<String>())),
        }
    }
    told(&format!("places told with a number more, which led to them before too: {more}"));
    for (of, [ok, not]) in &same {
        told(&format!("same {of}: {ok} answered, {not} refused or not found"));
    }
    for (of, what) in &other {
        told(&format!("OTHER {of}: {}", what.len()));
        for line in what.iter().step_by((what.len() / 6).max(1)).take(7) {
            told(&format!("  {line}"));
        }
    }
    ensure!(other.is_empty(), "some answers are not the ones told before");
    Ok(())
}
