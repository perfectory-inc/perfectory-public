//! A few parcels in two editions: what is told of them, and what keeps the second out of service.

use std::collections::BTreeMap;
use std::future::ready;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use anyhow::{anyhow, Context as _};
use arrow_array::{ArrayRef, RecordBatch, StringArray};
use serde_json::json;

use super::{Became, Checked, DATASETS, STANDING};
use crate::customer::Asked;
use crate::datasets::{PARCEL, PARCEL_ID, PARCEL_NUMBER};
use crate::shape::{
    files_of, texts, DatasetEdition, Next, Pointer, DOCUMENT, EDITION_KEY, KEY, PLACE,
};
use crate::shelf::{Answers, Shelf};
use crate::write::{Release, Switched, Writer};

/// What the files of an edition say, and how many parcels stand in the registry.
#[derive(Clone, Default)]
struct Edition {
    /// The document of each parcel, by its key.
    parcels: BTreeMap<String, String>,
    /// Of each number `born_in`, `place_id`, `pnu`, `status` and `now_at`.
    numbers: BTreeMap<String, [String; 5]>,
    /// Of each id `born_in` and `place_id`.
    ids: BTreeMap<String, [String; 2]>,
    standing: BTreeMap<String, u64>,
}

/// The code of a 동 in a 시도.
fn town(sido: &str, town: u32) -> String {
    format!("{sido}999{town:05}")
}

/// The number of a lot of the 동 `town(sido, dong)`.
fn pnu(sido: &str, dong: u32, lot: u32) -> String {
    format!("{}1{lot:04}0000", town(sido, dong))
}

fn id(parcel: char) -> String {
    format!("{parcel}0000000-0000-5000-8000-000000000000")
}

/// The key of a parcel born in the first 동 of a 시도.
fn key(sido: &str, parcel: char) -> String {
    town(sido, 1) + &id(parcel)
}

impl Edition {
    /// With a parcel born in the first 동 of `sido`. The first of `numbers` is its own, today or, where another stands
    /// where it `ended`, at the last; it had the others before. A number given twice stays the first one's.
    fn with(mut self, parcel: char, sido: &str, numbers: &[String], ended: Option<char>) -> Self {
        let now_at = ended.map(id);
        let status = if ended.is_some() { "ended" } else { STANDING };
        let place = json!({ "pnu": numbers[0], "status": status, "now_at": now_at });
        let document = json!({ "sections": { PLACE: place } });
        self.parcels.insert(key(sido, parcel), document.to_string());
        for number in numbers {
            let own = if *number == numbers[0] {
                ""
            } else {
                &numbers[0]
            };
            let says = [
                town(sido, 1),
                id(parcel),
                own.to_owned(),
                status.to_owned(),
                now_at.clone().unwrap_or_default(),
            ];
            self.numbers.entry(number.clone()).or_insert(says);
        }
        self.ids.insert(id(parcel), [town(sido, 1), String::new()]);
        if ended.is_none() {
            let sido = numbers[0][..2].to_owned();
            *self.standing.entry(sido).or_default() += 1;
        }
        self
    }

    /// With an id that was merged into the parcel `into` of the first 동 of `sido`.
    fn merged(mut self, merged: char, sido: &str, into: char) -> Self {
        self.ids.insert(id(merged), [town(sido, 1), id(into)]);
        self
    }
}

fn first() -> Edition {
    Edition::default()
        .with('a', "99", &[pnu("99", 1, 1)], None)
        // Its 동 took another code.
        .with('b', "99", &[pnu("99", 2, 2), pnu("99", 1, 2)], None)
        .with('c', "99", &[pnu("99", 1, 3)], Some('a'))
        // Its one number is another's now, so that its id alone leads to it.
        .with('d', "99", &[pnu("99", 1, 1)], Some('a'))
        .with('e', "98", &[pnu("98", 1, 1)], None)
        .merged('f', "99", 'b')
}

