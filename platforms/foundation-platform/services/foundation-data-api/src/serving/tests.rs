use std::sync::atomic::Ordering;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use foundation_serving_files::read::{Keys, Store as _};
use foundation_serving_files::shape::{list_key, EDITION_KEY};
use serde_json::json;

use super::shelf::{dataset, edge, Shelf, CLOSED_KEY};
use super::{Keeper, Serving, COMPLEX_EDGE, DATASETS, OTHER_CODE, PARCEL, PARCEL_DAILY, REGION};

/// The keeper of a service on this edition, and the service, which has looked once.
async fn served(shelf: &Shelf, bucket: super::Bucket, document: &str) -> Result<(Keeper, Serving)> {
    shelf.close(&json!({})).await;
    shelf.publish("first", vec![parcel(document)?]).await?;
    let (keeper, serving) = Keeper::new(bucket, CLOSED_KEY.to_owned());
    keeper.look().await;
    Ok((keeper, serving))
}

fn parcel(document: &str) -> Result<super::shelf::Dataset> {
    dataset(
        PARCEL,
        &[json!({ "key": "9999910100a", "document": document })],
    )
}

async fn document(reading: &super::Reading) -> Result<Option<String>> {
    reading.text(PARCEL, "9999910100a", "document").await
}

#[tokio::test]
async fn the_bucket_gives_an_object_whole_or_a_part_of_it() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    shelf.put("serving/a.json", "0123456789").await;

    assert_eq!(bucket.read("serving/a.json", None).await?, "0123456789");
    assert_eq!(bucket.read("serving/a.json", Some(2..5)).await?, "234");
    assert!(bucket.read("serving/none", None).await.is_err());
    Ok(())
}

#[tokio::test]
async fn the_bucket_asks_once_for_its_reader_asks_again() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    shelf.refusing.store(true, Ordering::Relaxed);
    for range in [None, Some(0..4)] {
        assert!(bucket.read("serving/busy", range).await.is_err());
        assert_eq!(shelf.asked().await, ["serving/busy"]);
    }
    Ok(())
}

#[tokio::test]
async fn an_edition_is_opened_in_more_time_than_a_question_has() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    shelf.late.store(1_100, Ordering::Relaxed);
    let (_keeper, serving) = served(&shelf, bucket, "one").await?;
    let reading = serving.reading().context("it is open")?;
    assert!(document(&reading).await.is_err(), "the customer's own read");
    Ok(())
}

#[tokio::test]
async fn nothing_is_answered_until_the_edition_and_the_closed_list_are_both_read() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    let (keeper, serving) = Keeper::new(bucket, CLOSED_KEY.to_owned());
    keeper.look().await;
    assert!(serving.reading().is_none(), "there is nothing yet");

    shelf.publish("first", vec![parcel("one")?]).await?;
    keeper.look().await;
    assert!(
        serving.reading().is_none(),
        "what is closed would be shown while the list is not there"
    );

    shelf.close(&json!({})).await;
    keeper.look().await;
    let reading = serving.reading().context("both are there")?;
    assert_eq!(document(&reading).await?.as_deref(), Some("one"));
    Ok(())
}

#[tokio::test]
async fn a_request_ends_on_the_edition_it_began_with() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    let (keeper, serving) = served(&shelf, bucket, "one").await?;
    let began = serving.reading().context("the first edition")?;

    shelf.publish("second", vec![parcel("two")?]).await?;
    keeper.look().await;
    let after = serving.reading().context("the second edition")?;

    assert_eq!((began.edition(), after.edition()), ("first", "second"));
    assert_eq!(document(&began).await?.as_deref(), Some("one"));
    assert_eq!(document(&after).await?.as_deref(), Some("two"));
    Ok(())
}

#[tokio::test]
async fn what_cannot_be_read_leaves_what_was_read_last() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    let (keeper, serving) = served(&shelf, bucket, "one").await?;
    let whole = json!({ "court_auction": { "whole": true, "places": [], "cases": {} } });
    shelf.close(&whole).await;
    keeper.look().await;

    shelf.take(CLOSED_KEY).await.context("it was there")?;
    shelf.publish("second", vec![parcel("two")?]).await?;
    keeper.look().await;
    let reading = serving.reading().context("still answered")?;
    assert_eq!(
        reading.edition(),
        "second",
        "one does not wait for the other"
    );
    assert!(reading.closed().holds("court_auction", "a", 0));

    shelf.publish("third", vec![parcel("three")?]).await?;
    let third = shelf.lanes.pointer().await?.edition;
    let list = list_key(PARCEL, &third.datasets[PARCEL].list);
    shelf.take(&list).await.context("it was there")?;
    keeper.look().await;
    let reading = serving.reading().context("still answered")?;
    assert_eq!(reading.edition(), "second");

    shelf.put(EDITION_KEY, "{}").await;
    shelf.close(&json!({})).await;
    keeper.look().await;
    let reading = serving.reading().context("still answered")?;
    assert_eq!(reading.edition(), "second");
    assert!(!reading.closed().holds("court_auction", "a", 0));
    Ok(())
}

