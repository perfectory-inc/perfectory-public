//! A few lands from the lane that writes them into service, by a service that tells of them what their rows say.

use std::future::ready;

use foundation_publisher_silver::place_files_stage;
use foundation_serving_files::shape::{Built, Section};
use foundation_serving_files::shelf::{Answers, Shelf};
use foundation_serving_files::write::{Cut, Part};

use super::*;
use crate::parcel_places_sync::tests::{id, pnu, Lands};

const LINE: &str = r#"{"name":"가상단지"}"#;
const WHOLE: &str = r#"{"name":"가상단지","stage":"완료"}"#;

/// What the data API tells of the first lots of each 시도, as [`Lands`] has them, and of the one complex.
fn answers(lots: u32) -> Answers {
    let list = format!(r#"{{"complexes":[{LINE}]}}"#);
    let mut bodies = BTreeMap::from([
        ("/v1/complexes".to_owned(), list),
        ("/v1/complexes/c1".to_owned(), WHOLE.to_owned()),
    ]);
    for sido in ["98", "99"] {
        for lot in 1..=lots {
            let (id, pnu) = (id(sido, lot), pnu(sido, lot));
            let land = json!({
                "place_id": id, "status": "standing", "pnu": pnu, "lon": 127.123, "lat": 36.123, "sections": {},
                "numbers": [{ "pnu": pnu, "from": "2090-01-01", "until": null }],
            });
            bodies.extend([id, pnu].map(|by| (format!("/v1/parcels/{by}"), land.to_string())));
        }
    }
    Answers::of(bodies)
}

/// Puts the datasets other lanes write of the edition and it is never without, a row of each.
async fn others(lands: &Lands) -> anyhow::Result<()> {
    give(
        lands,
        &[&UNASKED[..], &[COMPLEX]].concat(),
        &Built::default(),
    )
    .await
}

/// Puts a row of each of `datasets`, `built` so.
async fn give(lands: &Lands, datasets: &[&str], built: &Built) -> anyhow::Result<()> {
    for dataset in datasets {
        let rows = lands.work.path().join(dataset);
        lands.connection.execute_batch(&format!(
            "COPY (SELECT 'c1' AS key, '{LINE}' AS summary, '{WHOLE}' AS document) TO '{}' (FORMAT parquet, COMPRESSION zstd)",
            rows.display()
        ))?;
        let writer = lands.writer();
        let held = writer.held(&lands.edition(), dataset).await?;
        let part = Part {
            section: (*dataset).to_owned(),
            whole: true,
            rows,
            built: built.clone(),
            least: 0,
        };
        let cut = Cut {
            group: 0,
            rows_a_block: 16,
        };
        let source = Section::default();
        writer.rows(&held, "", cut, &source, part).await?;
    }
    Ok(())
}

/// One run of the lane, by the edition the registry is of.
async fn look(
    lands: &Lands,
    service: &Answers,
    rehearsal: bool,
) -> anyhow::Result<Result<Ended, NotYet>> {
    let registry = lands.tables[PLACES_SOURCE.as_str()];
    let standing = ready(place_files_stage::standing(
        &lands.connection,
        &Source::Local,
    ));
    switch(&lands.writer(), registry, rehearsal, standing, service).await
}

fn done(ended: Result<Ended, NotYet>) -> anyhow::Result<Ended> {
    ended.map_err(|why| anyhow::anyhow!("{why:?}"))
}

fn waits(why: &str) -> Result<Ended, NotYet> {
    Err(NotYet::Waits(why.to_owned()))
}

#[tokio::test]
async fn an_edition_comes_into_service_once_all_of_it_is_there() -> anyhow::Result<()> {
    let (lands, service) = (Lands::new(2)?, answers(2));
    let early = look(&lands, &service, false).await?;
    assert_eq!(early, waits("nothing of edition 1 is there"));
    lands.run(&[]).await?;
    let early = look(&lands, &service, false).await?;
    let missing = "not there of this release: complex, deal, deal-cell, deal-regions, region, \
         region-move, other-code, complex-edge, \
                   complex-region, road-address, facility, highway-access, store, factory-region, \
                   factory-points";
    assert_eq!(early, waits(missing));

    others(&lands).await?;
    let (outcome, summary) = done(look(&lands, &service, false).await?)?;
    assert_eq!((outcome, &summary["edition"]), ("changed", &json!("1")));
    assert_eq!(summary["found"]["parcels"], 4);
    let asked = summary["asked"]["parcels"].as_array().map(Vec::len);
    assert_eq!(asked, Some(4), "{summary}");
    let pointer = Shelf::pointer(&lands.shelf).await?;
    assert_eq!(pointer.editions(), ("1", None));

    // Nothing is built beside it: what customers are told of it is looked at again.
    let (outcome, summary) = done(look(&lands, &service, false).await?)?;
    assert_eq!((outcome, &summary["found"]), ("unchanged", &Value::Null));
    assert_eq!(summary["asked"]["told"]["parcel/place"], 4, "{summary}");
    Ok(())
}

/// The first editions are without the deals inside the complexes. Once one has them, none after it goes without.
#[tokio::test]
async fn the_deals_inside_the_complexes_come_later_and_stay() -> anyhow::Result<()> {
    let (mut lands, service) = (Lands::new(1)?, answers(1));
    lands.run(&[]).await?;
    others(&lands).await?;
    let (outcome, _) = done(look(&lands, &service, false).await?)?;
    assert_eq!(outcome, "changed");

    let registry = PLACES_SOURCE.as_str();
    let of = |snapshot: i64| Built {
        tables: [(registry.to_owned(), snapshot)].into(),
        ..Built::default()
    };
    give(&lands, &[LATER], &of(1)).await?;
    let pointer = Shelf::pointer(&lands.shelf).await?;
    assert!(pointer.edition.datasets.contains_key(LATER));
    lands.tables.insert(registry.to_owned(), 2);
    lands.run(&[]).await?;
    let early = look(&lands, &service, false).await?;
    assert_eq!(
        early,
        waits("not there of this release: complex-deal/complex-deal/00")
    );
    give(&lands, &[LATER], &of(2)).await?;
    let (outcome, _) = done(look(&lands, &service, false).await?)?;
    assert_eq!(outcome, "changed");
    Ok(())
}

/// The first of it is built of one 시도, and a person looks at that.
#[tokio::test]
async fn one_region_is_looked_at_before_the_others_are_there() -> anyhow::Result<()> {
    let (lands, service) = (Lands::new(2)?, answers(2));
    lands.run(&["99"]).await?;
    others(&lands).await?;
    let (outcome, summary) = done(look(&lands, &service, true).await?)?;
    assert_eq!(outcome, "unchanged");
    assert_eq!(summary["found"]["parcels"], 2);
    let pointer = Shelf::pointer(&lands.shelf).await?;
    assert_eq!(pointer.editions(), ("", Some("1")), "it is only looked at");

    let alone = look(&lands, &service, false).await.err();
    let alone = alone.context("the others are not there")?.to_string();
    assert!(alone.contains("stand in 98"), "{alone}");
    Ok(())
}

/// What a person took back no run moves on, and it goes on from there once they let it.
#[tokio::test]
async fn a_person_takes_the_edition_back_and_lets_it_go() -> anyhow::Result<()> {
    let (mut lands, service) = (Lands::new(1)?, answers(1));
    lands.run(&[]).await?;
    others(&lands).await?;
    done(look(&lands, &service, false).await?)?;
    let registry = PLACES_SOURCE.as_str().to_owned();
    lands.tables.insert(registry, 2);
    lands.run(&[]).await?;
    done(look(&lands, &service, false).await?)?;

    let writer = lands.writer();
    let editions = async || -> anyhow::Result<(String, Option<String>)> {
        let pointer = Shelf::pointer(&lands.shelf).await?;
        let (now, next) = pointer.editions();
        Ok((now.to_owned(), next.map(str::to_owned)))
    };
    let back = Request::BackToEdition("1".to_owned());
    let back = Some(&back);
    assert_eq!(turned(&writer, back).await?, Some(true));
    let gone = ("1".to_owned(), Some("2".to_owned()));
    assert_eq!(editions().await?, gone);
    assert_eq!(turned(&writer, back).await?, Some(false), "asked twice");
    assert_eq!(editions().await?, gone);

    let held = look(&lands, &service, false).await?;
    assert!(
        matches!(&held, Err(NotYet::Waits(why)) if why.contains("took back")),
        "{held:?}"
    );
    // The run that lets it go goes on as any other.
    assert_eq!(turned(&writer, Some(&Request::LetGo)).await?, None);
    let (outcome, _) = done(look(&lands, &service, false).await?)?;
    assert_eq!(outcome, "changed");
    assert_eq!(editions().await?, ("2".to_owned(), None));

    for request in [None, Some(&Request::Rehearse)] {
        assert_eq!(turned(&writer, request).await?, None, "{request:?}");
    }
    let unknown = Request::BackToEdition("0".to_owned());
    assert!(turned(&writer, Some(&unknown)).await.is_err());
    assert_eq!(editions().await?, ("2".to_owned(), None));
    Ok(())
}

#[tokio::test]
async fn a_person_takes_one_dataset_back_to_a_list_it_had() -> anyhow::Result<()> {
    let (mut lands, service) = (Lands::new(1)?, answers(1));
    lands.run(&[]).await?;
    others(&lands).await?;
    done(look(&lands, &service, false).await?)?;
    let listed = async || -> anyhow::Result<String> {
        let pointer = Shelf::pointer(&lands.shelf).await?;
        Ok(pointer.edition.datasets[PARCEL].list.to_string())
    };
    let before = listed().await?;
    lands.code = "2";
    lands.run(&[]).await?;
    let after = listed().await?;
    assert_ne!(before, after);

    let writer = lands.writer();
    let back = async |list: &str| {
        let request = Request::BackToList {
            dataset: PARCEL.to_owned(),
            list: list.to_owned(),
        };
        turned(&writer, Some(&request)).await
    };
    assert_eq!(back(&before).await?, Some(true));
    for unknown in ["0a-1", "no name"] {
        assert!(back(unknown).await.is_err(), "{unknown}");
    }
    assert_eq!(listed().await?, before);
    // The edition in service is looked at as it is now.
    let (outcome, summary) = done(look(&lands, &service, false).await?)?;
    assert_eq!(outcome, "unchanged", "{summary}");
    Ok(())
}

/// As the lane's Dagster side writes it (`serving_edition.py`).
#[test]
fn a_person_asks_for_one_thing() {
    let asked = |text: &str| serde_json::from_str::<Request>(text).ok();
    let list = Request::BackToList {
        dataset: "parcel".to_owned(),
        list: "0a-1".to_owned(),
    };
    for (text, request) in [
        (r#"{"rehearse": null}"#, Request::Rehearse),
        (
            r#"{"back_to_edition": "7"}"#,
            Request::BackToEdition("7".to_owned()),
        ),
        (
            r#"{"back_to_list": {"dataset": "parcel", "list": "0a-1"}}"#,
            list,
        ),
        (r#"{"let_go": null}"#, Request::LetGo),
    ] {
        assert_eq!(asked(text), Some(request), "{text}");
    }
    for other in [
        "{}",
        r#"{"rehearse": null, "let_go": null}"#,
        r#"{"back_to_edition": null}"#,
        r#"{"back_to_list": {"dataset": "parcel"}}"#,
        r#"{"back_to_list": {"dataset": "parcel", "list": "0a-1", "edition": "7"}}"#,
    ] {
        assert_eq!(asked(other), None, "{other}");
    }
}
