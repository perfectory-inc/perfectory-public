//! The deals, over an edition's files of them, its regions and its boundaries.

use std::sync::Arc;

use anyhow::Result;
use arrow_array::{ArrayRef, BooleanArray, Float64Array, Int64Array, RecordBatch, StringArray};
use axum::http::{header, StatusCode};
use axum::routing::get as got;
use axum::Router;
use chrono::{Days, NaiveDate, Utc};
use foundation_contracts::deals::{DealKind, ZoneGroup};
use serde_json::{json, Value};

use super::{get, opening_beside, tag};
use crate::deals::{deals, DealZones};
use crate::serving::shelf::{dataset, dataset_of, edge, whole, Dataset, Shelf};
use crate::serving::{
    Keeper, COMPLEX_DEAL, COMPLEX_EDGE, COMPLEX_REGION, DEAL, DEAL_CELL, DEAL_REGIONS, REGION,
    REGION_MOVE,
};

/// A deal as the lane leaves it.
#[derive(Clone)]
pub struct Sale {
    kind: DealKind,
    code: String,
    day: NaiveDate,
    /// What sold whole, or a unit of a building without one; and for how much.
    land: Option<f64>,
    price: i64,
    zone: ZoneGroup,
}

/// Land of 1 ㎡ in 계획관리.
pub fn land(code: &str, day: &str, price: i64) -> Sale {
    Sale {
        kind: DealKind::Land,
        code: code.to_owned(),
        day: day.parse().unwrap_or_default(),
        land: Some(1.0),
        price,
        zone: ZoneGroup::PlannedManagement,
    }
}

/// The same of a factory with a building of 2 ㎡.
fn factory(code: &str, day: &str, price: i64) -> Sale {
    let kind = DealKind::Factory;
    Sale {
        kind,
        ..land(code, day, price)
    }
}

/// A shop of 2 ㎡.
fn shop(code: &str, day: &str, price: i64) -> Sale {
    let (kind, land_area) = (DealKind::Commercial, None);
    Sale {
        kind,
        land: land_area,
        ..land(code, day, price)
    }
}

impl Sale {
    fn building(&self) -> Option<f64> {
        (self.kind != DealKind::Land).then_some(2.0)
    }

    #[expect(clippy::cast_precision_loss, reason = "the prices here are small")]
    fn per(&self, area: f64) -> f64 {
        self.price as f64 / area
    }

    fn of_day(&self) -> String {
        format!("{}", self.day.format("%Y%m%d"))
    }
}

/// Where a deal is beside a complex.
struct Beside {
    complex: &'static str,
    nth: i64,
    official: bool,
    within: Option<&'static str>,
}

/// The rows of these deals under their keys, and where they are beside a complex.
fn rows(sales: &[(String, Sale, Option<Beside>)]) -> Result<RecordBatch> {
    let text = |of: &dyn Fn(&Sale) -> Option<String>| -> ArrayRef {
        Arc::new(
            sales
                .iter()
                .map(|(_, sale, _)| of(sale))
                .collect::<StringArray>(),
        )
    };
    let number = |of: &dyn Fn(&Sale) -> Option<f64>| -> ArrayRef {
        Arc::new(
            sales
                .iter()
                .map(|(_, sale, _)| of(sale))
                .collect::<Float64Array>(),
        )
    };
    let count = |of: &dyn Fn(&Sale) -> Option<i64>| -> ArrayRef {
        Arc::new(
            sales
                .iter()
                .map(|(_, sale, _)| of(sale))
                .collect::<Int64Array>(),
        )
    };
    let keys = sales.iter().map(|(key, ..)| Some(key.as_str()));
    let none = |_: &Sale| None;
    let one_of = |whole: &'static str, unit: &'static str| {
        move |sale: &Sale| Some(sale.land.map_or(unit, |_| whole).to_owned())
    };
    let mut columns: Vec<(&str, ArrayRef)> = vec![
        ("key", Arc::new(keys.collect::<StringArray>())),
        ("code", text(&|sale| Some(sale.code.clone()))),
        (
            "zone",
            count(&|sale| i64::try_from(sale.zone as usize).ok()),
        ),
        ("sold", text(&one_of("whole", "unit"))),
        ("price_basis", text(&one_of("land", "building"))),
        (
            "price_10k_krw_per_m2",
            number(&|sale| {
                sale.land
                    .or_else(|| sale.building())
                    .map(|area| sale.per(area))
            }),
        ),
        (
            "price_10k_krw_per_building_m2",
            number(&|sale| sale.building().map(|area| sale.per(area))),
        ),
        ("jibun_raw", text(&|_| Some("9*".to_owned()))),
        ("deal_amount_10k_krw", count(&|sale| Some(sale.price))),
        ("land_area_m2", number(&|sale| sale.land)),
        ("building_area_m2", number(&Sale::building)),
        ("building_type", text(&none)),
        ("building_use", text(&none)),
        ("land_use", text(&none)),
        ("jimok", text(&none)),
        ("build_year", count(&|_| Some(2_001))),
        ("floor", text(&none)),
        ("share_dealing_type", text(&none)),
    ];
    if sales.iter().any(|(.., beside)| beside.is_some()) {
        let beside = || sales.iter().map(|(.., beside)| beside.as_ref());
        let turns = beside().map(|beside| beside.map(|beside| beside.nth));
        let official = beside().map(|beside| beside.map(|beside| beside.official));
        let within = beside().map(|beside| beside.and_then(|beside| beside.within));
        columns.extend([
            ("nth", Arc::new(turns.collect::<Int64Array>()) as ArrayRef),
            ("official", Arc::new(official.collect::<BooleanArray>())),
            ("within", Arc::new(within.collect::<StringArray>())),
        ]);
    }
    Ok(RecordBatch::try_from_iter(columns)?)
}

