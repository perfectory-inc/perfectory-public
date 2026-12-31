use std::collections::{BTreeMap, VecDeque};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use arrow_array::cast::AsArray as _;
use arrow_array::RecordBatch;
use bytes::Bytes;
use futures_util::future::try_join_all;
use parquet::arrow::ArrowWriter;
use parquet::file::properties::{EnabledStatistics, WriterProperties};
use serde_json::{json, Map};
use tokio::sync::Mutex;
use tokio::time::Instant;

use super::{Files, Keys, Served, Store};
use crate::shape::{file_key, file_of, list_key, FileLine, List, Name, EDITION_KEY};
use crate::synthetic::{document, lands, rows, RUN};

const LAND: &str = "land";
const UNIT: &str = "unit";

/// The bucket, in memory: what lies there, and every read it was asked for.
#[derive(Default)]
struct Shelf {
    objects: Mutex<BTreeMap<String, Bytes>>,
    reads: Mutex<Vec<(String, Option<Range<u64>>)>>,
    /// How the next reads go wrong, first to last.
    trouble: Mutex<VecDeque<Trouble>>,
}

enum Trouble {
    NoAnswer,
    Refusal,
}

impl Store for Arc<Shelf> {
    async fn read(&self, key: &str, range: Option<Range<u64>>) -> anyhow::Result<Bytes> {
        self.reads
            .lock()
            .await
            .push((key.to_owned(), range.clone()));
        let trouble = self.trouble.lock().await.pop_front();
        match trouble {
            Some(Trouble::NoAnswer) => std::future::pending().await,
            Some(Trouble::Refusal) => anyhow::bail!("refused"),
            None => {}
        }
        let object = self
            .objects
            .lock()
            .await
            .get(key)
            .cloned()
            .context("no such object")?;
        Ok(match range {
            Some(range) => object.slice(usize::try_from(range.start)?..usize::try_from(range.end)?),
            None => object,
        })
    }
}

impl Shelf {
    async fn put(&self, key: String, bytes: impl Into<Bytes>) {
        self.objects.lock().await.insert(key, bytes.into());
    }

    /// Writes a dataset's files, one for each batch, and their list. Its name in an edition.
    async fn dataset(&self, dataset: &str, files: &[RecordBatch]) -> anyhow::Result<Name> {
        let mut lines = Vec::new();
        for rows in files {
            let (bytes, line) = file_of(rows, 16, RUN)?;
            self.put(file_key(dataset, &line.name), bytes).await;
            lines.push(line);
        }
        self.list(dataset, lines).await
    }

    async fn list(&self, dataset: &str, lines: Vec<FileLine>) -> anyhow::Result<Name> {
        let list = serde_json::to_vec(&List::new(lines, BTreeMap::new())?)?;
        let name = Name::of(&list, RUN);
        self.put(list_key(dataset, &name), list).await;
        Ok(name)
    }

    /// Puts an edition in service.
    async fn publish(&self, edition: &str, lists: &[(&str, &Name)]) {
        let datasets: Map<_, _> = lists
            .iter()
            .map(|(dataset, list)| ((*dataset).to_owned(), json!({ "list": list })))
            .collect();
        let pointer = json!({ "schema_version": 1, "edition": edition, "datasets": datasets });
        self.put(EDITION_KEY.to_owned(), pointer.to_string()).await;
    }

    /// The objects read since the last asking, in order.
    async fn read_since(&self) -> Vec<String> {
        self.reads
            .lock()
            .await
            .drain(..)
            .map(|(key, _)| key)
            .collect()
    }
}

/// A shelf that serves these files of lands, and its reader with the edition open.
async fn served(files: &[RecordBatch]) -> anyhow::Result<(Arc<Shelf>, Files<Arc<Shelf>>, Served)> {
    let shelf = Arc::new(Shelf::default());
    let list = shelf.dataset(LAND, files).await?;
    shelf.publish("first", &[(LAND, &list)]).await;
    let reader = Files::new(Arc::clone(&shelf), &[LAND], 1 << 20);
    let edition = reader
        .edition_after(None)
        .await?
        .context("the first look opens an edition")?;
    shelf.read_since().await;
    Ok((shelf, reader, edition))
}