/// The next registry: the first parcel has ended where the second stands, and the one of the other 시도 took another
/// number.
fn second() -> Edition {
    Edition::default()
        .with('a', "99", &[pnu("99", 1, 1)], Some('b'))
        .with('b', "99", &[pnu("99", 2, 2), pnu("99", 1, 2)], None)
        .with('c', "99", &[pnu("99", 1, 3)], Some('b'))
        .with('d', "99", &[pnu("99", 1, 1)], Some('b'))
        .with('e', "98", &[pnu("98", 1, 5), pnu("98", 1, 1)], None)
        .merged('f', "99", 'b')
}

/// Puts the files that say what an edition says, and tells their lists.
async fn files(shelf: &Shelf, said: &Edition) -> anyhow::Result<BTreeMap<String, DatasetEdition>> {
    fn column<'a>(texts: impl Iterator<Item = &'a String>) -> ArrayRef {
        Arc::new(StringArray::from_iter_values(texts))
    }
    let parcels = vec![
        (KEY, column(said.parcels.keys())),
        (DOCUMENT, column(said.parcels.values())),
    ];
    let mut numbers = vec![(KEY, column(said.numbers.keys()))];
    let names = ["born_in", "place_id", "pnu", "status", "now_at"];
    for (at, name) in names.into_iter().enumerate() {
        numbers.push((name, column(said.numbers.values().map(|says| &says[at]))));
    }
    let mut ids = vec![(KEY, column(said.ids.keys()))];
    for (at, name) in ["born_in", "place_id"].into_iter().enumerate() {
        ids.push((name, column(said.ids.values().map(|says| &says[at]))));
    }
    let mut datasets = BTreeMap::new();
    for (dataset, columns) in [
        (PARCEL, parcels),
        (PARCEL_NUMBER, numbers),
        (PARCEL_ID, ids),
    ] {
        let rows = RecordBatch::try_from_iter(columns)?;
        let keys: Vec<&str> = texts(&rows, KEY)?.iter().flatten().collect();
        let files = files_of(&keys, 10).into_iter();
        let files: Vec<RecordBatch> = files.map(|at| rows.slice(at.start, at.len())).collect();
        let list = shelf.dataset(dataset, &files).await?;
        datasets.insert(dataset.to_owned(), DatasetEdition { list });
    }
    Ok(datasets)
}

/// Writes what an edition says beside the one in service, to be read as `edition`.
async fn build(shelf: &Shelf, edition: &str, said: &Edition) -> anyhow::Result<()> {
    let datasets = files(shelf, said).await?;
    let mut pointer = shelf.pointer().await?;
    pointer.next = Some(Next {
        edition: edition.to_owned(),
        datasets,
    });
    point(shelf, &pointer).await
}

async fn point(shelf: &Shelf, pointer: &Pointer) -> anyhow::Result<()> {
    let pointer = serde_json::to_vec(pointer)?;
    shelf.put(EDITION_KEY.to_owned(), pointer).await;
    Ok(())
}

const fn release(edition: &str) -> Release<'_> {
    Release {
        edition,
        table: "gold.registry",
        snapshot: 1,
        datasets: &DATASETS,
        unasked: &[],
        rehearsal: false,
    }
}

/// Asks for `edition` to come into service, where the registry has the parcels `said`.
async fn switch(shelf: &Arc<Shelf>, edition: &str, said: &Edition) -> anyhow::Result<Switched> {
    let standing = ready(Ok(said.standing.clone()));
    Writer::new(Arc::clone(shelf), "0a1b")
        .switch(&release(edition), standing, &Answers::default())
        .await
}

/// A bucket with the first edition in service.
async fn served() -> anyhow::Result<Arc<Shelf>> {
    let shelf = Arc::default();
    build(&shelf, "1", &first()).await?;
    let told = switch(&shelf, "1", &first()).await?;
    let numbers = [
        ("98".to_owned(), [(Became::Added, 1)].into()),
        ("99".to_owned(), [(Became::Added, 4)].into()),
    ];
    let first = Checked {
        parcels: 5,
        numbers: numbers.into(),
    };
    assert_eq!(told, Switched::Now(first, Asked::default()));
    Ok(shelf)
}