/// The file of these deals.
pub fn sold(sales: &[Sale]) -> Result<Dataset> {
    let mut keyed: Vec<_> = sales
        .iter()
        .map(|sale| {
            let (town, ri) = sale.code.split_at(8);
            let key = format!("{town}{}{ri}{}", sale.kind.letter(), sale.of_day());
            (key, sale.clone(), None)
        })
        .collect();
    keyed.sort_by(|(one, ..), (other, ..)| one.cmp(other));
    dataset_of(DEAL, &rows(&keyed)?)
}

/// The file of these deals beside a complex.
fn in_complexes(sales: Vec<(Sale, Beside)>) -> Result<Dataset> {
    let mut keyed: Vec<_> = sales
        .into_iter()
        .map(|(sale, beside)| {
            let of_day = sale.of_day();
            let key = format!("{}/{}{of_day}", beside.complex, sale.kind.letter());
            (key, sale, Some(beside))
        })
        .collect();
    keyed.sort_by(|(one, ..), (other, ..)| one.cmp(other));
    dataset_of(COMPLEX_DEAL, &rows(&keyed)?)
}

/// The 법정동 `code` the complex `id` is in: whether it is in another too, and whether its boundary says so.
fn within(id: &str, code: &str, [partial, drawn]: [bool; 2]) -> Value {
    json!({ "key": id, "code": code, "partial": partial, "drawn": drawn })
}

/// An edition of one 동 with its 리, 9999920000 renumbered into it, and two complexes side by side.
fn edition(known: &[Value]) -> Result<Vec<Dataset>> {
    let region = |code: &str, name: &str, full_name: &str, at: Option<[f64; 2]>| {
        let [lat, lon] = at.map_or([None; 2], |at| at.map(Some));
        json!({ "key": code, "name": name, "full_name": full_name, "lat": lat, "lon": lon })
    };
    let at = Some([36.1235, 127.1235]);
    let moved = |code: &str, now: &str| json!({ "key": code, "now": now, "full_name": "" });
    let side = |id: &str, lon: f64| edge(id, "", [lon, 36.1234, lon, 36.1236]);
    let mut datasets = vec![
        dataset(
            REGION,
            &[
                region("9900000000", "가상도", "가상도", at),
                region("9999900000", "가상시", "가상도 가상시", at),
                region("9999910000", "가동", "가상도 가상시 가동", None),
                region("9999910001", "가리", "가상도 가상시 가동 가리", None),
            ],
        )?,
        dataset(
            REGION_MOVE,
            &[
                moved("9999920000", "9999910000"),
                moved("9999930000", ""),
                moved("9999940001", "9999910001"),
            ],
        )?,
        dataset(
            COMPLEX_EDGE,
            &[
                side("c1", 127.1234),
                side("c1", 127.1236),
                side("c2", 127.1236),
                side("c2", 127.1238),
            ],
        )?,
    ];
    if !known.is_empty() {
        datasets.push(dataset(COMPLEX_REGION, known)?);
    }
    Ok(datasets)
}

