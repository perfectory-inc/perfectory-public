use std::sync::Arc;

use anyhow::{Context as _, Result};
use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, HeaderName, Request, StatusCode};
use axum::Router;
use meilisearch_sdk::client::Client;
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::{router, App, Named};
use crate::building_sites::{engine::Engine, Documents, Sites};
use crate::deals::DealZones;
use crate::search::Engine as SearchEngine;
use crate::serving::shelf::{dataset, edge, empty, Dataset, Shelf, CLOSED_KEY};
use crate::serving::{
    Keeper, Serving, COMPLEX, COMPLEX_EDGE, OTHER_CODE, PARCEL, PARCEL_DAILY, PARCEL_ID,
    PARCEL_NUMBER, REGION, REGION_MOVE, UNIT, UNIT_PRICE,
};

mod answers;
mod coming;
#[cfg(target_os = "linux")]
mod cpu;
mod deals;
mod industries;
mod nearby;
mod places;
mod regions;
mod search;
mod sites;

/// A standing parcel, the 동 it was born in, its number today and one it had.
const LAND: &str = "00000000-0000-5000-8000-000000000001";
const BORN_IN: &str = "9999910100";
const PNU: &str = "9999910100100120003";
const FORMER_PNU: &str = "9999920100100120003";
/// One that ended where [`LAND`] stands now, one that ended where nothing does, and an id [`LAND`] had too.
const ENDED: &str = "00000000-0000-5000-8000-000000000002";
const GONE: &str = "00000000-0000-5000-8000-000000000003";
const MERGED: &str = "00000000-0000-5000-8000-000000000004";

fn key(place_id: &str) -> String {
    format!("{BORN_IN}{place_id}")
}

fn standing(category: &str) -> Value {
    let place = json!({
        "place_id": LAND, "status": "standing", "pnu": PNU,
        "numbers": [
            { "pnu": PNU, "from": "2024-01-02", "until": null },
            { "pnu": FORMER_PNU, "from": null, "until": "2024-01-02" },
        ],
        "lon": 1.5, "lat": 1.5,
    });
    let land_register = json!({ "land_category": category });
    json!({ "sections": { "place": place, "land_register": land_register } })
}

fn ended(place_id: &str, pnu: &str, now_at: Option<&str>) -> Value {
    let place = json!({
        "place_id": place_id, "status": "ended", "pnu": pnu,
        "numbers": [{ "pnu": pnu, "from": null, "until": "2025-03-04" }],
        "lon": null, "lat": null, "now_at": now_at,
    });
    alone("place", &place)
}

/// A document of one section.
fn alone(section: &str, value: &Value) -> Value {
    json!({ "sections": { section: value } })
}