/// The documents of the rows, in their order.
fn documents(rows: &[RecordBatch]) -> anyhow::Result<Vec<String>> {
    let mut documents = Vec::new();
    for batch in rows {
        let column = batch.column_by_name("document").context("no document")?;
        documents.extend(
            column
                .as_string::<i32>()
                .iter()
                .flatten()
                .map(str::to_owned),
        );
    }
    Ok(documents)
}

/// What the lands' documents say.
fn documents_of(lands: &[String]) -> Vec<String> {
    lands.iter().map(|land| document(land)).collect()
}

fn one(land: &str) -> Vec<Keys> {
    vec![Keys::One(land.to_owned())]
}

#[tokio::test]
async fn a_land_takes_two_reads_the_first_time_and_one_after() -> anyhow::Result<()> {
    let lands = lands(1, 1_000);
    let (shelf, files, edition) = served(&[rows(&lands)?]).await?;

    for (at, reads) in [(500, 2), (501, 1), (900, 1), (0, 1), (999, 1)] {
        let found = files
            .rows(&edition, LAND, one(&lands[at]), &["document"])
            .await?;
        assert_eq!(documents(&found)?, documents_of(&lands[at..=at]));
        assert_eq!(shelf.read_since().await.len(), reads, "land {at}");
    }
    Ok(())
}

#[tokio::test]
async fn a_small_file_is_read_once() -> anyhow::Result<()> {
    let lands = lands(1, 100);
    let (shelf, files, edition) = served(&[rows(&lands)?]).await?;

    for (at, reads) in [(50, 1), (51, 0)] {
        let found = files
            .rows(&edition, LAND, one(&lands[at]), &["document"])
            .await?;
        assert_eq!(documents(&found)?, documents_of(&lands[at..=at]));
        assert_eq!(shelf.read_since().await.len(), reads, "land {at}");
    }
    Ok(())
}

#[tokio::test]
async fn a_land_that_is_not_there_costs_no_block() -> anyhow::Result<()> {
    let (first, third) = (lands(1, 1_000), lands(3, 1_000));
    let (shelf, files, edition) = served(&[rows(&first)?, rows(&third)?]).await?;

    let after = format!("{}0", first[500]);
    for (why, land, reads) in [
        ("in a file not read before", after.as_str(), 1),
        ("in a file whose keys are kept", after.as_str(), 0),
        ("between two files", "9999900002-0", 0),
        ("before the first", "0", 0),
        ("after the last", "99999000030", 0),
    ] {
        let found = files.rows(&edition, LAND, one(land), &["document"]).await?;
        assert!(documents(&found)?.is_empty(), "{why}");
        assert_eq!(shelf.read_since().await.len(), reads, "{why}");
    }
    Ok(())
}

#[tokio::test]
async fn every_land_is_found_wherever_its_block_ends() -> anyhow::Result<()> {
    let lands = lands(1, 530);
    let (_, files, edition) = served(&[rows(&lands[..300])?, rows(&lands[300..])?]).await?;

    for land in &lands {
        let found = files.rows(&edition, LAND, one(land), &["document"]).await?;
        assert_eq!(documents(&found)?, [document(land)]);
    }
    Ok(())
}

#[tokio::test]
async fn a_town_is_read_in_order_across_its_files_and_from_no_other() -> anyhow::Result<()> {
    let (first, town, third) = (lands(1, 1_000), lands(2, 700), lands(3, 1_000));
    let parts = [
        rows(&first)?,
        rows(&town[..300])?,
        rows(&town[300..600])?,
        rows(&town[600..])?,
        rows(&third)?,
    ];
    let (shelf, files, edition) = served(&parts).await?;

    let found = files
        .rows(
            &edition,
            LAND,
            vec![Keys::Under("9999900002".to_owned())],
            &["document"],
        )
        .await?;
    assert_eq!(documents(&found)?, documents_of(&town));

    let own: Vec<String> = edition.list(LAND)?.files()[1..4]
        .iter()
        .map(|line| file_key(LAND, &line.name))
        .collect();
    assert!(shelf
        .read_since()
        .await
        .iter()
        .all(|read| own.contains(read)));
    Ok(())
}

