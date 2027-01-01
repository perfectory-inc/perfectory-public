//! Of the edition to come: a run is told of it while customers are still told of the one in service, and it comes into
//! service once that is what lanes gave.

use std::collections::BTreeMap;
use std::future::ready;
use std::sync::Arc;

use anyhow::{bail, ensure, Context as _, Result};
use arrow_array::{ArrayRef, BooleanArray, RecordBatch, StringArray};
use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, Request, StatusCode};
use axum::Router;
use bytes::Bytes;
use foundation_serving_files::customer::Service;
use foundation_serving_files::read::{Files, Keys};
use foundation_serving_files::shape::{
    file_key, file_of, list_key, texts, Built, DatasetEdition, FileLine, List, Name, Pointer,
    Section, DOCUMENT, KEY, PLACE,
};
use foundation_serving_files::shelf::Shelf as Lanes;
use foundation_serving_files::write::{Cut, Part, Release, Switched, Writer};
use serde_json::{json, Value};
use tempfile::TempDir;
use tower::ServiceExt as _;

use super::{
    ask, edition, get, key, names, service, BORN_IN, ENDED, FORMER_PNU, GONE, LAND, MERGED, PNU,
};
use crate::routes::router;
use crate::serving::shelf::{dataset, edge, empty, Dataset, Shelf, CLOSED_KEY};
use crate::serving::{
    Keeper, COMPLEX, COMPLEX_EDGE, DATASETS, FACILITY, FACTORY_REGION, HIGHWAY_ACCESS, OTHER_CODE,
    PARCEL, PARCEL_DAILY, PARCEL_ID, PARCEL_NUMBER, REGION, REGION_MOVE, STORE, UNIT, UNIT_PRICE,
};

/// The answer to `path` of the edition in this `state`, and the edition it says it is of.
async fn in_state(app: &Router, path: &str, state: &str) -> Result<(StatusCode, HeaderMap, Bytes)> {
    let request = Request::get(path).header("Foundation-Parcel-Edition-Next", state);
    let answer = app.clone().oneshot(request.body(Body::empty())?).await?;
    let (parts, body) = answer.into_parts();
    Ok((parts.status, parts.headers, to_bytes(body, 1 << 20).await?))
}

/// What [`LAND`] is said to be used as, and the edition that says it; none while that edition is not open.
async fn used_as(app: &Router, state: &str) -> Result<Option<(String, String)>> {
    let (status, headers, answer) = in_state(app, &format!("/v1/parcels/{LAND}"), state).await?;
    if status == StatusCode::SERVICE_UNAVAILABLE {
        ensure!(headers.contains_key(header::RETRY_AFTER), "ask again later");
        return Ok(None);
    }
    let answer: Value = serde_json::from_slice(&answer)?;
    let category = &answer["sections"]["land_register"]["value"]["land_category"];
    let category = category.as_str().context("no category")?.to_owned();
    let edition = headers["Foundation-Parcel-Edition"].to_str()?;
    Ok(Some((category, edition.to_owned())))
}

fn said(category: &str, edition: &str) -> (String, String) {
    (category.to_owned(), edition.to_owned())
}

/// The state of the edition to come.
async fn coming(shelf: &Shelf) -> Result<String> {
    let pointer = shelf.lanes.pointer().await?;
    Ok(pointer.coming().context("none is being built")?.state())
}