/// An edition of three parcels, its sources read on `day`.
fn edition(category: &str, day: &str) -> Result<Vec<Dataset>> {
    let source = |name: &str| {
        let read = json!({ "as_of": { name: day } });
        json!({ "sources": [name], "built": { "98": read, "99": read } })
    };
    let id =
        |id: &str, place_id: &str| json!({ "key": id, "born_in": BORN_IN, "place_id": place_id });
    let row = |key: String, document: Value| json!({ "key": key, "document": document });
    let priced = |land: &str, register_pk: &str, unit: i64| {
        let pk = Some(register_pk).filter(|pk| !pk.is_empty());
        let building = json!({ "register_pk": pk, "units": [unit] });
        row(key(land) + register_pk, alone("unit_prices", &building))
    };
    let mut units = source("집합건축물대장");
    units["other_sources"] = json!(["건축물대장 전유부"]);
    let from_the_other = json!({ "sections": { "units": [] }, "other_source": ["units"] });
    Ok(vec![
        dataset(
            PARCEL,
            &[
                row(key(LAND), standing(category)),
                row(key(ENDED), ended(ENDED, "9999910100100120004", Some(LAND))),
                row(key(GONE), ended(GONE, "9999910100100120005", None)),
            ],
        )?
        .with_facts(
            json!({ "place": source("필지 등록부"), "land_register": source("토지(임야)대장") }),
        ),
        dataset(
            PARCEL_DAILY,
            &[row(key(LAND), alone("deals", &json!({ "total": 1 })))],
        )?
        .with_facts(json!({ "deals": source("실거래가"), "court_auction": source("법원경매정보") })),
        dataset(
            PARCEL_ID,
            &[id(LAND, ""), id(ENDED, ""), id(GONE, ""), id(MERGED, LAND)],
        )?,
        dataset(
            PARCEL_NUMBER,
            &[
                id(PNU, LAND),
                id(FORMER_PNU, LAND),
                id("9999910100100120004", ENDED),
                id("9999910100100120005", GONE),
                id("9999940100100120005", ENDED),
            ],
        )?,
        dataset(UNIT, &[row(key(LAND), from_the_other)])?.with_facts(json!({ "units": units })),
        dataset(
            UNIT_PRICE,
            &[
                priced(LAND, "", 1),
                priced(LAND, "7-1", 2),
                priced(LAND, "7-12", 3),
                priced(ENDED, "7-1", 4),
            ],
        )?
        .with_facts(json!({ "unit_prices": source("공동주택가격") })),
        dataset(
            COMPLEX,
            &[
                json!({ "key": "c1", "summary": { "name": "가상단지" }, "document": { "name": "가상단지", "stage": "완료" } }),
                json!({ "key": "c2", "summary": { "name": "다른단지" }, "document": { "name": "다른단지", "stage": null } }),
            ],
        )?
        .with_facts(json!({ "complex": source("산업단지현황") })),
        dataset(
            REGION,
            &[json!({ "key": BORN_IN, "name": "다상동", "full_name": "가상도 나상시 다상동", "lat": 0.5, "lon": 0.5 })],
        )?,
        dataset(
            OTHER_CODE,
            &[
                json!({ "key": "9999930100", "code": BORN_IN }),
                json!({ "key": "9999930100", "code": "9999940100" }),
            ],
        )?,
        dataset(
            COMPLEX_EDGE,
            &[
                edge("c1", "가상단지", [1.0, 1.0, 1.0, 2.0]),
                edge("c1", "가상단지", [2.0, 1.0, 2.0, 2.0]),
            ],
        )?
        // Of no official source: nothing to tell of it.
        .with_facts(json!({ "complex_edge": { "sources": [], "built": { "00": { "as_of": {} } } } })),
    ])
}

const fn names() -> Named {
    Named {
        served: HeaderName::from_static("foundation-parcel-edition"),
        coming: HeaderName::from_static("foundation-parcel-edition-next"),
    }
}

/// The service on the edition `first`, and what changes its files.
async fn service() -> Result<(Arc<Shelf>, Keeper, Router)> {
    service_on(edition("대", "2026-12-30")?).await
}

/// [`service`] on an edition `first` of these datasets.
async fn service_on(datasets: Vec<Dataset>) -> Result<(Arc<Shelf>, Keeper, Router)> {
    let (shelf, keeper, app) = opening(datasets).await?;
    keeper.look().await;
    Ok((shelf, keeper, app))
}

/// [`service_on`] before it has read anything.
async fn opening(datasets: Vec<Dataset>) -> Result<(Arc<Shelf>, Keeper, Router)> {
    opening_with(datasets, |_| {}).await
}

/// What the handlers answer from, with nothing behind the addresses it asks.
fn over(serving: Serving) -> Result<App> {
    let nowhere = "http://127.0.0.1:9";
    Ok(App {
        serving,
        named: names(),
        engine: SearchEngine {
            client: Client::new(nowhere, Some("key"))?,
            index: "names".into(),
            kinds: Arc::from(["region".to_owned()]),
            road_kind: "road".into(),
            synonyms: Arc::default(),
        },
        sites: Sites {
            documents: Documents::open(nowhere, "/v1/parcels/by-pnu/")?,
            engine: Engine::open()?,
        },
        zones: Arc::new(DealZones::open()?),
    })
}

