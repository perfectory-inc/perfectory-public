use anyhow::Result;
use axum::http::{header, StatusCode};
use serde_json::{json, Value};

use super::{get, service, ENDED, FORMER_PNU, GONE, LAND, MERGED, PNU};

/// What `/v1/places/{place_id}` says of a parcel that is not the one standing under its own id.
fn no_more(place_id: &str, status: &str) -> Value {
    json!({
        "place_id": place_id, "unit": "parcel", "scope": "99", "status": status, "current_code": null,
        "redirect_to": null, "now_at": null, "lat": null, "lon": null, "enclosing_complex_id": null, "history": [],
    })
}

fn version(order: i64, code: &str) -> Value {
    json!({
        "version_seq": order, "status": "current", "code": code, "redirect_to": null, "release_id": null,
        "published_at": null, "removed": false,
    })
}

#[tokio::test]
async fn a_place_is_a_parcel_by_its_own_id() -> Result<()> {
    let (_shelf, _keeper, app) = service().await?;
    let (status, headers, answer) = get(&app, &format!("/v1/places/{LAND}"), None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    let mut stands = no_more(LAND, "current");
    stands["current_code"] = json!(PNU);
    stands["now_at"] = json!(LAND);
    (stands["lat"], stands["lon"]) = (json!(1.5), json!(1.5));
    stands["enclosing_complex_id"] = json!("c1");
    stands["history"] = json!([version(1, FORMER_PNU), version(2, PNU)]);
    assert_eq!(answer, stands);

    let (_, _, answer) = get(&app, &format!("/v1/places/{ENDED}"), None).await?;
    let mut ended = no_more(ENDED, "historic");
    ended["now_at"] = json!(LAND);
    ended["history"] = json!([version(1, "9999910100100120004")]);
    assert_eq!(answer, ended);

    let (_, _, answer) = get(&app, &format!("/v1/places/{GONE}"), None).await?;
    let mut gone = no_more(GONE, "historic");
    gone["history"] = json!([version(1, "9999910100100120005")]);
    assert_eq!(answer, gone);

    let (_, _, answer) = get(&app, &format!("/v1/places/{MERGED}"), None).await?;
    let mut merged = no_more(MERGED, "redirected");
    (merged["redirect_to"], merged["now_at"]) = (json!(LAND), json!(LAND));
    assert_eq!(answer, merged);

    for none in ["00000000-0000-5000-8000-000000000009", PNU, "p"] {
        let (status, headers, _) = get(&app, &format!("/v1/places/{none}"), None).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{none}");
        assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    }
    Ok(())
}

#[tokio::test]
async fn a_number_leads_to_the_place_that_has_or_had_it() -> Result<()> {
    let (_shelf, _keeper, app) = service().await?;
    for (pnu, place_id) in [
        (PNU, LAND),
        (FORMER_PNU, LAND),
        ("9999910100100120004", ENDED),
        // Under a code the registry does not know: one of the two its 동 is also under has the lot.
        ("9999930100100120003", LAND),
        ("%209999910100100120003%20", LAND),
    ] {
        let (status, headers, _) = get(&app, &format!("/v1/places:lookup?pnu={pnu}"), None).await?;
        assert_eq!(status, StatusCode::SEE_OTHER, "{pnu}");
        assert_eq!(headers[header::LOCATION], format!("/v1/places/{place_id}"));
        assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    }
    let (status, headers, answer) =
        get(&app, "/v1/places:lookup?pnu=9999910100100990003", None).await?;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    assert_eq!(answer, json!({ "error": "no_place_id" }));
    let (status, _, _) = get(&app, &format!("/v1/places:lookup?pnu={LAND}"), None).await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    Ok(())
}

#[tokio::test]
async fn what_is_near_a_place_is_what_is_near_the_parcel() -> Result<()> {
    let (_shelf, _keeper, app) = service().await?;
    let near = |of: &str| format!("/v1/{of}/{LAND}/nearby?store_reach_m=700");
    let (status, _, answer) = get(&app, &near("places"), None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer, get(&app, &near("parcels"), None).await?.2);
    assert_eq!(answer["stores"][0]["reach_m"], 700);
    for name in [GONE, PNU, "p"] {
        let (status, _, _) = get(&app, &format!("/v1/places/{name}/nearby"), None).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{name}");
    }
    Ok(())
}