#[tokio::test]
async fn a_run_is_told_of_the_edition_to_come_and_customers_of_the_one_in_service() -> Result<()> {
    let (shelf, keeper, app) = service().await?;
    let before = shelf.lanes.pointer().await?.edition.state();
    shelf.build("second", edition("전", "2026-12-31")?).await?;
    let state = coming(&shelf).await?;
    shelf.asked().await;
    keeper.look().await;
    let pointers = shelf.asked().await;
    assert_eq!(pointers.len(), 2, "nobody asks for it yet: {pointers:?}");

    assert_eq!(used_as(&app, &state).await?, None);
    keeper.look().await;
    assert_eq!(used_as(&app, &state).await?, Some(said("전", "second")));
    let of_before = Some(said("대", "first"));
    assert_eq!(used_as(&app, &before).await?, of_before, "it has its state");
    let (_, headers, answer) = ask(&app, LAND, None).await?;
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");
    let register = &answer["sections"]["land_register"]["value"];
    assert_eq!(register["land_category"], "대");

    // It comes into service as it is, and nothing of it is read again.
    shelf
        .publish("second", edition("전", "2026-12-31")?)
        .await?;
    shelf.asked().await;
    keeper.look().await;
    let pointers = shelf.asked().await;
    assert_eq!(pointers.len(), 2, "{pointers:?}");
    let (_, headers, _) = ask(&app, LAND, None).await?;
    assert_eq!(headers["Foundation-Parcel-Edition"], "second");
    assert_eq!(used_as(&app, &state).await?, Some(said("전", "second")));
    let gone = used_as(&app, &before).await?;
    assert_eq!(gone, None, "no other is told of in its place");
    Ok(())
}

#[tokio::test]
async fn an_edition_that_lanes_went_on_with_is_another() -> Result<()> {
    let (shelf, keeper, app) = service().await?;
    shelf.build("second", edition("전", "2026-12-31")?).await?;
    let first = coming(&shelf).await?;
    used_as(&app, &first).await?;
    keeper.look().await;
    assert_eq!(used_as(&app, &first).await?, Some(said("전", "second")));

    shelf.build("second", edition("답", "2026-12-31")?).await?;
    let then = coming(&shelf).await?;
    keeper.look().await;
    for state in [&first, &then] {
        assert_eq!(used_as(&app, state).await?, None);
    }
    keeper.look().await;
    assert_eq!(used_as(&app, &then).await?, Some(said("답", "second")));
    Ok(())
}

#[tokio::test]
async fn an_edition_to_come_that_cannot_be_read_leaves_the_one_in_service() -> Result<()> {
    let (shelf, keeper, app) = service().await?;
    shelf.build("second", edition("전", "2026-12-31")?).await?;
    let next = shelf.lanes.pointer().await?.coming().context("none")?;
    let list = list_key(PARCEL, &next.datasets[PARCEL].list);
    let taken = shelf.take(&list).await.context("it was there")?;
    used_as(&app, &next.state()).await?;
    keeper.look().await;
    assert_eq!(used_as(&app, &next.state()).await?, None);
    let (_, headers, _) = ask(&app, LAND, None).await?;
    assert_eq!(headers["Foundation-Parcel-Edition"], "first");

    shelf.put(&list, taken).await;
    keeper.look().await;
    let told = used_as(&app, &next.state()).await?;
    assert_eq!(told, Some(said("전", "second")));
    Ok(())
}

#[tokio::test]
async fn the_first_edition_can_be_asked_for_before_any_is_in_service() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    shelf.close(&json!({})).await;
    shelf.build("first", edition("대", "2026-12-30")?).await?;
    // What is of no edition's parcels is in service before any edition.
    let before = |pointer: &mut Pointer| {
        if let Some(next) = &pointer.next {
            pointer.edition.datasets.clone_from(&next.datasets);
        }
    };
    shelf.point(before).await?;
    let (keeper, serving) = Keeper::new(bucket, CLOSED_KEY.to_owned());
    let app = router(serving, Router::new(), names());
    let state = coming(&shelf).await?;

    used_as(&app, &state).await?;
    keeper.look().await;
    assert_eq!(used_as(&app, &state).await?, Some(said("대", "first")));
    let (status, _, _) = ask(&app, LAND, None).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

/// Whoever comes to ask for an edition before its time is told no more than a customer.
#[tokio::test]
async fn what_is_closed_is_closed_in_the_edition_to_come_too() -> Result<()> {
    let (shelf, keeper, app) = service().await?;
    shelf.build("second", edition("전", "2026-12-31")?).await?;
    let state = coming(&shelf).await?;
    used_as(&app, &state).await?;
    let all = json!({ "whole": true, "places": [], "cases": {} });
    for (closed, told) in [(json!({}), "given"), (json!({ "deals": all }), "withheld")] {
        shelf.close(&closed).await;
        keeper.look().await;
        assert_eq!(used_as(&app, &state).await?, Some(said("전", "second")));
        let (_, _, answer) = in_state(&app, &format!("/v1/parcels/{PNU}"), &state).await?;
        let answer: Value = serde_json::from_slice(&answer)?;
        assert_eq!(answer["sections"]["deals"]["state"], told);
    }
    Ok(())
}