#[tokio::test]
async fn a_part_of_a_town_is_read_as_far_as_it_goes() -> anyhow::Result<()> {
    let town = lands(2, 700);
    let (_, files, edition) = served(&[rows(&town[..300])?, rows(&town[300..])?]).await?;

    for prefix in [
        "9999900002-0",
        "9999900002-7f",
        "9999900002-ff",
        "9999900002",
    ] {
        let wanted: Vec<String> = town
            .iter()
            .filter(|land| land.starts_with(prefix))
            .cloned()
            .collect();
        let found = files
            .rows(
                &edition,
                LAND,
                vec![Keys::Under(prefix.to_owned())],
                &["document"],
            )
            .await?;
        assert_eq!(documents(&found)?, documents_of(&wanted), "{prefix}");
    }
    Ok(())
}

#[tokio::test]
async fn many_lands_are_answered_once_each_and_in_order() -> anyhow::Result<()> {
    let (first, second) = (lands(1, 1_000), lands(2, 1_000));
    let (_, files, edition) = served(&[rows(&first)?, rows(&second)?]).await?;

    let wanted = [
        &second[10],
        &first[999],
        &first[3],
        &first[4],
        &second[10],
        &first[600],
    ];
    let keys = wanted
        .into_iter()
        .map(|land| Keys::One(land.clone()))
        .collect();
    let found = files.rows(&edition, LAND, keys, &["document"]).await?;

    let in_order =
        [&first[3], &first[4], &first[600], &first[999], &second[10]].map(|land| document(land));
    assert_eq!(documents(&found)?, in_order);
    Ok(())
}

#[tokio::test]
async fn blocks_that_lie_near_each_other_are_one_read() -> anyhow::Result<()> {
    let lands = lands(1, 1_000);
    let (shelf, files, edition) = served(&[rows(&lands)?]).await?;
    files
        .rows(&edition, LAND, one(&lands[0]), &["document"])
        .await?;
    shelf.read_since().await;

    for (second, reads) in [(540, 1), (999, 2)] {
        let keys = vec![
            Keys::One(lands[500].clone()),
            Keys::One(lands[second].clone()),
        ];
        let found = files.rows(&edition, LAND, keys, &["document"]).await?;
        assert_eq!(
            documents(&found)?,
            [document(&lands[500]), document(&lands[second])]
        );
        assert_eq!(shelf.read_since().await.len(), reads, "with land {second}");
    }
    Ok(())
}

#[tokio::test]
async fn a_whole_dataset_is_read_in_order() -> anyhow::Result<()> {
    let lands = lands(1, 700);
    let (_, files, edition) = served(&[rows(&lands[..400])?, rows(&lands[400..])?]).await?;

    let found = files
        .rows(&edition, LAND, vec![Keys::All], &["document"])
        .await?;
    assert_eq!(documents(&found)?, documents_of(&lands));
    Ok(())
}