/// [`opening`] with what the handlers answer from as `change` leaves it.
async fn opening_with(
    datasets: Vec<Dataset>,
    change: impl FnOnce(&mut App),
) -> Result<(Arc<Shelf>, Keeper, Router)> {
    let (shelf, bucket) = Shelf::open().await?;
    shelf.close(&json!({})).await;
    shelf.publish("first", datasets).await?;
    let (keeper, serving) = Keeper::new(bucket, CLOSED_KEY.to_owned());
    let mut app = over(serving)?;
    change(&mut app);
    Ok((shelf, keeper, router(&app)?))
}

/// The answer for `/v1/parcels/{asked}`: its status, its headers and its body.
async fn ask(
    app: &Router,
    asked: &str,
    tag: Option<&str>,
) -> Result<(StatusCode, HeaderMap, Value)> {
    get(app, &format!("/v1/parcels/{asked}"), tag).await
}

async fn get(
    app: &Router,
    path: &str,
    tag: Option<&str>,
) -> Result<(StatusCode, HeaderMap, Value)> {
    let mut request = Request::get(path);
    if let Some(tag) = tag {
        request = request.header(header::IF_NONE_MATCH, tag);
    }
    let answer = app.clone().oneshot(request.body(Body::empty())?).await?;
    let (parts, body) = answer.into_parts();
    let body = to_bytes(body, 1 << 20).await?;
    let body = if body.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&body)?
    };
    Ok((parts.status, parts.headers, body))
}

fn tag(headers: &HeaderMap) -> Result<&str> {
    Ok(headers.get(header::ETAG).context("no tag")?.to_str()?)
}

#[tokio::test]
async fn nothing_is_answered_before_the_first_edition_was_read() -> Result<()> {
    let (_shelf, keeper, app) = opening(edition("대", "2026-12-30")?).await?;
    let (status, headers, _) = get(&app, "/v1/queryables", None).await?;
    assert_eq!(status, StatusCode::OK, "the release's own");
    assert!(!headers.contains_key("Foundation-Parcel-Edition"));
    let (status, headers, _) = ask(&app, PNU, None).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    assert!(headers.contains_key(header::RETRY_AFTER));
    assert!(!headers.contains_key("Foundation-Parcel-Edition"));
    keeper.look().await;
    assert_eq!(ask(&app, PNU, None).await?.0, StatusCode::OK);
    Ok(())
}

/// What a lane has not written yet is refused alone, and answered from the look after it was.
#[tokio::test]
async fn an_edition_without_the_parcels_answers_the_rest() -> Result<()> {
    let of_parcels = [
        PARCEL,
        PARCEL_DAILY,
        PARCEL_ID,
        PARCEL_NUMBER,
        UNIT,
        UNIT_PRICE,
    ];
    let datasets = edition("대", "2026-12-30")?;
    let rest = empty()?.into_iter().chain(datasets);
    let rest = rest.filter(|dataset| !of_parcels.contains(&dataset.name));
    let (shelf, keeper, app) = opening(vec![]).await?;
    shelf.publish_alone("first", rest).await?;
    keeper.look().await;

    let (status, _, told) = get(&app, "/v1/edition", None).await?;
    assert_eq!(status, StatusCode::OK, "{told}");
    let sections = told["sections"].as_object().context("no sections")?;
    assert_eq!(sections.keys().collect::<Vec<_>>(), ["complex"]);
    assert_eq!(get(&app, "/v1/complexes", None).await?.0, StatusCode::OK);
    let parcel = format!("/v1/parcels/{PNU}");
    for path in ["", "/units", "/unit-prices", "/nearby"] {
        let (status, ..) = get(&app, &format!("{parcel}{path}"), None).await?;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{path}");
    }

    shelf.publish("first", edition("대", "2026-12-30")?).await?;
    keeper.look().await;
    assert_eq!(get(&app, &parcel, None).await?.0, StatusCode::OK);
    Ok(())
}