/// The routes over [`edition`] and `more`.
async fn service(
    known: &[Value],
    more: impl IntoIterator<Item = Dataset>,
) -> Result<(Arc<Shelf>, Keeper, Router)> {
    let beside = Router::new()
        .route("/v1/deals", got(deals))
        .with_state(Arc::new(DealZones::open()?));
    let datasets = edition(known)?.into_iter().chain(more).collect();
    let (shelf, keeper, app) = opening_beside(datasets, beside).await?;
    keeper.look().await;
    Ok((shelf, keeper, app))
}

/// The answer to `asked` of the deals.
async fn ask(app: &Router, asked: &str) -> Result<Value> {
    let (status, _, answer) = get(app, &format!("/v1/deals?{asked}"), None).await?;
    assert_eq!(status, StatusCode::OK, "{asked}: {answer}");
    Ok(answer)
}

fn prices(answer: &Value) -> Vec<i64> {
    let deals = answer["deals"].as_array().into_iter().flatten();
    deals
        .filter_map(|deal| deal["deal_amount_10k_krw"].as_i64())
        .collect()
}

fn counts(answer: &Value) -> Vec<(i64, i64)> {
    let years = answer["years"].as_array().into_iter().flatten();
    years
        .filter_map(|year| Some((year["year"].as_i64()?, year["deal_count"].as_i64()?)))
        .collect()
}

#[tokio::test]
async fn the_dongs_a_complex_stands_in_say_how_they_are_known() -> Result<()> {
    let known = [
        within("c1", "9999910001", [false, true]),
        within("c2", "9999910000", [false, false]),
        within("c3", "9999940000", [true, false]),
        within("c4", "9999910001", [false, false]),
    ];
    let sales = [
        factory("9999910000", "2099-02-01", 3),
        factory("9999910001", "2099-03-01", 5),
        factory("9999950000", "2099-05-01", 8),
        shop("9999910001", "2099-01-01", 7),
        land("9999910001", "2099-01-01", 9),
    ];
    let (_shelf, _keeper, app) = service(&known, [sold(&sales)?]).await?;
    let ask = async |asked: &str| ask(&app, &format!("kind=factory&{asked}")).await;
    let both = ask("complex_ids=c1,c2").await?;
    assert_eq!(
        both["regions"],
        json!([
            {"legal_dong_code": "9999910001", "name": "가리", "full_name": "가상도 가상시 가동 가리",
             "chosen_by": "boundary"},
            {"legal_dong_code": "9999910000", "name": "가동", "full_name": "가상도 가상시 가동",
             "chosen_by": "official_source"}
        ])
    );
    let one = ask("complex_ids=c1").await?;
    let shared = ask("complex_ids=c1,c4").await?;
    assert_eq!(
        shared["regions"], one["regions"],
        "the boundary of one of them is enough"
    );
    let whole = ask("complex_ids=c2").await?;
    assert_eq!(one["years"][0]["deal_count"], 1);
    assert_eq!(whole["years"][0]["deal_count"], 2);
    assert_eq!(whole["years"], both["years"], "a 읍 is all its 리");
    assert_eq!(whole["deals"], both["deals"], "none twice");
    // Its 법정동 is known and no deal was reported there, which is not a 법정동 nobody knows.
    let no_deal = ask("complex_ids=c3").await?;
    assert_eq!(no_deal["regions"].as_array().map(Vec::len), Some(1));
    assert_eq!(no_deal["years"], json!([]));
    // The files say so, or one of those asked for has no 법정동.
    let some = ask("complex_ids=c1,none").await?;
    assert_eq!(some["regions"], one["regions"]);
    assert_eq!(
        [&one, &both, &no_deal, &some].map(|answer| &answer["regions_partial"]),
        [false, false, true, true]
    );
    for nowhere in ["complex_ids=none", "legal_dong_code=9999960000"] {
        let answer = ask(nowhere).await?;
        assert_eq!(answer["regions_partial"], false, "{nowhere}");
        for part in ["regions", "years", "deals"] {
            assert_eq!(answer[part], json!([]), "{nowhere}");
        }
        assert_eq!(
            answer["zones"],
            json!({"from": "", "to": "", "groups": []}),
            "{nowhere}"
        );
    }
    Ok(())
}

