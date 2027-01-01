use anyhow::Result;
use axum::http::StatusCode;
use axum::Router;
use geo::{Destination as _, Geodesic, Point};
use serde_json::{json, Value};

use super::{
    edition, ended, get, key, service_on, standing, BORN_IN, ENDED, FORMER_PNU, GONE, LAND, MERGED,
    PNU,
};
use crate::serving::shelf::{dataset, Dataset};
use crate::serving::{FACILITY, HIGHWAY_ACCESS, PARCEL, PARCEL_NUMBER, STORE};

/// Where [`LAND`] stands here: latitude, longitude.
const HERE: (f64, f64) = (36.1235, 127.1235);

/// The point `metres` from [`HERE`] at `bearing` degrees from north.
fn away(bearing: f64, metres: f64) -> (f64, f64) {
    let (lat, lon) = HERE;
    let at = Geodesic.destination(Point::new(lon, lat), bearing, metres);
    (at.y(), at.x())
}

/// How many stores stand at each point: a key is a band of latitude, its rows from west to east.
fn stores(held: &[((f64, f64), i64)]) -> Result<Dataset> {
    let mut held = held.to_vec();
    held.sort_by(|((_, west), _), ((_, east), _)| west.total_cmp(east));
    let rows = held.iter().map(|((lat, lon), stores)| {
        json!({ "key": format!("{:04.0}", (lat * 200.0).floor()), "lat": lat, "lon": lon, "stores": stores })
    });
    dataset(STORE, &rows.collect::<Vec<_>>())
}

/// The service on [`LAND`] at `point`, with `stores` in the country.
async fn service(point: Option<(f64, f64)>, stores: Dataset) -> Result<Router> {
    let mut land = standing("대");
    let place = &mut land["sections"]["place"];
    (place["lat"], place["lon"]) = (json!(point.map(|at| at.0)), json!(point.map(|at| at.1)));
    let facility = |key: &str,
                    kind: &str,
                    row_key: &str,
                    words: [Option<&str>; 2],
                    at: [f64; 2]| {
        let ([name, detail], [lat, lon]) = (words, at);
        json!({ "key": key, "kind": kind, "row_key": row_key, "name": name, "detail": detail, "lat": lat, "lon": lon })
    };
    let access = |sigungu: &str, route: &str, name: String| json!({ "key": sigungu, "route_name": route, "facility_name": name });
    let numbered = |pnu: &str| json!({ "key": pnu, "born_in": BORN_IN, "place_id": LAND });
    let mut datasets = edition("대", "2026-12-30")?;
    datasets.extend([
        dataset(
            PARCEL,
            &[
                json!({ "key": key(LAND), "document": land }),
                json!({ "key": key(ENDED), "document": ended(ENDED, "9999910100100120004", Some(LAND)) }),
                json!({ "key": key(GONE), "document": ended(GONE, "9999910100100120005", None) }),
            ],
        )?,
        dataset(PARCEL_NUMBER, &[numbered(PNU), numbered(FORMER_PNU)])?,
        dataset(
            FACILITY,
            &[
                facility("0", "airport", "b", [Some("가공항"), None], [37.1235, 127.1235]),
                facility("0", "airport", "a", [Some("나공항"), None], [37.1235, 127.1235]),
                facility("3", "school", "east", [Some("동쪽"), Some("초등학교")], [36.1235, 127.1239]),
                facility("3", "school", "north", [Some("북쪽"), Some("중학교")], [36.12385, 127.1235]),
                facility("4", "university", "u", [None, Some("대학교")], [36.1235, 127.1235]),
            ],
        )?,
        dataset(
            HIGHWAY_ACCESS,
            &(1..24)
                .map(|n| access("99999", "가상선", format!("{n:02} IC")))
                .chain([access("99998", "다른선", "다른 IC".to_owned())])
                .collect::<Vec<_>>(),
        )?,
        stores,
    ]);
    let (_shelf, _keeper, app) = service_on(datasets).await?;
    Ok(app)
}

async fn near(app: &Router, asked: &str) -> Result<(StatusCode, Value)> {
    let (status, _, answer) = get(app, &format!("/v1/parcels/{asked}"), None).await?;
    Ok((status, answer))
}