#[tokio::test]
async fn a_parcel_is_answered_by_its_id_and_by_every_number_it_has_or_had() -> Result<()> {
    let (_shelf, _keeper, app) = service().await?;
    let (status, headers, answer) = ask(&app, LAND, None).await?;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CONTENT_TYPE], "application/json");
    assert_eq!(headers[header::LINK], r#"</v1/edition>; rel="describedby""#);
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-cache");
    assert_eq!(answer["address"]["region"], "가상도 나상시 다상동");
    assert_eq!(answer["complex"]["complex_id"], "c1");
    assert_eq!(
        answer["sections"]["land_register"]["value"]["land_category"],
        "대"
    );
    assert_eq!(answer["sections"]["deals"]["value"]["total"], 1);
    assert_eq!(
        answer["sections"]["court_auction"],
        json!({ "state": "none" })
    );
    let sections = answer["sections"].as_object().context("sections")?;
    assert_eq!(
        sections.keys().collect::<Vec<_>>(),
        ["court_auction", "deals", "land_register"],
        "where it is is told above them, and the units are asked for apart"
    );

    // The last is under a code the registry does not know: its 동 is under two others, and one has the lot.
    for name in [PNU, FORMER_PNU, MERGED, "9999930100100120003"] {
        let (status, _, same) = ask(&app, name, None).await?;
        assert_eq!((status, &same), (StatusCode::OK, &answer), "{name}");
    }
    Ok(())
}

/// A region that split has no one name after it.
#[tokio::test]
async fn a_parcel_under_a_code_no_longer_in_force_is_where_that_went_or_last_was() -> Result<()> {
    let now = json!({ "key": "9999920100", "name": "마상동", "full_name": "가상도 라상시 마상동", "lat": 0.5, "lon": 0.5 });
    let former = "가상도 옛나상시 다상동";
    for (code, name) in [("9999920100", "가상도 라상시 마상동"), ("", former)] {
        let moved = json!({ "key": BORN_IN, "now": code, "full_name": former });
        let mut datasets = edition("대", "2026-12-30")?;
        datasets.push(dataset(REGION, std::slice::from_ref(&now))?);
        datasets.push(dataset(REGION_MOVE, &[moved])?);
        let (_shelf, _keeper, app) = service_on(datasets).await?;
        let (_, _, answer) = ask(&app, LAND, None).await?;
        assert_eq!(answer["address"]["region"], name);
    }
    Ok(())
}

#[tokio::test]
async fn one_that_ended_is_answered_with_the_one_that_stands_there_or_alone() -> Result<()> {
    let (_shelf, _keeper, app) = service().await?;

    for name in [ENDED, "9999910100100120004"] {
        let (_, _, answer) = ask(&app, name, None).await?;
        assert_eq!(
            (&answer["place_id"], &answer["status"]),
            (&json!(LAND), &json!("standing"))
        );
        assert_eq!(
            answer["instead_of"],
            json!({ "place_id": ENDED, "pnu": "9999910100100120004", "until": "2025-03-04" })
        );
    }
    let (status, _, answer) = ask(&app, GONE, None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        (&answer["place_id"], &answer["status"]),
        (&json!(GONE), &json!("ended"))
    );
    assert_eq!(answer["sections"], json!({}));
    Ok(())
}