/// The complexes lie side by side, and a deal is told with each that one of its parcels is in.
#[tokio::test]
async fn a_deal_is_inside_a_complex_when_every_parcel_it_may_be_on_is() -> Result<()> {
    let known = [within("c1", "9999910001", [false, true])];
    let sales = [
        land("9999910001", "2099-01-01", 2),
        factory("9999910001", "2099-01-01", 8),
        factory("9999910101", "2099-01-01", 90),
    ];
    let (_shelf, _keeper, before) = service(&known, [sold(&sales)?]).await?;
    let not_yet = ask(&before, "kind=land&complex_ids=c1").await?;
    assert_eq!(
        not_yet["inside"],
        Value::Null,
        "before the edition has them"
    );

    let day = |price: u64| {
        let first = NaiveDate::from_ymd_opt(2099, 1, 1).unwrap_or_default();
        (first + Days::new(price)).to_string()
    };
    let told = |complex, price: u32, official, within| {
        let of = if price == 90 {
            factory("9999910101", &day(price.into()), price.into())
        } else {
            land("9999910001", &day(price.into()), price.into())
        };
        let nth = 1;
        let beside = Beside {
            complex,
            nth,
            official,
            within,
        };
        (of, beside)
    };
    let beside = in_complexes(vec![
        told("c1", 10, true, Some("c1")),
        told("c1", 20, true, Some("c1")),
        told("c1", 30, true, Some("c1 c2")),
        told("c2", 30, true, Some("c1 c2")),
        told("c1", 40, false, Some("c1")),
        told("c1", 50, true, None),
        told("c1", 60, true, None),
        told("c2", 70, true, Some("c2")),
        told("c1", 80, true, None),
        told("c1", 90, true, Some("c1")),
    ])?;
    let (_shelf, _keeper, app) = service(&known, [sold(&sales)?, beside]).await?;
    for (asked, of, boundary_only, unknown, undrawn) in [
        // Of 30 one parcel is in the next complex, and 50, 60 and 80 may be on one in none.
        ("land&complex_ids=c1", vec![20, 10], 1, 4, vec![]),
        (
            "land&complex_ids=c1,c2,c9",
            vec![70, 30, 20, 10],
            1,
            3,
            vec!["c9"],
        ),
        ("factory&complex_ids=c1", vec![90], 0, 0, vec![]),
    ] {
        let answer = ask(&app, &format!("kind={asked}")).await?;
        let inside = &answer["inside"];
        assert_eq!(prices(inside), of, "{asked}");
        assert_eq!(
            [
                &inside["deal_count"],
                &inside["years"][0]["deal_count"],
                &inside["boundary_only_count"],
                &inside["unknown_place_count"],
            ],
            [of.len(), of.len(), boundary_only, unknown],
            "{asked}"
        );
        assert_eq!(inside["undrawn_complex_ids"], json!(undrawn), "{asked}");
        let regions: Vec<_> = answer["regions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|region| [&region["legal_dong_code"], &region["chosen_by"]])
            .collect();
        assert_eq!(
            json!(regions),
            json!([["9999910001", "boundary"], ["9999910101", "inside_deals"]]),
            "the 동 of a deal inside is counted whatever the kind: {asked}"
        );
    }
    let of_factories = ask(&app, "kind=factory&complex_ids=c1").await?;
    assert_eq!(of_factories["years"][0]["deal_count"], 2);
    let of_its_zoning = ask(&app, "kind=land&complex_ids=c1&zone=planned_management").await?;
    assert_eq!(of_its_zoning["inside"]["deal_count"], 2);
    let of_another = ask(&app, "kind=land&complex_ids=c1&zone=industrial").await?;
    assert_eq!(of_another["inside"]["deal_count"], 0);
    assert_eq!(of_another["inside"]["unknown_place_count"], 0);
    for no_boundary in ["complex_ids=c9", "legal_dong_code=9999910001"] {
        let answer = ask(&app, &format!("kind=land&{no_boundary}")).await?;
        assert_eq!(answer["inside"], Value::Null, "{no_boundary}");
    }
    Ok(())
}

/// Two deals alike in kind, 법정동 and day are two, and one told with two complexes is one, in the order of their turns.
#[tokio::test]
async fn a_deal_told_with_two_complexes_is_listed_once() -> Result<()> {
    let known = [within("c1", "9999910001", [false, true])];
    let told = |complex, nth, price| {
        let beside = Beside {
            complex,
            nth,
            official: true,
            within: Some("c1,c2"),
        };
        (land("9999910001", "2099-01-01", price), beside)
    };
    let beside = in_complexes(vec![
        told("c1", 1, 5),
        told("c1", 2, 5),
        told("c1", 3, 4),
        told("c2", 1, 5),
        told("c2", 2, 5),
        told("c2", 3, 4),
    ])?;
    let sales = [land("9999910001", "2099-01-01", 5)];
    let (_shelf, _keeper, app) = service(&known, [sold(&sales)?, beside]).await?;
    for asked in ["c1", "c2", "c1,c2"] {
        let answer = ask(&app, &format!("kind=land&complex_ids={asked}")).await?;
        assert_eq!(prices(&answer["inside"]), [5, 5, 4], "{asked}");
        assert_eq!(answer["inside"]["deal_count"], 3, "{asked}");
    }
    Ok(())
}

/// A unit is priced over its own area, anything else over its land, the deals and the year alike.
fn priced_by_what_was_sold(kind: &str, answer: &Value) {
    let (part, basis, area) = if kind == "commercial" {
        ("unit", "building", 2.0)
    } else {
        ("whole", "land", 1.0)
    };
    let (deal, year) = (&answer["deals"][0], &answer["years"][0]);
    assert_eq!(
        (&deal["sold"], &deal["price_basis"]),
        (&part.into(), &basis.into())
    );
    assert_eq!(
        deal["price_10k_krw_per_m2"].as_f64(),
        deal["deal_amount_10k_krw"]
            .as_f64()
            .map(|price| price / area),
        "{kind}"
    );
    assert_eq!(
        year[format!("{part}_price")]["deal_count"],
        year["deal_count"],
        "{kind}"
    );
    let by_building = &year["whole_price_by_building"];
    assert_eq!(
        (&by_building["basis"], &by_building["deal_count"]),
        (&"building".into(), &i64::from(kind == "factory").into()),
        "neither a unit nor land is a building sold whole: {kind}"
    );
}

#[tokio::test]
async fn deals_of_a_kind_are_every_one_of_the_dong_or_the_complex() -> Result<()> {
    let known = [within("c1", "9999910001", [false, true])];
    let (_shelf, _keeper, before) = service(&known, []).await?;
    let (status, ..) = get(&before, "/v1/deals?kind=land&complex_ids=c1", None).await?;
    assert_eq!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "no files yet is not no deals"
    );

    let sales = [
        shop("9999910001", "2099-01-01", 7),
        factory("9999910001", "2099-01-01", 8),
        land("9999910000", "2098-01-01", 1),
        land("9999950000", "2098-01-01", 9),
        land("9999910001", "2099-01-01", 2),
        land("9999910001", "2099-01-02", 3),
        land("9999910000", "2099-01-03", 4),
    ];
    let (_shelf, _keeper, app) = service(&known, [sold(&sales)?]).await?;
    let town = ask(&app, "kind=land&legal_dong_code=9999910000").await?;
    assert_eq!(town["kind"], "land");
    assert_eq!(town["regions"][0]["chosen_by"], "request");
    assert_eq!(counts(&town), [(2098, 1), (2099, 3)], "a 읍 is all its 리");
    assert_eq!(prices(&town), [4, 3, 2, 1]);
    assert_eq!(
        town["deals"][1],
        json!({
            "deal_date": "2099-01-02", "legal_dong_code": "9999910001", "jibun_raw": "9*", "deal_amount_10k_krw": 3,
            "land_area_m2": 1.0, "building_area_m2": null, "building_type": null, "building_use": null, "land_use": null,
            "jimok": null, "build_year": 2001, "floor": null, "share_dealing_type": null, "sold": "whole",
            "price_10k_krw_per_m2": 3.0, "price_basis": "land"
        })
    );
    let by_former_code = ask(&app, "kind=land&legal_dong_code=9999920000").await?;
    assert_eq!(
        by_former_code, town,
        "asked for by the code it had, a 법정동 answers the same"
    );
    let year = ask(&app, "kind=land&legal_dong_code=9999910000&year=2098").await?;
    assert_eq!((prices(&year), counts(&year)), (vec![1], counts(&town)));
    let zoned = "kind=land&legal_dong_code=9999910000&zone=industrial";
    let zoned = ask(&app, zoned).await?;
    assert_eq!((prices(&zoned), counts(&zoned)), (vec![], vec![]));
    assert_eq!(
        zoned["zones"], town["zones"],
        "every zoning, to choose from"
    );
    assert_eq!(zoned["zone"], "industrial");
    assert!(town["zone"].is_null());
    // 계획관리지역, as the parcel's document words it.
    let of_parcel = "kind=land&legal_dong_code=9999910000\
                     &land_use=%EA%B3%84%ED%9A%8D%EA%B4%80%EB%A6%AC%EC%A7%80%EC%97%AD";
    let of_parcel = ask(&app, of_parcel).await?;
    assert_eq!(of_parcel["zone"], "planned_management");
    assert_eq!(prices(&of_parcel), prices(&town));
    for (kind, of_complex) in [
        ("land", vec![3, 2]),
        ("commercial", vec![7]),
        ("factory", vec![8]),
    ] {
        let answer = ask(&app, &format!("kind={kind}&complex_ids=c1")).await?;
        assert_eq!(prices(&answer), of_complex, "{kind}");
        priced_by_what_was_sold(kind, &answer);
        assert_eq!(answer["regions"][0]["chosen_by"], "boundary");
    }
    Ok(())
}

