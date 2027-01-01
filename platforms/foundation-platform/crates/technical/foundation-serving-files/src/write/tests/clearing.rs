//! What a clearing takes away, and what it leaves.

use super::*;
use crate::shape::{List, Name};
use crate::write::clear::Shelves as _;

/// What a run that failed left: a file that no list names.
async fn leave(lane: &Lane) -> String {
    let key = file_key(LAND, &Name::of(b"rows", "failed"));
    lane.shelf.put(key.clone(), "rows").await;
    key
}

/// Where everything lies.
async fn keys(lane: &Lane) -> BTreeSet<String> {
    lane.shelf.objects.lock().await.keys().cloned().collect()
}

/// Where the pointer's lists lie, and all that they name.
async fn named(lane: &Lane) -> anyhow::Result<BTreeSet<String>> {
    let pointer = lane.shelf.pointer().await?;
    let objects = lane.shelf.objects.lock().await.clone();
    let mut named = BTreeSet::new();
    for (dataset, name) in pointer.lists() {
        let key = list_key(dataset, name);
        let list: List = serde_json::from_slice(objects.get(&key).context("no such list")?)?;
        let files = list.files().iter();
        named.extend(files.map(|line| file_key(dataset, &line.name)));
        named.insert(key);
    }
    Ok(named)
}

#[tokio::test]
async fn what_no_list_names_goes_once_it_has_lain_there_for_a_day() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let here = lands(1, 20);
    lane.first(&here).await?;
    leave(&lane).await;
    let others = [
        "serving/closed.json",
        "serving/land/by-pnu/9999900001.json",
        "serving/land/files/no-name",
    ];
    for key in others {
        lane.shelf.put(key.to_owned(), "another lane's").await;
    }
    let mut said = Vec::new();
    for run in ["second", "third"] {
        let energy = lane.part(ENERGY, false, &say(&here[..1], run), 2)?;
        lane.run(run, HERE, vec![energy]).await?;
        said.push(lane.documents().await?);
    }

    let there = keys(&lane).await;
    let cleared = lane.clear(&[LAND], Utc::now()).await?;
    assert_eq!((cleared.gone.len(), keys(&lane).await), (0, there.clone()));

    let cleared = lane.clear(&[LAND], later(1)).await?;
    let (stays, mut expected) = (keys(&lane).await, named(&lane).await?);
    let count = |keys: usize| u64::try_from(keys);
    assert_eq!(cleared.stays[LAND].files, count(expected.len())?);
    assert_eq!(cleared.gone[LAND].files, count(there.len() - stays.len())?);
    assert!(cleared.gone[LAND].files > 2 && cleared.out_of_service.is_empty());
    expected.extend(others.map(str::to_owned));
    expected.insert(EDITION_KEY.to_owned());
    assert_eq!(stays, expected);
    assert_eq!(lane.documents().await?, said[1]);

    // The list before the one in service is there to step back to.
    let before = lane.shelf.pointer().await?.former;
    let before = &before.last().context("no list stepped down")?.list;
    let back = |pointer: Pointer| pointer.back_to_list(LAND, before, Utc::now());
    assert!(lane.writer("person").turn(back).await?);
    assert_eq!(lane.documents().await?, said[0]);
    Ok(())
}

#[tokio::test]
async fn a_clearing_while_a_run_writes_leaves_all_that_its_list_names() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let here = lands(1, 20);
    lane.first(&here).await?;
    let left = leave(&lane).await;
    // What lies there by now is a day old then, and what the run puts from here on is not.
    let then = later(1);
    let clearing = lane.writer("clearing");
    *lane.shelf.rival.lock().await = Some(Box::pin(async move {
        clearing
            .clear(&[LAND.to_owned()].into(), then, false)
            .await?;
        Ok(())
    }));
    let energy = lane.part(ENERGY, false, &say(&here[..1], "second"), 2)?;
    lane.run("second", HERE, vec![energy]).await?;

    let stays = keys(&lane).await;
    assert!(!stays.contains(&left), "the clearing came before the list");
    assert!(stays.is_superset(&named(&lane).await?));
    assert_eq!(lane.documents().await?.len(), here.len());
    Ok(())
}

