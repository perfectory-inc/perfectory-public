//! What is held against what. The answers are written here by hand as the data API gives them; its own tests ask itself.

use std::collections::BTreeMap;
use std::future::{ready, Future};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::Context as _;
use bytes::Bytes;
use serde_json::{json, Value};
use tokio::time::sleep;

use super::{ask, Asked, Service, AT_ONCE};
use crate::datasets::{COMPLEX, PARCEL, PARCEL_DAILY, PARCEL_ID, PARCEL_NUMBER, UNIT, UNIT_PRICE};
use crate::shape::{Built, Fact, List, Sample, PLACE};
use crate::shelf::Answers;

/// The 동 the parcels were born in.
const TOWN: &str = "9999900001";
const ENERGY: &str = r#"{"kwh":[1,2.50]}"#;
const REGISTER: &str = r#"{"category":"대"}"#;
const LINE: &str = r#"{"name":"가상단지"}"#;
const COMPLEX_1: &str = r#"{"name":"가상단지","stage":"완료"}"#;

fn id(parcel: char) -> String {
    format!("{parcel}0000000-0000-5000-8000-000000000000")
}

fn pnu(lot: u32) -> String {
    format!("{TOWN}1{lot:04}0000")
}

/// A place as a lane gives it: the numbers it had, the first of them its own, and what stands there when it ended.
fn place(parcel: char, numbers: &[String], ended: bool, now_at: Option<char>) -> Value {
    let history = numbers.iter().enumerate().map(|(at, number)| {
        let from = (at == 0).then_some("2024-01-02");
        json!({ "pnu": number, "from": from, "until": from.is_none().then_some("2024-01-02") })
    });
    json!({
        "place_id": id(parcel), "status": if ended { "ended" } else { "standing" }, "pnu": numbers[0],
        "numbers": history.collect::<Vec<_>>(), "lon": 1.5, "lat": 1.25, "now_at": now_at.map(id),
    })
}

/// `a` stands and had another number, `b` ended where `a` stands now, and `c` where nothing does.
fn places() -> [Value; 3] {
    [
        place('a', &[pnu(1), pnu(9)], false, None),
        place('b', &[pnu(2)], true, Some('a')),
        place('c', &[pnu(3)], true, None),
    ]
}

/// The rows of a section, as a list keeps them.
fn kept(rows: Vec<(String, Option<String>)>) -> Fact {
    let places = rows.iter().map(|(_, value)| u64::from(value.is_some()));
    let built = Built {
        places: places.sum(),
        ..Built::default()
    };
    let rows = rows.into_iter().map(|(key, value)| Sample {
        key,
        value,
        other_source: false,
    });
    Fact {
        built: BTreeMap::from([("99".to_owned(), built)]),
        samples: BTreeMap::from([("99".to_owned(), rows.collect())]),
        ..Fact::default()
    }
}

fn key(parcel: char) -> String {
    TOWN.to_owned() + &id(parcel)
}

fn says(parcel: char, text: &str) -> (String, Option<String>) {
    (key(parcel), Some(text.to_owned()))
}

/// The sections of the parcels, as their list keeps them.
fn parcels() -> Vec<(&'static str, Fact)> {
    let [a, b, c] = places().map(|place| Some(place.to_string()));
    let mut register = kept(vec![says('a', REGISTER)]);
    for row in register.samples.values_mut().flatten() {
        row.other_source = true;
    }
    // The last is no more.
    let places = [('a', a), ('b', b), ('c', c), ('e', None)];
    let places = places.map(|(parcel, place)| (key(parcel), place));
    // Something was known of a parcel before it ended.
    let energy = [says('a', ENERGY), says('c', "{}")];
    vec![
        (PLACE, kept(places.into())),
        ("energy", kept(energy.into())),
        ("land_register", register),
        ("ownership", kept(vec![(key('a'), None)])),
    ]
}