/// A 읍 whose deals of one year are more than a list has, several a day, in many pages of its file.
#[tokio::test]
async fn a_list_is_of_the_newest_and_of_one_day_in_the_order_of_their_rows() -> Result<()> {
    let first = NaiveDate::from_ymd_opt(2098, 12, 31).unwrap_or_default();
    let day = |n: u64| (first + Days::new(n / 4)).to_string();
    let sale = |n: u64| {
        let code = if n.is_multiple_of(2) {
            "9999910001"
        } else {
            "9999910000"
        };
        land(code, &day(n), n.try_into().unwrap_or_default())
    };
    let sales: Vec<Sale> = (0..1_204).map(sale).collect();
    let (_shelf, _keeper, app) = service(&[], [sold(&sales)?]).await?;
    // Four a day: the 읍's own two first, then those of its 리.
    let newest: Vec<i64> = (0..301)
        .rev()
        .flat_map(|day| [1, 3, 0, 2].map(|n| day * 4 + n))
        .collect();
    let town = "kind=land&legal_dong_code=9999910000";
    let recent = ask(&app, town).await?;
    assert_eq!(counts(&recent), [(2098, 4), (2099, 1_200)]);
    assert_eq!(prices(&recent), newest[..20]);
    let of_year = ask(&app, &format!("{town}&year=2099")).await?;
    assert_eq!(prices(&of_year), newest[..1_000]);
    let of_the_year_before = ask(&app, &format!("{town}&year=2098")).await?;
    assert_eq!(prices(&of_the_year_before), [1, 3, 0, 2]);
    Ok(())
}