#[tokio::test]
async fn what_names_no_parcel_is_refused() -> Result<()> {
    let (_shelf, _keeper, app) = service().await?;
    for (asked, refused) in [
        ("9999910100100990003", StatusCode::NOT_FOUND),
        ("9999930100100990003", StatusCode::NOT_FOUND),
        // The two codes its 동 is also under have the lot, and it is not the same one.
        ("9999930100100120005", StatusCode::NOT_FOUND),
        (
            "00000000-0000-5000-8000-000000000009",
            StatusCode::NOT_FOUND,
        ),
        ("99999101001001200", StatusCode::BAD_REQUEST),
        ("land", StatusCode::BAD_REQUEST),
        ("-", StatusCode::BAD_REQUEST),
    ] {
        let (status, headers, _) = ask(&app, asked, None).await?;
        assert_eq!(status, refused, "{asked}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{asked}");
        assert_eq!(
            headers["Foundation-Parcel-Edition"], "first",
            "whoever writes down that it found nothing knows of which edition that is: {asked}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn an_answer_keeps_its_tag_in_every_edition_until_the_parcel_changes() -> Result<()> {
    let (shelf, keeper, app) = service().await?;
    let (_, first, _) = ask(&app, LAND, None).await?;
    let first = tag(&first)?;
    assert_eq!(
        ask(&app, LAND, Some(first)).await?.0,
        StatusCode::NOT_MODIFIED
    );

    shelf
        .publish("second", edition("대", "2026-12-31")?)
        .await?;
    keeper.look().await;
    let (status, headers, _) = ask(&app, LAND, Some(first)).await?;
    assert_eq!(
        status,
        StatusCode::NOT_MODIFIED,
        "its sources were read again and say the same"
    );
    assert_eq!(
        headers["Foundation-Parcel-Edition"], "second",
        "who writes down what it read knows of which edition it was"
    );

    shelf.publish("third", edition("전", "2026-12-31")?).await?;
    keeper.look().await;
    let (status, third, answer) = ask(&app, LAND, Some(first)).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        answer["sections"]["land_register"]["value"]["land_category"],
        "전"
    );
    assert_ne!(tag(&third)?, first);
    Ok(())
}

#[tokio::test]
async fn a_closed_section_goes_and_does_not_come_back_with_an_older_edition() -> Result<()> {
    let (shelf, keeper, app) = service().await?;
    let auction = |cases: Value| {
        let document = alone("court_auction", &cases);
        dataset(
            PARCEL_DAILY,
            &[json!({ "key": key(LAND), "document": document })],
        )
    };
    let of = |left_out: i64, cases: Value| -> Result<Vec<Dataset>> {
        let read =
            json!({ "as_of": { "법원경매정보": "2026-12-31" }, "closed_revision": left_out });
        let fact = json!({ "court_auction": {
            "sources": ["법원경매정보"],
            "built": { "99": read },
        } });
        let mut datasets = edition("대", "2026-12-31")?;
        datasets.push(auction(cases)?.with_facts(fact));
        Ok(datasets)
    };
    let state = |answer: &Value| answer["sections"]["court_auction"]["state"].clone();

    shelf
        .publish("with the case", of(5, json!({ "case": 1 }))?)
        .await?;
    keeper.look().await;
    assert_eq!(state(&ask(&app, LAND, None).await?.2), "given");

    let case = json!({ "court_auction": { "whole": false, "places": [], "cases": { LAND: 6 } } });
    shelf.close(&case).await;
    keeper.look().await;
    assert_eq!(state(&ask(&app, LAND, None).await?.2), "withheld");

    shelf
        .publish("without it", of(6, json!({ "case": 2 }))?)
        .await?;
    keeper.look().await;
    assert_eq!(state(&ask(&app, LAND, None).await?.2), "given");

    shelf
        .publish("a step back", of(5, json!({ "case": 1 }))?)
        .await?;
    keeper.look().await;
    assert_eq!(state(&ask(&app, LAND, None).await?.2), "withheld");
    Ok(())
}

#[tokio::test]
async fn the_units_of_a_parcel_are_an_answer_of_their_own() -> Result<()> {
    let (_shelf, _keeper, app) = service().await?;
    let (status, _, answer) = get(&app, &format!("/v1/parcels/{PNU}/units"), None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        answer,
        json!({ "state": "given", "source": "건축물대장 전유부", "value": [] })
    );

    for name in [GONE, ENDED, "9999910100100990003"] {
        let (status, _, _) = get(&app, &format!("/v1/parcels/{name}/units"), None).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name}");
    }
    Ok(())
}