#[tokio::test]
async fn what_became_of_the_numbers_is_told() -> anyhow::Result<()> {
    let shelf = served().await?;
    build(&shelf, "2", &second()).await?;
    let told = switch(&shelf, "2", &second()).await?;
    let here = [
        (Became::Ended, 1),
        // The parcel that stands where theirs ended is another.
        (Became::Changed, 1),
        (Became::Same, 2),
    ];
    let numbers = [
        (
            "98".to_owned(),
            [(Became::Added, 1), (Became::Changed, 1)].into(),
        ),
        ("99".to_owned(), here.into()),
    ];
    let second = Checked {
        parcels: 5,
        numbers: numbers.into(),
    };
    assert_eq!(told, Switched::Now(second, Asked::default()));
    Ok(())
}

/// Leaves a parcel's document as the first edition has it.
fn as_before(said: &mut Edition, key: String) {
    let before = first().parcels[&key].clone();
    said.parcels.insert(key, before);
}

#[tokio::test]
async fn an_edition_that_is_not_of_one_set_of_parcels_stays_out() -> anyhow::Result<()> {
    type Fault = fn(&mut Edition);
    let faults: [(&str, Fault); 12] = [
        ("2 numbers lead to a parcel without a document", |said| {
            said.parcels.remove(&key("99", 'b'));
            said.ids.remove(&id('b'));
        }),
        (
            "the 4 parcels of 99 with a document are not the 5 with an id",
            |said| {
                said.ids.insert(id('0'), [town("99", 1), String::new()]);
            },
        ),
        (
            "the 4 parcels of 99 with a document are not the 3 with an id",
            |said| {
                said.ids.remove(&id('d'));
            },
        ),
        (
            "the 4 parcels of 99 with a document are not the 4 with an id",
            |said| {
                said.ids.remove(&id('d'));
                said.ids.insert(id('0'), [town("99", 1), String::new()]);
            },
        ),
        (
            "1 numbers that lead to a parcel in service lead nowhere",
            |said| {
                said.numbers.remove(&pnu("99", 1, 3));
            },
        ),
        // The one number of its 동.
        (
            "1 numbers that lead to a parcel in service lead nowhere",
            |said| {
                said.numbers.remove(&pnu("99", 2, 2));
                said.standing.remove("99");
            },
        ),
        // The documents as they were: another number, another state, another parcel in the place.
        (
            "2 numbers say something else than the document of their parcel",
            |said| {
                as_before(said, key("98", 'e'));
            },
        ),
        (
            "1 numbers say something else than the document of their parcel",
            |said| {
                as_before(said, key("99", 'a'));
            },
        ),
        (
            "1 numbers say something else than the document of their parcel",
            |said| {
                as_before(said, key("99", 'c'));
            },
        ),
        (
            "2 parcels stand in 98, and 1 of its numbers are of one",
            |said| {
                said.standing.insert("98".to_owned(), 2);
            },
        ),
        (
            "1 parcels stand in 97, and 0 of its numbers are of one",
            |said| {
                said.standing.insert("97".to_owned(), 1);
            },
        ),
        (
            "0 parcels stand in 98, and 1 of its numbers are of one",
            |said| {
                said.standing.remove("98");
            },
        ),
    ];
    for (why, fault) in faults {
        let shelf = served().await?;
        let mut said = second();
        fault(&mut said);
        build(&shelf, "2", &said).await?;
        let before = shelf.pointer().await?;
        let refused = switch(&shelf, "2", &said).await.err();
        let refused = refused.with_context(|| format!("it came into service: {why}"))?;
        let refused = format!("{refused:#}");
        assert!(refused.contains(why), "{why}: {refused}");
        assert!(!refused.contains("; "), "nothing else is wrong: {refused}");
        assert_eq!(shelf.pointer().await?, before, "{why}");
    }
    Ok(())
}