#[tokio::test]
async fn the_figures_go_as_far_as_the_newest_contract_of_the_country() -> Result<()> {
    let today = (Utc::now() + chrono::TimeDelta::hours(9)).date_naive();
    let ago = |days: u64| (today - Days::new(days)).to_string();
    let sales = [land("9999910000", "2020-01-01", 1)];
    let built = |day: &str| {
        let as_of = json!({ DealKind::Land.source(): day });
        json!({ "deal": { "sources": [], "built": { "00": { "as_of": as_of } } } })
    };
    for (newest, told) in [(ago(364), Some(ago(364))), (ago(366), None)] {
        let deals = sold(&sales)?.with_facts(built(&newest));
        let (_shelf, _keeper, app) = service(&[], [deals]).await?;
        let of = async |kind: &str| -> Result<Value> {
            let answer = ask(&app, &format!("kind={kind}&legal_dong_code=9999910000")).await?;
            Ok(answer["as_of"].clone())
        };
        assert_eq!(of("land").await?, json!(told));
        assert_eq!(of("factory").await?, Value::Null, "each kind has its own");
    }
    Ok(())
}

#[tokio::test]
async fn the_map_is_given_the_answers_the_lane_finished() -> Result<()> {
    let squares =
        json!({ "key": "1397706426", "answer": { "parcels": { "pnu": ["9999910100100020000"] } } });
    let more = [
        whole(DEAL_REGIONS, &[("factory-legal_dong", "regions")]),
        dataset(DEAL_CELL, &[squares])?,
    ];
    let (_shelf, _keeper, app) = service(&[], more).await?;
    let regions = "/v1/deals/regions?kind=factory&level=legal_dong";
    let (status, headers, _) = get(&app, regions, None).await?;
    assert_eq!(status, StatusCode::TEMPORARY_REDIRECT);
    let location = headers[header::LOCATION].to_str()?;
    assert!(
        location.starts_with("/v1/answers/deal-regions/"),
        "{location}"
    );
    for wrong in ["kind=factory", "kind=factory&level=ri", "level=sigungu"] {
        let uri = format!("/v1/deals/regions?{wrong}");
        assert_eq!(
            get(&app, &uri, None).await?.0,
            StatusCode::BAD_REQUEST,
            "{uri}"
        );
    }

    let (status, _, cell) = get(&app, "/v1/deals/cells/14/13977/6426", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(cell["parcels"]["pnu"], json!(["9999910100100020000"]));
    let (status, _, empty) = get(&app, "/v1/deals/cells/14/1/1", None).await?;
    assert_eq!(
        (
            status,
            &empty["parcels"]["pnu"],
            &empty["left_out_deal_count"]
        ),
        (StatusCode::OK, &json!([]), &json!(0))
    );
    let (status, ..) = get(&app, "/v1/deals/cells/14/x/1", None).await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        get(&app, "/v1/deals/cells/13/1/1", None).await?.0,
        StatusCode::NOT_FOUND
    );

    let (_shelf, _keeper, before) = service(&[], []).await?;
    for path in [regions, "/v1/deals/cells/14/13977/6426"] {
        assert_eq!(
            get(&before, path, None).await?.0,
            StatusCode::SERVICE_UNAVAILABLE,
            "an edition without them is not a map without deals: {path}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_question_of_deals_that_is_not_one_is_refused() -> Result<()> {
    let (_shelf, _keeper, app) = service(&[], []).await?;
    let too_many = format!("kind=land&complex_ids={}", vec!["c"; 101].join(","));
    for wrong in [
        "legal_dong_code=9999910000",
        "kind=apartment&legal_dong_code=9999910000",
        "kind=land",
        "kind=land&complex_ids=",
        "kind=land&complex_ids=c1,,c2",
        &too_many,
        "kind=land&complex_ids=c1&legal_dong_code=9999910001",
        "kind=land&legal_dong_code=99999",
        "kind=land&legal_dong_code=999991000x",
        "kind=land&legal_dong_code=9999910000&year=x",
        "kind=land&legal_dong_code=9999910000&zone=x",
        "kind=land&legal_dong_code=9999910000&zone=industrial&land_use=%EA%B3%B5%EC%97%85",
    ] {
        let uri = format!("/v1/deals?{wrong}");
        assert_eq!(
            get(&app, &uri, None).await?.0,
            StatusCode::BAD_REQUEST,
            "{uri}"
        );
    }
    Ok(())
}

/// The deals change with the edition and with nothing else.
#[tokio::test]
async fn deals_held_are_unchanged_until_an_edition_has_others() -> Result<()> {
    let uri = "/v1/deals?kind=land&legal_dong_code=9999910000";
    let of = |price| sold(&[land("9999910001", "2099-01-01", price)]);
    let (shelf, keeper, app) = service(&[], [of(1)?]).await?;
    let (status, headers, _) = get(&app, uri, None).await?;
    assert_eq!(status, StatusCode::OK);
    let first = tag(&headers)?.to_owned();
    let (status, headers, _) = get(&app, uri, Some(&first)).await?;
    assert_eq!(status, StatusCode::NOT_MODIFIED);
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-cache");

    let mut second = edition(&[])?;
    second.push(of(2)?);
    shelf.publish("second", second).await?;
    keeper.look().await;
    let (status, headers, answer) = get(&app, uri, Some(&first)).await?;
    assert_eq!((status, prices(&answer)), (StatusCode::OK, vec![2]));
    assert_eq!(headers["Foundation-Parcel-Edition"], "second");
    Ok(())
}