/// What leads to the parcels, as its lists keep it.
fn names() -> [(&'static str, Fact); 2] {
    let (stands, its_own) = (id('a'), pnu(1));
    // The last was merged into the first.
    let ids = [('a', ""), ('b', ""), ('c', ""), ('d', &*stands)];
    let ids = ids.map(|(parcel, place_id)| {
        let row = json!({ "born_in": TOWN, "place_id": place_id });
        (id(parcel), Some(row.to_string()))
    });
    let numbers = [
        (1, 'a', "", "standing", ""),
        (2, 'b', "", "ended", &*stands),
        (3, 'c', "", "ended", ""),
        (9, 'a', &*its_own, "standing", ""),
    ];
    let numbers = numbers.map(|(lot, parcel, now, status, now_at)| {
        let row = json!({
            "born_in": TOWN, "place_id": id(parcel), "pnu": now, "status": status, "now_at": now_at,
        });
        (pnu(lot), Some(row.to_string()))
    });
    [
        (PARCEL_ID, kept(ids.into())),
        (PARCEL_NUMBER, kept(numbers.into())),
    ]
}

/// The lists of an edition, by their datasets.
fn lists() -> anyhow::Result<BTreeMap<String, List>> {
    let units = [says('a', r#"[{"dong":"가"}]"#), says('c', "[]")];
    let prices = [
        says('a', r#"{"register_pk":null,"units":[2]}"#),
        (
            key('a') + "7-1",
            Some(r#"{"register_pk":"7-1","units":[1]}"#.to_owned()),
        ),
        (key('b') + "7-1", Some("{}".to_owned())),
    ];
    let complex = json!({ "document": COMPLEX_1, "summary": LINE }).to_string();
    let auctions = kept(vec![says('a', "{}")]);
    let complexes = kept(vec![("c1".to_owned(), Some(complex))]);
    let mut datasets = vec![
        (PARCEL, parcels()),
        (PARCEL_DAILY, vec![("court_auction", auctions)]),
        (UNIT, vec![("units", kept(units.into()))]),
        (UNIT_PRICE, vec![("unit_prices", kept(prices.into()))]),
        (COMPLEX, vec![(COMPLEX, complexes)]),
    ];
    datasets.extend(names().map(|(name, fact)| (name, vec![(name, fact)])));
    let lists = datasets.into_iter().map(|(dataset, facts)| {
        let facts = facts.into_iter();
        let facts = facts.map(|(name, fact)| (name.to_owned(), fact)).collect();
        anyhow::Ok((dataset.to_owned(), List::new(Vec::new(), facts)?))
    });
    lists.collect()
}

/// What comes of asking a service that answers so for the rows of `lists`.
async fn told(
    answers: BTreeMap<String, String>,
    lists: &BTreeMap<String, List>,
    unasked: &[&str],
) -> anyhow::Result<Asked> {
    ask(&Answers::of(answers), "state", lists, unasked).await
}

/// Why that is refused.
async fn refused(
    answers: BTreeMap<String, String>,
    lists: &BTreeMap<String, List>,
) -> anyhow::Result<String> {
    let refused = told(answers, lists, &[]).await.err();
    Ok(format!(
        "{:#}",
        refused.context("it was taken for the same")?
    ))
}

fn of(parcel: char) -> String {
    format!("/v1/parcels/{}", id(parcel))
}

/// The answer of a parcel: its place and its `sections`.
fn answer(place: &Value, instead_of: Option<&Value>, sections: &str) -> String {
    let [place_id, status, pnu, numbers, lon, lat] =
        ["place_id", "status", "pnu", "numbers", "lon", "lat"].map(|field| &place[field]);
    let instead_of = instead_of.map(|ended| {
        let [place_id, pnu] = ["place_id", "pnu"].map(|field| &ended[field]);
        format!(r#""instead_of":{{"place_id":{place_id},"pnu":{pnu},"until":null}},"#)
    });
    format!(
        r#"{{"place_id":{place_id},"status":{status},"pnu":{pnu},"address":{{"lot":"1"}},"numbers":{numbers},"lon":{lon},"lat":{lat},"complex":null,{}"as_of_region":"99","sections":{sections}}}"#,
        instead_of.unwrap_or_default()
    )
}

/// What the data API answers to each path.
fn answers() -> BTreeMap<String, String> {
    let sections = format!(
        r#"{{"court_auction":{{"state":"withheld"}},"energy":{{"state":"given","value":{ENERGY}}},"land_register":{{"state":"given","source":"토지대장","value":{REGISTER}}},"ownership":{{"state":"none"}}}}"#
    );
    let [a, b, c] = places();
    let stands = answer(&a, None, &sections);
    let there_now = answer(&a, Some(&b), &sections);
    let ended = answer(&c, None, "{}");
    let given = |value: &str| format!(r#"{{"state":"given","value":{value}}}"#);
    BTreeMap::from([
        (of('a'), stands.clone()),
        (of('b'), there_now.clone()),
        (of('c'), ended.clone()),
        (of('d'), stands.clone()),
        (number(1), stands.clone()),
        (number(2), there_now),
        (number(3), ended),
        (number(9), stands),
        (of('a') + "/units", given(r#"[{"dong":"가"}]"#)),
        (
            of('a') + "/unit-prices?register_pk=",
            given(r#"[{"register_pk":null,"units":[2]}]"#),
        ),
        (
            of('a') + "/unit-prices?register_pk=7-1",
            given(r#"[{"register_pk":"7-1","units":[1]}]"#),
        ),
        (
            "/v1/complexes".to_owned(),
            format!(r#"{{"complexes":[{{"name":"다른단지"}},{LINE}]}}"#),
        ),
        ("/v1/complexes/c1".to_owned(), COMPLEX_1.to_owned()),
    ])
}

/// How many rows of each section.
fn counts<const N: usize>(counts: [(&str, u64); N]) -> BTreeMap<String, u64> {
    counts
        .map(|(section, count)| (section.to_owned(), count))
        .into()
}

#[tokio::test]
async fn every_row_kept_is_asked_for_as_a_customer_asks() -> anyhow::Result<()> {
    let expected = Asked {
        told: counts([
            ("complex", 1),
            ("parcel-id", 4),
            ("parcel-number", 4),
            ("parcel/energy", 1),
            ("parcel/land_register", 1),
            ("parcel/ownership", 1),
            ("parcel/place", 4),
            ("unit-price/unit_prices", 2),
            ("unit/units", 1),
        ]),
        // What is closed, and what a parcel had before it ended.
        untold: counts([
            ("parcel-daily/court_auction", 1),
            ("parcel/energy", 1),
            ("unit-price/unit_prices", 1),
            ("unit/units", 1),
        ]),
        parcels: ['a', 'b', 'c', 'd', 'e'].map(id).into(),
    };
    assert_eq!(told(answers(), &lists()?, &[]).await?, expected);
    Ok(())
}

/// The answer to a path that is not as it should be; none where the service says that there is no such thing.
type Wrong = (String, Option<String>);

/// The right answer to `path`, but for this.
fn but(path: &str, old: &str, new: &str) -> Wrong {
    let body = &answers()[path];
    assert_eq!(body.matches(old).count(), 1, "{old} in {path}");
    (path.to_owned(), Some(body.replace(old, new)))
}

/// The answer that another path has.
fn as_of(path: &str, other: &str) -> Wrong {
    (path.to_owned(), Some(answers()[other].clone()))
}

fn number(lot: u32) -> String {
    format!("/v1/parcels/{}", pnu(lot))
}

/// What is said of a parcel's row.
fn row(section: &str, parcel: char, what: &str) -> String {
    format!("{section} of {}: {what}", id(parcel))
}

/// Each of these answers is found out, and so said.
async fn found<const N: usize>(faults: [(Wrong, String); N]) -> anyhow::Result<()> {
    for ((path, body), why) in faults {
        let mut said = answers();
        match body {
            Some(body) => said.insert(path, body),
            None => said.remove(&path),
        };
        let refused = refused(said, &lists()?).await;
        let refused = refused.with_context(|| why.clone())?;
        assert!(refused.contains(&why), "{why}: {refused}");
        let number = &pnu(1)[..15];
        assert!(!refused.contains(number), "it says a number: {refused}");
    }
    Ok(())
}

#[tokio::test]
async fn a_section_told_otherwise_than_it_was_given_is_named() -> anyhow::Result<()> {
    let energy = format!(r#"{{"state":"given","value":{ENERGY}}}"#);
    let from_other = energy.replace("value", "source\":\"다른 원천\",\"value");
    let none = r#"{"state":"none"}"#;
    let owned = [none, r#"{"state":"given","value":[]}"#];
    let owned = owned.map(|what| format!(r#""ownership":{what}"#));
    let a = &*of('a');
    found([
        (but(a, "2.50", "2.75"), row("parcel/energy", 'a', ".kwh[1]")),
        (
            but(a, "2.50", "2.5"),
            row("parcel/energy", 'a', "it is written otherwise"),
        ),
        (
            but(a, "[1,2.50]", r#"[1,2.50],"gas":3"#),
            row("parcel/energy", 'a', ".gas"),
        ),
        (
            but(a, &energy, none),
            row("parcel/energy", 'a', "it is told as none"),
        ),
        (
            but(a, r#""energy":"#, r#""gas":"#),
            row("parcel/energy", 'a', "it is not told"),
        ),
        (
            but(a, &energy, &from_other),
            row("parcel/energy", 'a', ".source"),
        ),
        (
            but(a, r#""source":"토지대장","#, ""),
            row("parcel/land_register", 'a', ".source"),
        ),
        (
            but(a, &owned[0], &owned[1]),
            row("parcel/ownership", 'a', "it is told still"),
        ),
        (as_of(a, &of('c')), row("parcel/energy", 'a', ".place_id")),
    ])
    .await
}

#[tokio::test]
async fn a_parcel_told_otherwise_than_it_was_given_is_named() -> anyhow::Result<()> {
    let [a, b, c, d] = &['a', 'b', 'c', 'd'].map(of);
    let own = format!(r#""pnu":"{}","address""#, pnu(1));
    found([
        (
            but(a, r#""lon":1.5"#, r#""lon":1.75"#),
            row("parcel/place", 'a', ".lon"),
        ),
        (
            but(a, r#""from":"2024-01-02""#, r#""from":null"#),
            row("parcel/place", 'a', ".numbers[0].from"),
        ),
        (but(b, &pnu(2), &pnu(8)), row("parcel/place", 'b', ".pnu")),
        (
            but(b, &id('a'), &id('c')),
            row("parcel/place", 'b', ".now_at"),
        ),
        (as_of(b, a), row("parcel/place", 'b', ".now_at")),
        (
            (c.clone(), None),
            row("parcel/place", 'c', "it is not found"),
        ),
        (
            but(c, "ended", "standing"),
            row("parcel/place", 'c', ".status"),
        ),
        // Where the names lead.
        ((d.clone(), None), row("parcel-id", 'd', "it is not found")),
        (as_of(d, c), row("parcel-id", 'd', ".place_id")),
        (
            (number(3), None),
            row("parcel-number", 'c', "it is not found"),
        ),
        (as_of(&number(9), c), row("parcel-number", 'a', ".place_id")),
        (
            but(&number(9), &own, r#""pnu":"","address""#),
            row("parcel-number", 'a', ".pnu"),
        ),
        (as_of(&number(2), c), row("parcel-number", 'b', ".now_at")),
    ])
    .await
}

#[tokio::test]
async fn what_is_asked_for_alone_and_told_otherwise_is_named() -> anyhow::Result<()> {
    let (units, complex) = (of('a') + "/units", "/v1/complexes/c1");
    let prices = of('a') + "/unit-prices?register_pk=7-1";
    found([
        (
            (units.clone(), None),
            row("unit/units", 'a', "it is not found"),
        ),
        (but(&units, "가", "나"), row("unit/units", 'a', "[0].dong")),
        (
            but(&units, r#""가"}"#, r#""가"},{"dong":"나"}"#),
            row("unit/units", 'a', "[1]"),
        ),
        (
            but(&prices, "[1]", "[3]"),
            row("unit-price/unit_prices", 'a', "[0].units[0]"),
        ),
        (
            (complex.to_owned(), None),
            "complex of c1: it is not found".to_owned(),
        ),
        (
            but(complex, "완료", "조성중"),
            "complex of c1: .stage".to_owned(),
        ),
        (
            but("/v1/complexes", "가상단지", "그단지"),
            "complex of c1: it is not listed so".to_owned(),
        ),
    ])
    .await
}

#[tokio::test]
async fn of_a_parcel_that_is_no_more_nothing_or_another_is_told() -> anyhow::Result<()> {
    let mut said = answers();
    // The one it was merged into.
    said.insert(of('e'), said[&of('c')].clone());
    told(said.clone(), &lists()?, &[]).await?;

    let e = place('e', &[pnu(5)], true, None);
    said.insert(of('e'), answer(&e, None, "{}"));
    let refused = refused(said, &lists()?).await?;
    let why = format!("parcel/place of {}: it is told still", id('e'));
    assert!(refused.contains(&why), "{refused}");
    Ok(())
}

/// The ids of twelve parcels, and a list that keeps a row of each.
fn twelve(says: Option<&str>) -> anyhow::Result<(Vec<String>, BTreeMap<String, List>)> {
    let ids = (0..12).map(|at| format!("{at:08}-0000-5000-8000-000000000000"));
    let ids: Vec<String> = ids.collect();
    let row = |id: &String| (TOWN.to_owned() + id, says.map(str::to_owned));
    let fact = kept(ids.iter().map(row).collect());
    let list = List::new(Vec::new(), BTreeMap::from([("energy".to_owned(), fact)]))?;
    Ok((ids, BTreeMap::from([(PARCEL.to_owned(), list)])))
}

/// A fault in what all rows share is one of each of them.
#[tokio::test]
async fn ten_of_many_are_named() -> anyhow::Result<()> {
    let (ids, lists) = twelve(Some(ENERGY))?;
    let said = ids.iter().map(|id| {
        let mut place = place('a', &[pnu(1)], false, None);
        place["place_id"] = id.as_str().into();
        (format!("/v1/parcels/{id}"), answer(&place, None, "{}"))
    });
    let refused = refused(said.collect(), &lists).await?;
    assert!(refused.starts_with("12 rows "), "{refused}");
    assert_eq!(refused.matches("parcel/energy of").count(), 10, "{refused}");
    Ok(())
}

/// A service that knows of no parcel, and how many questions waited for it at once.
#[derive(Default)]
struct Slow {
    waiting: AtomicUsize,
    most: AtomicUsize,
}

impl Service for Slow {
    fn opens(&self, _: &str) -> impl Future<Output = anyhow::Result<bool>> + Send {
        ready(Ok(true))
    }

    async fn ask(&self, _: &str, _: &str) -> anyhow::Result<Option<Bytes>> {
        let waiting = self.waiting.fetch_add(1, Ordering::Relaxed) + 1;
        self.most.fetch_max(waiting, Ordering::Relaxed);
        sleep(Duration::from_millis(2)).await;
        self.waiting.fetch_sub(1, Ordering::Relaxed);
        Ok(None)
    }
}

/// Customers ask the same service meanwhile.
#[tokio::test]
async fn few_questions_wait_at_once() -> anyhow::Result<()> {
    let (_, no_more) = twelve(None)?;
    let service = Slow::default();
    let asked = ask(&service, "state", &no_more, &[]).await?;
    assert_eq!(asked.told, counts([("parcel/energy", 12)]));
    assert_eq!(service.most.load(Ordering::Relaxed), AT_ONCE);
    Ok(())
}

#[tokio::test]
async fn a_dataset_nobody_can_ask_for_is_known_by_name() -> anyhow::Result<()> {
    let land = |rows| -> anyhow::Result<_> {
        let list = List::new(Vec::new(), BTreeMap::from([("land".to_owned(), rows)]))?;
        let mut lists = lists()?;
        lists.insert("land".to_owned(), list);
        Ok(lists)
    };
    let rows = kept(vec![("1".to_owned(), Some("{}".to_owned()))]);
    // Files that are handed on whole have no rows.
    let mut whole = rows.clone();
    whole.samples.clear();
    for (rows, why) in [
        (rows, "nobody can be asked for land"),
        (whole, "no row of land"),
    ] {
        let lists = land(rows)?;
        let refused = refused(answers(), &lists).await?;
        assert!(refused.contains(why), "{refused}");
        let asked = told(answers(), &lists, &["land"]).await?;
        assert_eq!(asked.told.get("land"), None);
    }
    // Nothing was built of it, or no place has it.
    let mut none = kept(Vec::new());
    none.samples.clear();
    told(answers(), &land(none)?, &[]).await?;
    Ok(())
}