/// Some 시도 are looked at before the others are written, and are held then as they will be with them.
#[tokio::test]
async fn a_rehearsal_asks_for_no_region_of_which_nothing_is_there() -> anyhow::Result<()> {
    let shelf: Arc<Shelf> = Arc::default();
    let writer = Writer::new(Arc::clone(&shelf), "0a1b");
    let look = async |said: &Edition, rehearsal: bool| {
        let release = Release {
            rehearsal,
            ..release("1")
        };
        let standing = ready(Ok(said.standing.clone()));
        let service = Answers::default();
        writer.switch(&release, standing, &service).await
    };
    let refused = async |said: &Edition, rehearsal: bool| -> anyhow::Result<String> {
        let refused = look(said, rehearsal).await.err();
        Ok(refused.context("it was found right")?.to_string())
    };
    let mut said = Edition::default()
        .with('a', "99", &[pnu("99", 1, 1)], None)
        // Its 시도 took another code.
        .with('b', "99", &[pnu("98", 1, 1)], None);
    said.standing.insert("97".to_owned(), 1);
    build(&shelf, "1", &said).await?;
    let found = look(&said, true).await?;
    assert!(
        matches!(&found, Switched::Rehearsed(found, _) if found.parcels == 2),
        "{found:?}"
    );
    let why = "1 parcels stand in 97, and 0 of its numbers are of one";
    let alone = refused(&said, false).await?;
    assert!(alone.ends_with(why), "{alone}");

    let mut more = said.clone();
    more.standing.insert("98".to_owned(), 2);
    let why = "2 parcels stand in 98, and 1 of its numbers are of one";
    let fewer = refused(&more, true).await?;
    assert!(fewer.ends_with(why), "{fewer}");
    said.numbers.clear();
    build(&shelf, "1", &said).await?;
    let why = "1 parcels stand in 99, and 0 of its numbers are of one";
    let none = refused(&said, true).await?;
    assert!(none.ends_with(why), "{none}");
    Ok(())
}

/// To read what a nation's files hold takes minutes and money, so it waits for the service that is to tell it.
#[tokio::test]
async fn nothing_is_compared_before_the_service_has_opened_it() -> anyhow::Result<()> {
    let shelf = Arc::default();
    build(&shelf, "1", &first()).await?;
    let writer = Writer::new(Arc::clone(&shelf), "0a1b");
    let service = Answers::default();
    service.shut.store(true, Ordering::Relaxed);
    let uncounted = || ready(Err(anyhow!("the registry was counted")));
    let early = writer.switch(&release("1"), uncounted(), &service).await?;
    let why = "the service has not opened edition 1";
    assert_eq!(early, Switched::Waits(why.to_owned()));

    switch(&shelf, "1", &first()).await?;
    shelf.read_since().await;
    service.shut.store(false, Ordering::Relaxed);
    let again = writer.switch(&release("1"), uncounted(), &service).await?;
    assert_eq!(again, Switched::Already(Asked::default()));
    let read = shelf.read_since().await;
    assert!(!read.iter().any(|key| key.contains("/files/")), "{read:?}");
    Ok(())
}

/// Lanes go on while a nation's files are read: here one loses a number of the edition to come, there one gives the
/// edition in service another.
#[tokio::test]
async fn what_was_written_since_it_was_read_is_read_too() -> anyhow::Result<()> {
    for in_service in [false, true] {
        let shelf = served().await?;
        build(&shelf, "2", &second()).await?;
        let there = Arc::clone(&shelf);
        let late = async move {
            let (mut before, mut coming) = (first(), second());
            if in_service {
                let way = before.numbers[&pnu("99", 1, 1)].clone();
                before.numbers.insert(pnu("99", 1, 9), way);
                let mut pointer = there.pointer().await?;
                pointer.edition.datasets = files(&there, &before).await?;
                return point(&there, &pointer).await;
            }
            coming.numbers.remove(&pnu("99", 1, 3));
            build(&there, "2", &coming).await
        };
        *shelf.rival.lock().await = Some(Box::pin(late));

        let refused = switch(&shelf, "2", &second()).await.err();
        let refused = refused.with_context(|| format!("it came into service: {in_service}"))?;
        let why = "1 numbers that lead to a parcel in service lead nowhere";
        assert!(refused.to_string().contains(why), "{refused:#}");
        assert_eq!(shelf.pointer().await?.editions(), ("1", Some("2")));
    }
    Ok(())
}