#[tokio::test]
async fn the_unit_prices_on_a_parcel_are_told_building_by_building() -> Result<()> {
    let (_shelf, _keeper, app) = service().await?;
    let prices = format!("/v1/parcels/{PNU}/unit-prices");
    let unlinked = json!({ "register_pk": null, "units": [1] });
    let first = json!({ "register_pk": "7-1", "units": [2] });
    let twelfth = json!({ "register_pk": "7-12", "units": [3] });

    let (status, headers, answer) = get(&app, &prices, None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    assert_eq!(
        answer,
        json!({ "state": "given", "value": [unlinked, first, twelfth] })
    );
    let (_, _, answer) = get(&app, &format!("{prices}?register_pk=7-1"), None).await?;
    assert_eq!(answer, json!({ "state": "given", "value": [first] }));
    let (_, _, answer) = get(&app, &format!("{prices}?register_pk="), None).await?;
    assert_eq!(answer, json!({ "state": "given", "value": [unlinked] }));
    let (_, _, answer) = get(&app, &format!("{prices}?register_pk=7-2"), None).await?;
    assert_eq!(answer, json!({ "state": "none" }));

    for name in [GONE, ENDED, "9999910100100990003"] {
        let (status, _, _) = get(&app, &format!("/v1/parcels/{name}/unit-prices"), None).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name}");
    }
    Ok(())
}

#[tokio::test]
async fn the_complexes_are_listed_in_one_answer_and_told_one_by_one() -> Result<()> {
    let (shelf, _keeper, app) = service().await?;
    shelf.asked().await;
    let (status, headers, answer) = get(&app, "/v1/complexes", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    assert_eq!(
        answer,
        json!({ "complexes": [{ "name": "가상단지" }, { "name": "다른단지" }] })
    );
    assert!(
        shelf.asked().await.is_empty(),
        "the list was read with the edition"
    );

    let (status, headers, answer) = get(&app, "/v1/complexes/c2", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::LINK], r#"</v1/edition>; rel="describedby""#);
    assert_eq!(answer, json!({ "name": "다른단지", "stage": null }));
    let (status, _, _) = get(&app, "/v1/complexes/c3", None).await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    Ok(())
}

#[tokio::test]
async fn the_edition_tells_every_sections_sources_and_their_dates_once() -> Result<()> {
    let (_shelf, _keeper, app) = service().await?;
    let (status, headers, answer) = get(&app, "/v1/edition", None).await?;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers[header::CACHE_CONTROL], "private, max-age=60");
    assert_eq!(answer["edition"], "first");
    assert_eq!(
        answer["sections"]["land_register"],
        json!({ "sources": [{ "name": "토지(임야)대장", "as_of": { "98": "2026-12-30", "99": "2026-12-30" } }] })
    );
    assert_eq!(
        answer["sections"]["units"]["other_sources"],
        json!([{ "name": "건축물대장 전유부", "as_of": {} }]),
        "none of it is read yet"
    );
    assert_eq!(
        answer["sections"]
            .as_object()
            .context("sections")?
            .keys()
            .collect::<Vec<_>>(),
        [
            "complex",
            "court_auction",
            "deals",
            "land_register",
            "place",
            "unit_prices",
            "units"
        ]
    );
    let again = get(&app, "/v1/edition", Some(tag(&headers)?)).await?;
    assert_eq!(again.0, StatusCode::NOT_MODIFIED);
    assert_eq!(again.1[header::CACHE_CONTROL], "private, max-age=60");
    Ok(())
}