#[tokio::test]
async fn the_edition_being_built_and_the_one_before_stay_whole() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    let here = lands(1, 20);
    lane.first(&here).await?;
    let before = lane.documents().await?;

    let writer = lane.writer("second");
    let next = "202701-8";
    let of_next = release(next, 7);
    let held = writer.held(next, LAND).await?;
    let named = sections(&[PLACE, ENERGY, OWNERSHIP]);
    let energy = lane.part(ENERGY, false, &say(&here[..1], "next"), 2)?;
    writer.documents(&held, HERE, &named, vec![energy]).await?;
    lane.clear(&[LAND], later(1)).await?;
    assert!(came(
        &writer
            .switch(&of_next, no_parcels(), &Answers::default())
            .await?
    ));
    let after = lane.documents().await?;
    assert_ne!(after, before);

    lane.clear(&[LAND], later(3)).await?;
    let back = |pointer: Pointer| pointer.back_to_edition(EDITION, Utc::now());
    assert!(writer.turn(back).await?);
    assert_eq!(lane.documents().await?, before);
    lane.clear(&[LAND], later(5)).await?;
    assert!(writer.turn(|pointer| Ok(pointer.let_go())).await?);
    assert!(came(
        &writer
            .switch(&of_next, no_parcels(), &Answers::default())
            .await?
    ));
    assert_eq!(lane.documents().await?, after);
    Ok(())
}

#[tokio::test]
async fn what_a_lane_that_is_no_more_made_goes_a_day_after_it_left_service() -> anyhow::Result<()> {
    let lane = Lane::new()?;
    lane.first(&lands(1, 20)).await?;
    give(&lane, "first", "", cells(&lane, true, &[("a", "1")], 1)?).await?;
    let of_land = |keys: BTreeSet<String>| keys.iter().any(|key| key.starts_with("serving/land/"));

    let cleared = lane.clear(&[MAP], Utc::now()).await?;
    assert!(
        cleared.out_of_service.is_empty(),
        "a newer lane may have made it"
    );
    let cleared = lane.clear(&[MAP], later(1)).await?;
    assert_eq!(cleared.out_of_service, [LAND.to_owned()].into());
    let pointer = lane.shelf.pointer().await?;
    assert!(pointer.edition.datasets.keys().eq([MAP]));
    let named = named(&lane).await?;
    assert!(keys(&lane).await.is_superset(&named) && of_land(named));

    let cleared = lane.clear(&[MAP], later(2)).await?;
    assert!(cleared.gone.keys().eq([LAND]) && cleared.stays.keys().eq([MAP]));
    assert!(!of_land(keys(&lane).await));
    assert_eq!(map(&lane).await?.list.files().len(), 1);
    Ok(())
}

#[tokio::test]
async fn nothing_goes_while_it_is_not_known_what_stays() -> anyhow::Result<()> {
    let (nothing, empty, lane) = (Lane::new()?, Lane::new()?, Lane::new()?);
    empty.first(&[]).await?;
    lane.first(&lands(1, 20)).await?;
    let torn = Lane::new()?;
    torn.first(&lands(1, 20)).await?;
    let list = torn.shelf.pointer().await?.edition.datasets[LAND].clone();
    torn.shelf.remove(&list_key(LAND, &list.list)).await?;

    let cases: [(&Lane, &[&str], &str); 5] = [
        (&nothing, &[LAND], "no dataset that a lane makes"),
        (&lane, &[], "no dataset that a lane makes"),
        (&lane, &[MAP], "no dataset that a lane makes"),
        (&empty, &[LAND], "name no file"),
        (&torn, &[LAND], "no such object"),
    ];
    for (lane, made, expected) in cases {
        leave(lane).await;
        let there = keys(lane).await;
        let refused = lane.clear(made, later(9)).await;
        let why = refused.err().context(expected)?.to_string();
        assert!(why.contains(expected), "{why}");
        assert_eq!(keys(lane).await, there);
    }
    Ok(())
}
