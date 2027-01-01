//! The land of a parcel's buildings, over the documents as their gateway serves them and an edition's numbers.

use anyhow::{Context as _, Result};
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum::routing::get as got;
use axum::Router;
use serde_json::{json, Value};

use super::{alone, get, opening_beside};
use crate::building_sites::{building_sites, Documents, Sites};
use crate::copy::Copy;
use crate::serving::shelf::dataset;
use crate::serving::{OTHER_CODE, PARCEL, PARCEL_ID, PARCEL_NUMBER};

/// Two standing parcels, an id the first had too, and one that ended.
const P1: &str = "00000000-0000-5000-8000-000000000001";
const P2: &str = "00000000-0000-5000-8000-000000000002";
const P3: &str = "00000000-0000-5000-8000-000000000003";
const P4: &str = "00000000-0000-5000-8000-000000000004";

/// Codes under which two parcels have the lot 2 of 9999950101.
fn known_by_two_codes() -> [(&'static str, &'static str, &'static str); 1] {
    [("9999910201100020000", P1, "9999910101100010000")]
}

/// The route over the documents at `url` and an edition of the parcels above: P2 had the lot 9 before the lot 2. `more`
/// numbers are each of a parcel that has another today, in a 동 9999950101 is registered by too.
async fn service(url: String, more: &[(&str, &str, &str)]) -> Result<Router> {
    let dong = "9999910101";
    let parcel = |id: &str, pnu: &str, status: &str| {
        let place = json!({
            "place_id": id, "status": status, "pnu": pnu, "numbers": [], "lon": null, "lat": null,
        });
        json!({ "key": format!("{dong}{id}"), "document": alone("place", &place) })
    };
    let id = |id: &str, now: &str| json!({ "key": id, "born_in": dong, "place_id": now });
    let number = |pnu: &str, id: &str, now: &str, status: &str| json!({ "key": pnu, "born_in": dong, "place_id": id, "pnu": now, "status": status });
    let (first, second) = ("9999910101100010000", "9999910101100020000");
    let mut numbers = vec![
        number(first, P1, "", "standing"),
        number(second, P2, "", "standing"),
        number("9999910101100090000", P2, second, "standing"),
        number("9999910101100050000", P4, "", "ended"),
    ];
    numbers.extend(
        more.iter()
            .map(|(pnu, id, now)| number(pnu, id, now, "standing")),
    );
    let code = |code: &str, held: &str| json!({ "key": code, "code": held });
    let mut codes = vec![code("9999950101", dong), code("9999960101", dong)];
    codes.extend(more.iter().map(|(pnu, ..)| code("9999950101", &pnu[..10])));
    let datasets = vec![
        dataset(
            PARCEL,
            &[
                parcel(P1, first, "standing"),
                parcel(P2, second, "standing"),
                parcel(P4, "9999910101100050000", "ended"),
            ],
        )?,
        dataset(PARCEL_ID, &[id(P1, ""), id(P2, ""), id(P3, P2), id(P4, "")])?,
        dataset(PARCEL_NUMBER, &numbers)?,
        dataset(OTHER_CODE, &codes)?,
    ];
    let sites = Sites {
        documents: Documents::open(&url, "/v1/parcels/by-pnu/")?,
        engine: Copy::open()?,
    };
    let beside = Router::new()
        .route("/v1/places/{place_id}/building-sites", got(building_sites))
        .with_state(sites);
    let (_shelf, keeper, app) = opening_beside(datasets, beside).await?;
    keeper.look().await;
    Ok(app)
}

/// A host of served documents: each path's body, `404` for any other, and `502` for one with no body.
async fn documents(served: Vec<(String, Value)>) -> Result<String> {
    let served: std::collections::BTreeMap<_, _> = served.into_iter().collect();
    let app = Router::new().fallback(move |request: Request<Body>| {
        let found = served.get(request.uri().path()).cloned();
        async move {
            match found {
                Some(Value::Null) => (StatusCode::BAD_GATEWAY, String::new()),
                Some(body) => (StatusCode::OK, body.to_string()),
                None => (StatusCode::NOT_FOUND, String::new()),
            }
        }
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let url = format!("http://{}", listener.local_addr()?);
    tokio::spawn(async move { axum::serve(listener, app).await });
    Ok(url)
}

/// The document of a parcel's 부속지번: each side's entries as (register, kind, other parcel).
fn sub_parcels(
    pnu: &str,
    on_other: &[(&str, &str, &str)],
    from_other: &[(&str, &str, &str)],
) -> (String, Value) {
    let entries = |side: &[(&str, &str, &str)]| -> Vec<Value> {
        side.iter()
            .map(|(key, kind, other)| {
                json!({ "mgmt_key": key, "register_kind_name": kind, "other_pnu": other, "other_jibun": null })
            })
            .collect()
    };
    (
        format!("/v1/parcels/sub-parcels/by-pnu/{pnu}"),
        json!({ "pnu": pnu, "sub_parcels": {
            "on_other_parcels": entries(on_other), "on_other_total": on_other.len(),
            "from_other_parcels": entries(from_other), "from_other_total": from_other.len(),
        }}),
    )
}

/// A parcel's own document: its area by the land ledger and the reasons of its 토지이동 history with code 30.
fn parcel(pnu: &str, area_m2: f64, merged: &[&str]) -> (String, Value) {
    let history: Vec<_> = merged
        .iter()
        .map(|reason| json!({ "reason_code": "30", "reason": reason }))
        .collect();
    (
        format!("/v1/parcels/by-pnu/{pnu}"),
        json!({ "pnu": pnu, "characteristics": { "area_m2": area_m2 }, "transfer_history": history }),
    )
}

/// Parcel p1 (0001) is the 대지 of the 총괄표제부 K1, whose register names 0002 by its earlier number 0009, 0004
/// which p1 took in, and 0005 the registry says ended; another register, K2, of p1 stands on p2 as well.
fn site_documents() -> Vec<(String, Value)> {
    let (p1, p2) = ("9999910101100010000", "9999910101100020000");
    let k1 = |other| ("K1", "총괄표제부", other);
    vec![
        sub_parcels(
            p1,
            &[
                k1("9999910101100090000"),
                k1("9999910101100040000"),
                k1("9999910101100050000"),
                ("K2", "일반건축물", p2),
            ],
            &[],
        ),
        sub_parcels(p2, &[], &[k1(p1)]),
        parcel(p1, 100.5, &["4번과 합병"]),
        parcel(p2, 50.25, &[]),
        (
            format!("/v1/parcels/register-masters/by-pnu/{p1}"),
            json!({ "register_masters": { "records": [{ "plot_area_m2": "160.00" }] } }),
        ),
    ]
}

#[tokio::test]
async fn a_buildings_land_is_its_site_and_attached_parcels_from_either_end() -> Result<()> {
    let app = service(documents(site_documents()).await?, &[]).await?;
    let (status, _, whole) = get(&app, &format!("/v1/places/{P1}/building-sites"), None).await?;
    assert_eq!(status, StatusCode::OK, "{whole}");
    assert_eq!(whole["area_m2"], 100.5);
    let site = &whole["sites"][0];
    assert_eq!(site["mgmt_key"], "K1");
    assert_eq!(site["land_area_m2"], 150.75);
    assert_eq!(site["register_plot_area_m2"], 160.0);
    let lots: Vec<_> = site["lots"]
        .as_array()
        .context("no lots")?
        .iter()
        .map(|lot| {
            let told = |name: &str| lot[name].as_str().unwrap_or("-").to_owned();
            (
                told("pnu"),
                told("place_id"),
                told("role"),
                told("state"),
                told("gone_by"),
            )
        })
        .collect();
    let lot = |pnu: &str, place: &str, role: &str, state: &str, by: &str| {
        (
            pnu.to_owned(),
            place.to_owned(),
            role.to_owned(),
            state.to_owned(),
            by.to_owned(),
        )
    };
    assert_eq!(
        lots,
        [
            lot("9999910101100010000", P1, "site", "live", "-"),
            lot("9999910101100020000", P2, "attached", "live", "-"),
            lot("9999910101100040000", "-", "attached", "gone", "merger"),
            lot("9999910101100050000", P4, "attached", "gone", "registry"),
        ]
    );
    assert_eq!(whole["sites"][1]["mgmt_key"], "K2");
    assert!(whole["sites"][1]["register_plot_area_m2"].is_null());

    // Asked from the attached parcel: the same register whole, and no other of its site's.
    let (_, _, attached) = get(&app, &format!("/v1/places/{P2}/building-sites"), None).await?;
    assert_eq!(attached["area_m2"], 50.25);
    assert_eq!(attached["sites"].as_array().map(Vec::len), Some(1));
    assert_eq!(attached["sites"][0], *site);
    Ok(())
}

/// A register written before the registry's first edition names a lot under the codes its 동 had then: the one parcel's
/// that has it under the codes the registry knows, and nobody's when two have.
#[tokio::test]
async fn an_attached_parcel_named_under_other_codes_of_its_dong_is_the_same_lot() -> Result<()> {
    let (p1, p2) = ("9999910101100010000", "9999910101100020000");
    let k1 = |other| ("K1", "총괄표제부", other);
    let served = vec![
        sub_parcels(
            p1,
            &[k1("9999950101100020000"), k1("9999960101100020000")],
            &[],
        ),
        parcel(p1, 100.5, &[]),
        parcel(p2, 50.25, &[]),
    ];
    let app = service(documents(served.clone()).await?, &known_by_two_codes()).await?;
    let (status, _, body) = get(&app, &format!("/v1/places/{P1}/building-sites"), None).await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["sites"][0]["land_area_unknown_reason"], "lot_unknown");

    let app = service(documents(served).await?, &[]).await?;
    let (status, _, body) = get(&app, &format!("/v1/places/{P1}/building-sites"), None).await?;
    assert_eq!(status, StatusCode::OK, "{body}");
    let site = &body["sites"][0];
    let places: Vec<_> = site["lots"]
        .as_array()
        .context("no lots")?
        .iter()
        .map(|lot| lot["place_id"].clone())
        .collect();
    assert_eq!(places, [P1, P2], "{site}");
    assert_eq!(site["land_area_m2"], 150.75);
    Ok(())
}

#[tokio::test]
async fn a_buildings_land_is_never_told_short() -> Result<()> {
    let p1 = "9999910101100010000";
    // The merger's sentence is gone from the history: nothing says what became of the parcel.
    let mut unknown = site_documents();
    unknown.retain(|(path, _)| *path != format!("/v1/parcels/by-pnu/{p1}"));
    unknown.push(parcel(p1, 100.5, &[]));
    let app = service(documents(unknown).await?, &[]).await?;
    let (status, _, body) = get(&app, &format!("/v1/places/{P1}/building-sites"), None).await?;
    assert_eq!(status, StatusCode::OK);
    assert!(body["sites"][0]["land_area_m2"].is_null());
    assert_eq!(body["sites"][0]["land_area_unknown_reason"], "lot_unknown");

    // A list that was cut, asked from either end.
    let mut cut = site_documents();
    cut[0].1["sub_parcels"]["on_other_total"] = 101.into();
    let app = service(documents(cut).await?, &[]).await?;
    for place in [P1, P2] {
        let (_, _, body) = get(&app, &format!("/v1/places/{place}/building-sites"), None).await?;
        assert_eq!(
            body["sites"][0]["land_area_unknown_reason"], "truncated",
            "{place}"
        );
    }

    // A document that does not answer is no answer, not an unknown parcel.
    let mut failing = site_documents();
    failing.push((
        "/v1/parcels/by-pnu/9999910101100040000".to_owned(),
        Value::Null,
    ));
    let app = service(documents(failing).await?, &[]).await?;
    let asked = get(&app, &format!("/v1/places/{P1}/building-sites"), None).await?;
    assert_eq!(asked.0, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn a_parcel_with_no_attached_parcel_has_no_site_and_a_place_that_is_none_is_not_found(
) -> Result<()> {
    let alone = vec![parcel("9999910101100020000", 7.0, &[])];
    let app = service(documents(alone).await?, &[]).await?;
    let (status, _, body) = get(&app, &format!("/v1/places/{P2}/building-sites"), None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["area_m2"], 7.0);
    assert_eq!(body["sites"], json!([]));
    assert_eq!(body["place_id"], P2);
    let (status, _, merged) = get(&app, &format!("/v1/places/{P3}/building-sites"), None).await?;
    assert_eq!(
        (status, &merged),
        (StatusCode::OK, &body),
        "by an id it had too"
    );
    for place in ["none", P4, "9999910101100020000"] {
        let (status, _, _) = get(&app, &format!("/v1/places/{place}/building-sites"), None).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{place}");
    }
    Ok(())
}