#[tokio::test]
async fn an_answer_has_the_columns_asked_for_and_no_other() -> anyhow::Result<()> {
    let lands = lands(1, 100);
    let (_, files, edition) = served(&[rows(&lands)?]).await?;

    let found = files
        .rows(&edition, LAND, one(&lands[7]), &["number"])
        .await?;
    assert_eq!(found.iter().map(RecordBatch::num_rows).sum::<usize>(), 1);
    assert!(found
        .iter()
        .all(|batch| batch.num_columns() == 1 && batch.column_by_name("number").is_some()));

    let found = files
        .rows(&edition, LAND, one(&lands[7]), &["key", "number"])
        .await?;
    let keys: Vec<&str> = found
        .iter()
        .flat_map(|batch| batch["key"].as_string::<i32>().iter().flatten())
        .collect();
    assert_eq!(keys, [lands[7].as_str()]);

    assert!(files
        .rows(&edition, LAND, one(&lands[7]), &["number", "price"])
        .await
        .is_err());
    assert!(files
        .rows(&edition, UNIT, one(&lands[7]), &["number"])
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn an_answer_ends_on_the_edition_it_began_with() -> anyhow::Result<()> {
    let lands = lands(1, 1_000);
    let (shelf, files, before) = served(&[rows(&lands)?]).await?;

    // The next edition has one land fewer, so every row of the file has moved.
    let list = shelf.dataset(LAND, &[rows(&lands[1..])?]).await?;
    shelf.publish("second", &[(LAND, &list)]).await;
    let after = files
        .edition_after(Some(&before))
        .await?
        .context("a new edition")?;
    assert_eq!(
        (
            before.edition.edition.as_str(),
            after.edition.edition.as_str()
        ),
        ("first", "second")
    );

    for (edition, count) in [(&before, 1_000), (&after, 999), (&before, 1_000)] {
        let found = files
            .rows(edition, LAND, vec![Keys::All], &["document"])
            .await?;
        assert_eq!(documents(&found)?.len(), count);
        let first = files
            .rows(edition, LAND, one(&lands[0]), &["document"])
            .await?;
        assert_eq!(documents(&first)?.len(), count - 999);
    }
    Ok(())
}

#[tokio::test]
async fn a_look_opens_only_what_changed() -> anyhow::Result<()> {
    let shelf = Arc::new(Shelf::default());
    let land = shelf.dataset(LAND, &[rows(&lands(1, 20))?]).await?;
    let unit = shelf.dataset(UNIT, &[rows(&lands(1, 30))?]).await?;
    shelf
        .publish("first", &[(LAND, &land), (UNIT, &unit)])
        .await;
    let files = Files::new(Arc::clone(&shelf), &[LAND, UNIT], 1 << 20);
    let first = files.edition_after(None).await?.context("the first look")?;
    shelf.read_since().await;

    assert!(files.edition_after(Some(&first)).await?.is_none());
    assert_eq!(shelf.read_since().await, [EDITION_KEY]);

    let changed = shelf.dataset(UNIT, &[rows(&lands(1, 31))?]).await?;
    shelf
        .publish("first", &[(LAND, &land), (UNIT, &changed)])
        .await;
    let second = files
        .edition_after(Some(&first))
        .await?
        .context("a dataset changed")?;
    assert_eq!(
        shelf.read_since().await,
        [EDITION_KEY.to_owned(), list_key(UNIT, &changed)]
    );
    assert_eq!(second.list(LAND)?, first.list(LAND)?);
    assert_ne!(second.list(UNIT)?, first.list(UNIT)?);
    Ok(())
}

#[tokio::test]
async fn an_edition_that_cannot_be_opened_whole_changes_nothing() -> anyhow::Result<()> {
    let lands = lands(1, 100);
    let (shelf, files, held) = served(&[rows(&lands)?]).await?;
    let list = held.edition.datasets[LAND].list.clone();

    shelf
        .publish("its list is missing", &[(LAND, &Name::of(b"", RUN))])
        .await;
    assert!(files.edition_after(Some(&held)).await.is_err());
    shelf
        .publish("it names no list of a dataset we answer", &[(UNIT, &list)])
        .await;
    assert!(files.edition_after(Some(&held)).await.is_err());
    let newer =
        json!({ "schema_version": 2, "edition": "newer", "datasets": { LAND: { "list": list } } });
    shelf.put(EDITION_KEY.to_owned(), newer.to_string()).await;
    assert!(files.edition_after(Some(&held)).await.is_err());
    shelf.put(EDITION_KEY.to_owned(), "{").await;
    assert!(files.edition_after(Some(&held)).await.is_err());

    let found = files
        .rows(&held, LAND, one(&lands[5]), &["document"])
        .await?;
    assert_eq!(documents(&found)?, [document(&lands[5])]);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn many_who_ask_a_new_file_at_once_share_its_first_read() -> anyhow::Result<()> {
    let lands = lands(1, 1_000);
    let (shelf, files, edition) = served(&[rows(&lands)?]).await?;

    let reader = Arc::new((files, edition));
    let askers = lands[..50].iter().map(|land| {
        let (reader, land) = (Arc::clone(&reader), land.clone());
        tokio::spawn(async move {
            let (files, edition) = &*reader;
            files.rows(edition, LAND, one(&land), &["document"]).await
        })
    });
    for (land, found) in lands.iter().zip(try_join_all(askers).await?) {
        assert_eq!(documents(&found?)?, [document(land)]);
    }

    assert_eq!(shelf.read_since().await.len(), 1 + 50);
    Ok(())
}

#[tokio::test]
async fn a_file_whose_keys_have_no_index_is_refused() -> anyhow::Result<()> {
    let rows = rows(&lands(1, 100))?;
    for statistics in [EnabledStatistics::None, EnabledStatistics::Chunk] {
        let mut bytes = Vec::new();
        let settings = WriterProperties::builder()
            .set_statistics_enabled(statistics)
            .build();
        let mut writer = ArrowWriter::try_new(&mut bytes, rows.schema(), Some(settings))?;
        writer.write(&rows)?;
        writer.close()?;
        let (_, mut line) = file_of(&rows, 16, RUN)?;
        line.name = Name::of(&bytes, RUN);
        line.bytes = u64::try_from(bytes.len())?;
        line.tail_bytes = line.bytes;

        let (shelf, files, _) = served(&[]).await?;
        shelf.put(file_key(LAND, &line.name), bytes).await;
        let land = line.first_key.clone();
        let list = shelf.list(LAND, vec![line]).await?;
        shelf.publish("second", &[(LAND, &list)]).await;
        let edition = files.edition_after(None).await?.context("a new edition")?;

        assert!(files
            .rows(&edition, LAND, one(&land), &["document"])
            .await
            .is_err());
    }
    Ok(())
}

#[tokio::test]
async fn a_read_that_is_late_is_asked_again() -> anyhow::Result<()> {
    let lands = lands(1, 1_000);
    let (shelf, files, edition) = served(&[rows(&lands)?]).await?;
    files
        .rows(&edition, LAND, one(&lands[0]), &["document"])
        .await?;

    shelf
        .trouble
        .lock()
        .await
        .extend([Trouble::NoAnswer, Trouble::NoAnswer]);
    let found = files
        .rows(&edition, LAND, one(&lands[5]), &["document"])
        .await?;
    assert_eq!(documents(&found)?, [document(&lands[5])]);
    Ok(())
}

#[tokio::test]
async fn a_read_that_is_refused_is_asked_again_and_not_for_ever() -> anyhow::Result<()> {
    let lands = lands(1, 1_000);
    let (shelf, files, edition) = served(&[rows(&lands)?]).await?;
    files
        .rows(&edition, LAND, one(&lands[0]), &["document"])
        .await?;
    shelf.read_since().await;

    shelf
        .trouble
        .lock()
        .await
        .extend([Trouble::Refusal, Trouble::Refusal]);
    let found = files
        .rows(&edition, LAND, one(&lands[5]), &["document"])
        .await?;
    assert_eq!(documents(&found)?, [document(&lands[5])]);
    assert_eq!(shelf.read_since().await.len(), 3);

    shelf.trouble.lock().await.extend([
        Trouble::Refusal,
        Trouble::Refusal,
        Trouble::Refusal,
        Trouble::Refusal,
    ]);
    assert!(files
        .rows(&edition, LAND, one(&lands[5]), &["document"])
        .await
        .is_err());
    assert_eq!(shelf.read_since().await.len(), 3);
    Ok(())
}

#[tokio::test]
async fn an_object_no_edition_names_is_read_as_patiently() -> anyhow::Result<()> {
    let (shelf, reader, _) = served(&[rows(&lands(1, 3))?]).await?;
    shelf.put("serving/closed.json".to_owned(), "closed").await;
    shelf.trouble.lock().await.push_back(Trouble::Refusal);

    assert_eq!(reader.whole("serving/closed.json").await?, "closed");
    assert!(reader.whole("serving/none.json").await.is_err());
    Ok(())
}

#[tokio::test]
async fn a_read_nobody_answers_ends_in_an_error_before_the_caller_gives_up() -> anyhow::Result<()> {
    let lands = lands(1, 1_000);
    let (shelf, files, edition) = served(&[rows(&lands)?]).await?;

    shelf
        .trouble
        .lock()
        .await
        .extend((0..10).map(|_| Trouble::NoAnswer));
    let asked = Instant::now();
    assert!(files
        .rows(&edition, LAND, one(&lands[5]), &["document"])
        .await
        .is_err());
    assert!(
        asked.elapsed() < Duration::from_millis(1_500),
        "{:?}",
        asked.elapsed()
    );
    Ok(())
}