#[tokio::test]
async fn what_is_near_a_parcel_is_measured_when_asked() -> Result<()> {
    // A metre inside a reach counts and a metre outside does not, whichever way it lies; at 3 km, two metres.
    let around = stores(&[
        (HERE, 1),
        (away(0.0, 499.0), 2),
        (away(45.0, 499.0), 4),
        (away(270.0, 499.0), 8),
        (away(0.0, 501.0), 100),
        (away(45.0, 501.0), 100),
        (away(270.0, 501.0), 100),
        (away(45.0, 999.0), 1000),
        (away(270.0, 1001.0), 10_000),
        (away(0.0, 2998.0), 20_000),
        (away(45.0, 2998.0), 30_000),
        (away(45.0, 3002.0), 100_000),
        (away(270.0, 3002.0), 100_000),
    ])?;
    let app = service(Some(HERE), around).await?;
    let (status, headers, answer) = get(&app, &format!("/v1/parcels/{LAND}/nearby"), None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    assert_eq!(answer["located"], true);
    // 0.0004 of a degree east is 36 m here and 0.00035 north 39: the nearer in metres, not in degrees. Two airports
    // at one point: the smaller key.
    assert_eq!(
        answer["nearest"],
        json!([
            { "kind": "airport", "name": "나공항", "detail": null, "distance_m": 110_971 },
            { "kind": "school", "name": "동쪽", "detail": "초등학교", "distance_m": 36 },
            { "kind": "university", "name": null, "detail": "대학교", "distance_m": 0 },
        ])
    );
    assert_eq!(
        answer["stores"],
        json!([
            { "reach_m": 500, "count": 15 },
            { "reach_m": 1000, "count": 1315 },
            { "reach_m": 3000, "count": 61_315 },
        ])
    );
    let access = &answer["highway_access_points"];
    assert_eq!(access["total"], 23);
    assert_eq!(access["records"].as_array().map(Vec::len), Some(20));
    assert_eq!(
        access["records"][0],
        json!({ "route_name": "가상선", "facility_name": "01 IC" })
    );

    // The access points are those of the 시군구 it is in now, whatever it is asked for by.
    for name in [PNU, FORMER_PNU, MERGED] {
        assert_eq!(
            near(&app, &format!("{name}/nearby")).await?,
            (StatusCode::OK, answer.clone()),
            "{name}"
        );
    }
    for (asked, count) in [(498, 1), (750, 315), (3000, 61_315)] {
        let (_, one) = near(&app, &format!("{LAND}/nearby?store_reach_m={asked}")).await?;
        assert_eq!(one["stores"], json!([{ "reach_m": asked, "count": count }]));
        assert_eq!(one["nearest"], answer["nearest"]);
    }
    for refused in ["0", "3001", "-1", "%2B500", "0500", "12.5", "near", ""] {
        let (status, why) = near(&app, &format!("{LAND}/nearby?store_reach_m={refused}")).await?;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert!(why.to_string().contains("from 1 to 3000"), "{why}");
    }
    Ok(())
}

#[tokio::test]
async fn a_point_three_metres_away_counts_nearly_the_same_stores() -> Result<()> {
    // A store on every metre from 480.5 m to 519.5 m, along each of 72 directions: 20 of 40 are in reach.
    let around: Vec<_> = (0..72)
        .flat_map(|way| (0..40).map(move |step| (way, step)))
        .map(|(way, step)| (away(f64::from(way) * 5.0, 480.5 + f64::from(step)), 1))
        .collect();
    let mut counted = Vec::new();
    for metres in [0.0, 3.0] {
        let app = service(Some(away(90.0, metres)), stores(&around)?).await?;
        let (_, answer) = near(&app, &format!("{LAND}/nearby")).await?;
        counted.extend(answer["stores"][0]["count"].as_i64());
    }
    assert_eq!(counted[0], 72 * 20);
    assert!((counted[1] - counted[0]).abs() <= 14, "{counted:?}");
    Ok(())
}

#[tokio::test]
async fn a_parcel_whose_point_is_not_known_does_not_say_nothing_is_near() -> Result<()> {
    let app = service(None, stores(&[(HERE, 1)])?).await?;
    let (status, unknown) = near(&app, &format!("{LAND}/nearby")).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(unknown["located"], false);
    assert_eq!(unknown["nearest"], json!([]));
    assert_eq!(unknown["stores"], json!([]));
    assert_eq!(unknown["highway_access_points"]["total"], 23);

    for (asked, refused) in [
        (ENDED, StatusCode::NOT_FOUND),
        (GONE, StatusCode::NOT_FOUND),
        ("9999910100100990003", StatusCode::NOT_FOUND),
        ("land", StatusCode::BAD_REQUEST),
    ] {
        let (status, _) = near(&app, &format!("{asked}/nearby")).await?;
        assert_eq!(status, refused, "{asked}");
    }
    Ok(())
}

#[tokio::test]
async fn stores_out_of_their_order_are_not_answered_from() -> Result<()> {
    let from_east_to_west = [
        json!({ "key": "7224", "lat": 36.1235, "lon": 127.1239, "stores": 1 }),
        json!({ "key": "7224", "lat": 36.1235, "lon": 127.1235, "stores": 1 }),
    ];
    let app = service(Some(HERE), dataset(STORE, &from_east_to_west)?).await?;
    let (status, _) = near(&app, &format!("{LAND}/nearby")).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}