#[tokio::test]
async fn an_edition_opens_with_its_small_tables_and_every_lists_facts() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    shelf.close(&json!({})).await;
    let source = |name: &str| {
        let read = json!({ "as_of": { name: "2026-12" } });
        json!({ "sources": [name], "built": { "99": read } })
    };
    let datasets = vec![
        parcel("one")?.with_facts(json!({ "energy": source("건물에너지") })),
        dataset(PARCEL_DAILY, &[json!({ "key": "-", "document": {} })])?
            .with_facts(json!({ "deals": source("실거래가") })),
        dataset(
            REGION,
            &[
                json!({ "key": "9999910100", "name": "다상동", "full_name": "가상도 나상시 다상동", "lat": 0.5, "lon": 0.5 }),
            ],
        )?,
        dataset(
            OTHER_CODE,
            &[
                json!({ "key": "9999920100", "code": "9999930100" }),
                json!({ "key": "9999920100", "code": "9999910100" }),
            ],
        )?,
        dataset(
            COMPLEX_EDGE,
            &[
                edge("c1", "가상단지", [1.0, 1.0, 1.0, 2.0]),
                edge("c1", "가상단지", [2.0, 1.0, 2.0, 2.0]),
            ],
        )?,
    ];
    shelf.publish("first", datasets).await?;
    let (keeper, serving) = Keeper::new(bucket, CLOSED_KEY.to_owned());
    keeper.look().await;
    let reading = serving.reading().context("open")?;

    let open = reading.open();
    let named = |code| Some(open.regions.named(code)?.full_name.as_str());
    assert_eq!(named("9999910100"), Some("가상도 나상시 다상동"));
    assert_eq!(named("9999920100"), None);
    let others = |code| open.regions.registered(code).collect::<Vec<_>>();
    assert_eq!(others("9999920100"), ["9999910100", "9999930100"]);
    assert!(others("9999910100").is_empty());
    assert_eq!(open.complexes.around(1.5, 1.5), Some(("c1", "가상단지")));
    let named = |datasets: &[&str]| reading.facts(datasets).into_keys().collect::<Vec<_>>();
    assert_eq!(named(DATASETS), ["deals", "energy"]);
    assert_eq!(named(&[PARCEL_DAILY]), ["deals"]);
    Ok(())
}

#[tokio::test]
async fn a_look_reads_the_two_pointers_alone_while_nothing_changed() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    let (keeper, _serving) = served(&shelf, bucket, "one").await?;
    shelf.asked().await;

    keeper.look().await;
    let mut asked = shelf.asked().await;
    asked.sort();
    assert_eq!(asked, [CLOSED_KEY, EDITION_KEY]);
    Ok(())
}

#[tokio::test]
async fn an_edition_in_which_one_dataset_changed_reads_that_one_alone() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    let (keeper, serving) = served(&shelf, bucket, "one").await?;
    let first = serving.reading().context("open")?;
    shelf.asked().await;

    shelf.publish("second", vec![parcel("two")?]).await?;
    keeper.look().await;
    let mut asked = shelf.asked().await;
    asked.retain(|key| key != CLOSED_KEY && key != EDITION_KEY);
    assert!(
        matches!(asked.as_slice(), [list] if list.starts_with("serving/parcel/")),
        "{asked:?}"
    );
    let second = serving.reading().context("open")?;
    assert!(
        Arc::ptr_eq(&first.open().regions, &second.open().regions),
        "a table is made once of the same files"
    );

    let region = json!({ "key": "9999910100", "name": "다상동", "full_name": "가상도 나상시 다상동", "lat": 0.5, "lon": 0.5 });
    let datasets = vec![parcel("two")?, dataset(REGION, &[region])?];
    shelf.publish("third", datasets).await?;
    keeper.look().await;
    let reading = serving.reading().context("open")?;
    assert!(
        reading.open().regions.named("9999910100").is_some(),
        "what is kept is not kept past its change"
    );
    Ok(())
}

#[tokio::test]
async fn rows_are_read_with_the_edition_they_are_asked_of() -> Result<()> {
    let (shelf, bucket) = Shelf::open().await?;
    let (_keeper, serving) = served(&shelf, bucket, "one").await?;
    let reading = Arc::new(serving.reading().context("open")?);

    let rows = reading
        .rows(PARCEL, vec![Keys::Under("99999".to_owned())], &["document"])
        .await?;
    assert_eq!(
        rows.iter()
            .map(arrow_array::RecordBatch::num_rows)
            .sum::<usize>(),
        1
    );
    assert_eq!(reading.text(PARCEL, "9999910100b", "document").await?, None);
    Ok(())
}