/// The first edition has no day's file, for the parcels are written first.
#[tokio::test]
async fn a_dataset_that_is_not_there_yet_keeps_no_other_back() -> Result<()> {
    let (shelf, keeper, app) = service().await?;
    let leave_out = |pointer: &mut Pointer| {
        let datasets = &mut pointer.edition.datasets;
        datasets.retain(|name, _| ![PARCEL_DAILY, UNIT].contains(&name.as_str()));
    };
    shelf.point(leave_out).await?;
    keeper.look().await;

    let (status, _, answer) = ask(&app, LAND, None).await?;
    assert_eq!(status, StatusCode::OK);
    let sections = answer["sections"].as_object().context("sections")?;
    assert_eq!(sections.keys().collect::<Vec<_>>(), ["land_register"]);
    let (status, _, answer) = get(&app, "/v1/edition", None).await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(answer["sections"]["deals"], Value::Null);
    assert_ne!(answer["sections"]["land_register"], Value::Null);
    // That it has none would be said of a parcel nobody has looked at.
    let (status, _, _) = get(&app, &format!("/v1/parcels/{LAND}/units"), None).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

const REGISTRY: &str = "gold.registry";

/// A run of every lane, of the registry at `snapshot`, which is the edition's name too.
struct Run {
    folder: TempDir,
    writer: Writer<Arc<Lanes>>,
    snapshot: i64,
}

/// What a section says of some parcels, by their keys, and whether its other source says it.
type Given<'a> = (&'a str, bool, &'a [(String, String)]);

impl Run {
    fn new(shelf: &Shelf, snapshot: i64) -> Result<Self> {
        Ok(Self {
            folder: TempDir::new()?,
            writer: Writer::new(Arc::clone(&shelf.lanes), format!("run{snapshot}")),
            snapshot,
        })
    }

    fn part(&self, section: &str, whole: bool, (bytes, line): (Bytes, FileLine)) -> Result<Part> {
        let rows = self.folder.path().join(line.name.to_string());
        std::fs::write(&rows, bytes)?;
        let built = Built {
            as_of: BTreeMap::from([("원천".to_owned(), "2026-12".to_owned())]),
            tables: BTreeMap::from([(REGISTRY.to_owned(), self.snapshot)]),
            // No run is of the code of the one before.
            version: self.snapshot.to_string(),
            closed_revision: 0,
            places: 0,
            counts: BTreeMap::new(),
        };
        Ok(Part {
            section: section.to_owned(),
            whole,
            rows,
            built,
        })
    }

    /// Gives these sections of parcels' documents, of every parcel or of those that changed alone.
    async fn documents(&self, dataset: &str, whole: bool, given: &[Given<'_>]) -> Result<()> {
        let (mut sections, mut parts) = (BTreeMap::new(), Vec::new());
        for (section, other, rows) in given {
            let of = |at: fn(&(String, String)) -> &String| -> ArrayRef {
                Arc::new(StringArray::from_iter_values(rows.iter().map(at)))
            };
            let other: ArrayRef = Arc::new(BooleanArray::from(vec![*other; rows.len()]));
            let columns = vec![
                (KEY, of(|row| &row.0)),
                ("value", of(|row| &row.1)),
                ("other_source", other),
            ];
            let rows = file_of(&RecordBatch::try_from_iter(columns)?, 16, "lane")?;
            parts.push(self.part(section, whole, rows)?);
            sections.insert((*section).to_owned(), source());
        }
        let edition = self.snapshot.to_string();
        let held = self.writer.held(&edition, dataset).await?;
        self.writer.documents(&held, "99", &sections, parts).await?;
        Ok(())
    }

    /// Gives rows that are no documents, in the order of their first column.
    async fn rows(&self, dataset: &str, columns: &[&str], rows: &[&[&str]]) -> Result<()> {
        let of = |at: usize| -> ArrayRef {
            Arc::new(StringArray::from_iter_values(
                rows.iter().map(|row| row[at]),
            ))
        };
        let columns = columns.iter().enumerate();
        let columns = columns.map(|(at, column)| (*column, of(at)));
        let rows = file_of(&RecordBatch::try_from_iter(columns)?, 16, "lane")?;
        self.put(dataset, rows).await
    }

    async fn put(&self, dataset: &str, rows: (Bytes, FileLine)) -> Result<()> {
        let edition = self.snapshot.to_string();
        let held = self.writer.held(&edition, dataset).await?;
        // A town's numbers lie in files of their own.
        let cut = Cut {
            group: if dataset == PARCEL_NUMBER { 10 } else { 0 },
            rows_a_block: 16,
        };
        let part = self.part(dataset, true, rows)?;
        self.writer.rows(&held, "", cut, &source(), part).await?;
        Ok(())
    }

    /// Puts the run's edition in service if `service` tells of it what was given.
    async fn switch(&self, service: &Asked) -> Result<Switched> {
        let release = Release {
            edition: &self.snapshot.to_string(),
            table: REGISTRY,
            snapshot: self.snapshot,
            datasets: &[PARCEL, PARCEL_ID, PARCEL_NUMBER],
            unasked: IN_MEMORY,
            rehearsal: false,
        };
        let standing = ready(Ok(BTreeMap::from([("99".to_owned(), 2)])));
        self.writer.switch(&release, standing, service).await
    }
}

/// What the code says of every section here.
fn source() -> Section {
    Section {
        sources: vec!["원천".to_owned()],
        other_sources: vec!["다른 원천".to_owned()],
        every_parcel: false,
    }
}

/// The service as a run asks it. Its keeper looks by himself in time, and here when he is waited for.
struct Asked {
    app: Router,
    keeper: Keeper,
}

impl Service for Asked {
    async fn opens(&self, state: &str) -> Result<bool> {
        for _ in 0..2 {
            let (status, _, _) = in_state(&self.app, "/v1/edition", state).await?;
            if status == StatusCode::OK {
                return Ok(true);
            }
            self.keeper.look().await;
        }
        Ok(false)
    }

    async fn ask(&self, path: &str, state: &str) -> Result<Option<Bytes>> {
        match in_state(&self.app, path, state).await? {
            (StatusCode::OK, _, body) => Ok(Some(body)),
            (StatusCode::NOT_FOUND, _, _) => Ok(None),
            (status, _, _) => bail!("{status}"),
        }
    }
}

/// Another parcel that stands, and the number of each that [`PNU`] is not of.
const OTHER: &str = "00000000-0000-5000-8000-000000000005";
const NUMBERS: [&str; 3] = [
    "9999910100100120004",
    "9999910100100120005",
    "9999910100100120006",
];

/// A parcel as its lane gives it: the numbers it has had, its own first.
fn place(place_id: &str, status: &str, numbers: &[&str], now_at: Option<&str>) -> (String, String) {
    let history = numbers.iter().enumerate().map(|(at, pnu)| {
        let from = (at == 0).then_some("2024-01-02");
        let until = from.is_none().then_some("2024-01-02");
        json!({ "pnu": pnu, "from": from, "until": until })
    });
    let says = json!({
        "place_id": place_id, "status": status, "pnu": numbers[0],
        "numbers": history.collect::<Vec<_>>(), "lon": 1.5, "lat": 1.5, "now_at": now_at,
    });
    (key(place_id), says.to_string())
}

fn says(place_id: &str, text: &str) -> (String, String) {
    (key(place_id), text.to_owned())
}

/// What lies in memory, of which no single row can be asked for.
const IN_MEMORY: &[&str] = &[
    REGION,
    REGION_MOVE,
    OTHER_CODE,
    COMPLEX_EDGE,
    FACILITY,
    HIGHWAY_ACCESS,
    STORE,
    FACTORY_REGION,
];

/// What lanes say of everything but the parcels themselves, which is the same in every edition here.
async fn all_else(run: &Run) -> Result<()> {
    let deals = [says(LAND, r#"{"total":1}"#)];
    let units = [says(LAND, r#"[{"dong":"가"}]"#)];
    let prices = [
        says(LAND, r#"{"register_pk":null,"units":[1]}"#),
        (
            key(LAND) + "7-1",
            r#"{"register_pk":"7-1","units":[2]}"#.to_owned(),
        ),
    ];
    run.documents(PARCEL_DAILY, true, &[("deals", false, &deals)])
        .await?;
    run.documents(UNIT, true, &[("units", false, &units)])
        .await?;
    run.documents(UNIT_PRICE, true, &[("unit_prices", false, &prices)])
        .await?;
    let ids = [
        [LAND, ""],
        [ENDED, ""],
        [GONE, ""],
        [MERGED, LAND],
        [OTHER, ""],
    ];
    let ids = ids.map(|[id, now]| [id, BORN_IN, now]);
    let ids: Vec<&[&str]> = ids.iter().map(|row| &row[..]).collect();
    run.rows(PARCEL_ID, &[KEY, "born_in", "place_id"], &ids)
        .await?;
    let numbers = [
        [PNU, LAND, "", "standing", ""],
        [NUMBERS[0], ENDED, "", "ended", LAND],
        [NUMBERS[1], GONE, "", "ended", ""],
        [NUMBERS[2], OTHER, "", "standing", ""],
        [FORMER_PNU, LAND, PNU, "standing", ""],
    ];
    let numbers =
        numbers.map(|[pnu, id, now, status, now_at]| [pnu, BORN_IN, id, now, status, now_at]);
    let numbers: Vec<&[&str]> = numbers.iter().map(|row| &row[..]).collect();
    let columns = [KEY, "born_in", "place_id", "pnu", "status", "now_at"];
    run.rows(PARCEL_NUMBER, &columns, &numbers).await?;
    let (line, whole) = (
        r#"{"name":"가상단지"}"#,
        r#"{"name":"가상단지","stage":"완료"}"#,
    );
    run.rows(
        COMPLEX,
        &[KEY, "summary", "document"],
        &[&["c1", line, whole]],
    )
    .await?;
    let region = json!({ "key": BORN_IN, "name": "다상동", "full_name": "가상도 나상시 다상동", "lat": 0.5, "lon": 0.5 });
    let small = [
        dataset(REGION, &[region])?,
        dataset(
            OTHER_CODE,
            &[json!({ "key": "9999930100", "code": BORN_IN })],
        )?,
        dataset(
            COMPLEX_EDGE,
            &[edge("c1", "가상단지", [1.0, 1.0, 1.0, 2.0])],
        )?,
    ];
    let given = small.each_ref().map(|dataset| dataset.name);
    let others = empty()?
        .into_iter()
        .filter(|dataset| IN_MEMORY.contains(&dataset.name) && !given.contains(&dataset.name));
    for Dataset { name, files, .. } in others.chain(small) {
        for (line, bytes) in files {
            run.put(name, (bytes, line)).await?;
        }
    }
    Ok(())
}

/// Names the list of the parcels' documents in the edition to come.
async fn name(shelf: &Shelf, list: Name) -> Result<()> {
    let change = |pointer: &mut Pointer| {
        if let Some(next) = &mut pointer.next {
            let list = DatasetEdition { list };
            next.datasets.insert(PARCEL.to_owned(), list);
        }
    };
    shelf.point(change).await
}

/// Puts documents in the edition to come that say `new` where lanes gave `old`. The list they take the place of.
async fn written_wrong(shelf: &Shelf, old: &str, new: &str) -> Result<Name> {
    let coming = shelf.lanes.pointer().await?.coming().context("none")?;
    let right = coming.datasets[PARCEL].list.clone();
    let files = Files::new(Arc::clone(&shelf.lanes), DATASETS, 1 << 20);
    let served = files.open_edition(coming, &[]).await?;
    let wanted = vec![Keys::All];
    let rows = files
        .rows(&served, PARCEL, wanted, &[KEY, DOCUMENT])
        .await?;
    let [rows] = &rows[..] else {
        bail!("more than one file");
    };
    let changed = texts(rows, DOCUMENT)?.iter().flatten();
    let changed = changed.map(|text| text.replace(old, new));
    let changed: ArrayRef = Arc::new(StringArray::from_iter_values(changed));
    let keys = rows.column_by_name(KEY).context("no keys")?;
    let wrong = RecordBatch::try_from_iter([(DOCUMENT, changed), (KEY, Arc::clone(keys))])?;
    let (bytes, line) = file_of(&wrong, 16, "wrong")?;
    shelf.put(&file_key(PARCEL, &line.name), bytes).await;
    let list = List::new(vec![line], served.list(PARCEL)?.facts().clone())?;
    let list = serde_json::to_vec(&list)?;
    let wrong = Name::of(&list, "wrong");
    shelf.put(&list_key(PARCEL, &wrong), list).await;
    name(shelf, wrong).await?;
    Ok(right)
}

/// The whole way: what lanes give, their files, this service's answers, and the comparison of the last with the first.
#[tokio::test]
async fn an_edition_comes_into_service_when_this_service_tells_what_lanes_gave() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    shelf.close(&json!({})).await;
    let (keeper, serving) = Keeper::new(bucket, CLOSED_KEY.to_owned());
    let app = router(serving, Router::new(), names());
    let service = Asked {
        app: app.clone(),
        keeper,
    };
    let first = Run::new(&shelf, 7)?;
    let places = [
        place(LAND, "standing", &[PNU, FORMER_PNU], None),
        place(ENDED, "ended", &[NUMBERS[0]], Some(LAND)),
        place(GONE, "ended", &[NUMBERS[1]], None),
        place(OTHER, "standing", &[NUMBERS[2]], None),
    ];
    let energy = [says(LAND, r#"{"kwh":[1,2.50]}"#)];
    let registers = [LAND, OTHER].map(|id| says(id, r#"{"land_category":"대"}"#));
    let whole: [Given<'_>; 3] = [
        (PLACE, false, &places),
        ("energy", true, &energy),
        ("land_register", false, &registers),
    ];
    first.documents(PARCEL, true, &whole).await?;
    all_else(&first).await?;

    let right = written_wrong(&shelf, "대", "전").await?;
    let refused = first.switch(&service).await.err();
    let refused = refused.context("it was not refused")?.to_string();
    let why = format!("parcel/land_register of {LAND}: .land_category");
    assert!(refused.contains(&why), "{refused}");
    name(&shelf, right).await?;
    let switched = first.switch(&service).await?;
    let Switched::Now(_, asked) = switched else {
        bail!("{switched:?}");
    };
    let told = [
        ("complex", 1),
        ("parcel-daily/deals", 1),
        ("parcel-id", 5),
        ("parcel-number", 5),
        ("parcel/energy", 1),
        ("parcel/land_register", 2),
        ("parcel/place", 4),
        ("unit-price/unit_prices", 2),
        ("unit/units", 1),
    ];
    let told = told.map(|(section, rows)| (section.to_owned(), rows));
    assert_eq!((asked.told, asked.untold), (told.into(), BTreeMap::new()));
    service.keeper.look().await;
    let (_, headers, _) = ask(&app, LAND, None).await?;
    assert_eq!(headers["Foundation-Parcel-Edition"], "7");

    // The next code says a register in other words. What has not changed since stays in those of the code before it.
    let second = Run::new(&shelf, 8)?;
    let register = [says(OTHER, r#"{"category":"답"}"#)];
    let changed: [Given<'_>; 3] = [
        (PLACE, false, &places[3..]),
        ("energy", true, &energy),
        ("land_register", false, &register),
    ];
    second.documents(PARCEL, false, &changed).await?;
    all_else(&second).await?;
    let switched = second.switch(&service).await?;
    ensure!(matches!(switched, Switched::Now(..)), "{switched:?}");
    service.keeper.look().await;
    for (place_id, says) in [
        (LAND, json!({ "land_category": "대" })),
        (OTHER, json!({ "category": "답" })),
    ] {
        let (_, headers, answer) = ask(&app, place_id, None).await?;
        assert_eq!(headers["Foundation-Parcel-Edition"], "8");
        assert_eq!(answer["sections"]["land_register"]["value"], says);
    }
    Ok(())
}
