//! What readers read while a lane's runs write the tables of one set, are cut off, and are taken back from: against a
//! catalog that checks and applies each commit.

use anyhow::ensure;
use serde_json::{json, Value};

use super::*;
use crate::lakehouse_data_commit::served_lake::{
    append, append_saying, follow, Contract, Lake, Until, ONE_ROW,
};
use crate::partition_states::{
    BuiltFrom, PartitionStates, PARTITION_STATE_PROPERTY, VERSION_SEQ_PROPERTY,
};

/// The table that carries the mark of [`set`].
const FIRST: TableName = lakehouse_domain::GOLD_PLACE_ID_BRIDGE.table_name;

/// The tables one lane writes, each with the versions of its rows, the one that carries their mark first.
fn set() -> [Contract; 3] {
    [
        &lakehouse_domain::GOLD_PLACE_ID_BRIDGE,
        &lakehouse_domain::GOLD_PLACE_ID_REGISTRY,
        &lakehouse_domain::GOLD_PLACE_NUMBER,
    ]
    .map(|shape| contract_of(shape.table_name).unwrap_or(shape))
}

/// A table's snapshot and its current table's, for each of [`set`].
type Stand = [(Option<i64>, Option<i64>); 3];

fn current_of(table: Contract) -> anyhow::Result<Contract> {
    table.current_table().context("it keeps a current table")
}

/// The set as the deployment that made its tables leaves it: marked, with no row.
async fn born() -> anyhow::Result<Lake> {
    let currents: Vec<Contract> = set()
        .into_iter()
        .map(current_of)
        .collect::<anyhow::Result<_>>()?;
    let lake = Lake::open(&set(), &currents).await?;
    let (_, deployment) = lake.run(None).await?;
    settle(&deployment, FIRST, "deployment").await?;
    Ok(lake)
}

/// Where the catalog holds the tables.
fn held(lake: &Lake) -> anyhow::Result<Stand> {
    let mut stand = Stand::default();
    for (table, stands) in set().into_iter().zip(&mut stand) {
        let head = |table| lake.served.head(table, "main");
        *stands = (head(table), head(current_of(table)?));
    }
    Ok(stand)
}

/// Where a reader that starts now reads them.
async fn read(lake: &Lake) -> anyhow::Result<Stand> {
    let mut stand = Stand::default();
    let (_, reader) = lake.run(None).await?;
    for (table, stands) in set().into_iter().zip(&mut stand) {
        let mut heads = [None; 2];
        for (name, head) in [table, current_of(table)?].iter().zip(&mut heads) {
            let history = reader.load_main_snapshot_history(name.table_name).await?;
            *head = history.unwrap_or_default().first().map(|at| at.snapshot_id);
        }
        let [log, current] = heads;
        if let Some(log) = log {
            let pinned = reader.load_current_pin(table, log).await?;
            ensure!(pinned == current, "{pinned:?} is no reader's {current:?}");
        }
        *stands = heads.into();
    }
    Ok(stand)
}

/// Run `run`'s rows on the candidate of each of `tables`: one more in each, each commit at an instant of its own.
async fn write(lake: &Lake, run: &str, tables: &[Contract]) -> anyhow::Result<()> {
    let (committer, _) = lake.run(Some(run)).await?;
    for table in tables {
        append(&committer, table, run, lake.served.head(table, "main")).await?;
        tokio::time::sleep(std::time::Duration::from_millis(2)).await;
    }
    Ok(())
}

/// The publish command of run `run`.
async fn published(lake: &Lake, run: &str) -> anyhow::Result<()> {
    published_under(lake, run, &Finished::new()).await
}

/// [`published`], of a run that `finished` the tables it names.
async fn published_under(lake: &Lake, run: &str, finished: &Finished) -> anyhow::Result<()> {
    let (committer, catalog) = lake.run(Some(run)).await?;
    publish(&catalog, finished, |table| follow(&committer, table)).await
}

/// A whole run.
async fn ran(lake: &Lake, run: &str) -> anyhow::Result<Stand> {
    write(lake, run, &set()).await?;
    published(lake, run).await?;
    held(lake)
}

/// The mark as the catalog holds it.
fn mark(lake: &Lake) -> anyhow::Result<Value> {
    let properties = lake.served.properties(set()[0]);
    let mark = properties.get(lakehouse_domain::RELEASE_PROPERTY);
    Ok(serde_json::from_str(mark.context("the set is marked")?)?)
}

/// The catalog stops taking commits after each one of a run in turn, the last one's answer lost or not: readers go on
/// reading what they read, of every table of the set, until its next try has them all.
#[tokio::test]
async fn a_publication_cut_off_anywhere_shows_readers_no_half_of_it() -> anyhow::Result<()> {
    // Each table's candidate, the rows of its current table and where they stand, and the set's mark.
    const COMMITS: usize = 3 + 3 * 2 + 1;
    for lost in [false, true] {
        let lake = born().await?;
        let mut before = read(&lake).await?;
        assert_eq!(before, Stand::default());
        for applied in 0..=COMMITS {
            let run = applied.to_string();
            write(&lake, &run, &set()).await?;
            assert_eq!(read(&lake).await?, before, "{run}: not published");
            lake.served.answers(Some(Until { applied, lost }));
            let cut = published(&lake, &run).await;
            lake.served.answers(None);
            assert_eq!(cut.is_ok(), applied == COMMITS, "{run}: {cut:?}");
            if cut.is_err() {
                assert_eq!(read(&lake).await?, before, "{run}: cut off");
                published(&lake, &run).await?;
            }
            let now = read(&lake).await?;
            assert_eq!(now, held(&lake)?, "{run}");
            for (now, before) in now.iter().zip(&before) {
                assert!(now.0 != before.0 && now.1 != before.1, "{run}: {now:?}");
            }
            before = now;
        }
    }
    Ok(())
}

/// A run that never came back leaves some of its tables published: the lane's next run loads what those lack, and readers
/// go from the edition before the dead run to the whole of the next.
#[tokio::test]
async fn the_next_run_goes_on_from_what_a_dead_one_left() -> anyhow::Result<()> {
    let lake = born().await?;
    let whole = ran(&lake, "1").await?;
    let [first, second, third] = set();
    write(&lake, "dead", &[third, second, first]).await?;
    let cut = Until {
        applied: 2,
        lost: false,
    };
    lake.served.answers(Some(cut));
    assert!(published(&lake, "dead").await.is_err());
    lake.served.answers(None);
    let left: Vec<Contract> = set()
        .into_iter()
        .filter(|table| lake.served.head(table, "candidate-dead").is_some())
        .collect();
    assert_eq!(left, [first], "published in the order they were written");
    assert_eq!(read(&lake).await?, whole);

    write(&lake, "2", &left).await?;
    assert_eq!(lake.served.head(first, "candidate-dead"), None);
    published(&lake, "2").await?;
    assert_eq!(read(&lake).await?, held(&lake)?);
    let mark = mark(&lake)?;
    assert_eq!(
        (&mark["run"], &mark["before"]["run"]),
        (&json!("2"), &json!("1"))
    );
    Ok(())
}

#[tokio::test]
async fn a_run_that_moved_no_row_moves_no_mark() -> anyhow::Result<()> {
    let lake = born().await?;
    ran(&lake, "1").await?;
    let whole = (mark(&lake)?, read(&lake).await?.map(|(_, current)| current));

    let (committer, catalog) = lake.run(Some("2")).await?;
    append_saying(
        &committer,
        set()[1],
        "2",
        lake.served.head(set()[1], "main"),
        &[],
    )
    .await?;
    published(&lake, "2").await?;
    let now = (mark(&lake)?, read(&lake).await?.map(|(_, current)| current));
    assert_eq!(now, whole);
    // What it answers says so too: the lanes below are started by an edition that moved.
    let settled = settle(&catalog, FIRST, "2").await?;
    let Settled::Released { run, moved, .. } = settled else {
        anyhow::bail!("{settled:?}");
    };
    assert_eq!((run.as_str(), moved), ("1", false));
    Ok(())
}

/// Each edition says what its own rows were built from: what a run does not say stands, no day goes back, a load of no new
/// row says it of the edition it finds, and readers taken back are told what they read then.
#[tokio::test]
async fn an_edition_says_what_its_rows_were_built_from() -> anyhow::Result<()> {
    let lake = born().await?;
    let [bridge, registry, _] = set();
    let input = registry.table_name.as_str();
    let pins = |snapshot: i64| json!({ input: snapshot.to_string() }).to_string();
    let write = async |run: &str, table: Contract, said: &[(&str, &str)]| {
        let (committer, _) = lake.run(Some(run)).await?;
        let head = lake.served.head(table, "main");
        append_saying(&committer, table, run, head, said).await
    };
    let built = async || {
        let (_, reader) = lake.run(None).await?;
        anyhow::Ok((
            reader.load_built(bridge.table_name).await?,
            reader.load_built(registry.table_name).await?,
        ))
    };
    let days = |days: &[(&str, &str)]| -> BTreeMap<String, String> {
        let owned = |(key, value): &(&str, &str)| ((*key).to_owned(), (*value).to_owned());
        days.iter().map(owned).collect()
    };

    let received = r#"{"a":"2099-01-01","b":"2099-01-02"}"#;
    let first = [
        ONE_ROW,
        (AS_OF, r#"{"98":"2099-01","99":"2099-02"}"#),
        (RECEIVED_THROUGH, received),
    ];
    write("1", registry, &first).await?;
    let code = Finished::from([(input.to_owned(), "code1".to_owned())]);
    published_under(&lake, "1", &code).await?;
    let at = lake.served.head(registry, "main").context("it has rows")?;
    let one = Built {
        as_of: days(&[("98", "2099-01"), ("99", "2099-02")]),
        received: days(&[("a", "2099-01-01"), ("b", "2099-01-02")]),
        version: "code1".to_owned(),
        ..Built::default()
    };
    assert_eq!(built().await?, (None, Some(one.clone())));

    // A late file of an older day, and a later record of one source.
    let second = [
        ONE_ROW,
        (AS_OF, r#"{"98":"2099-03","99":"2099-01"}"#),
        (RECEIVED_THROUGH, r#"{"a":"2099-01-05"}"#),
    ];
    write("2", registry, &second).await?;
    published(&lake, "2").await?;
    let two = Built {
        as_of: days(&[("98", "2099-03"), ("99", "2099-02")]),
        received: days(&[("a", "2099-01-05"), ("b", "2099-01-02")]),
        ..one.clone()
    };
    assert_eq!(built().await?.1, Some(two.clone()));

    // No row moved: the edition stays and says more.
    let edition = mark(&lake)?["run"].clone();
    write(
        "3",
        registry,
        &[(RECEIVED_THROUGH, r#"{"b":"2099-01-07"}"#)],
    )
    .await?;
    let code = Finished::from([(input.to_owned(), "code2".to_owned())]);
    published_under(&lake, "3", &code).await?;
    assert_eq!(mark(&lake)?["run"], edition);
    let three = Built {
        received: days(&[("a", "2099-01-05"), ("b", "2099-01-07")]),
        version: "code2".to_owned(),
        ..two
    };
    assert_eq!(built().await?.1, Some(three.clone()));

    let (_, staff) = lake.run(None).await?;
    take_back(&staff, FIRST).await?;
    assert_eq!(
        built().await?.1,
        Some(one),
        "what the rows they read are of"
    );
    let (_, staff) = lake.run(None).await?;
    let_go(&staff, FIRST, "staff").await?;
    let now = built().await?.1.context("it has rows")?;
    assert_eq!((&now.as_of, &now.received), (&three.as_of, &three.received));
    assert_eq!(now.version, "code1", "no run said it since");

    // Built from a table whose rows moved since, it says nothing of what was received; from its rows of now, as it does.
    for (run, pin, says) in [
        ("4", at, BTreeMap::new()),
        (
            "5",
            lake.served.head(registry, "main").context("rows")?,
            three.received,
        ),
    ] {
        let said = pins(pin);
        write(
            run,
            bridge,
            &[
                ONE_ROW,
                ("foundation.source-iceberg-snapshots", said.as_str()),
            ],
        )
        .await?;
        published(&lake, run).await?;
        let built = built().await?.0.context("it has rows")?;
        assert_eq!(built.tables, BTreeMap::from([(input.to_owned(), pin)]));
        assert_eq!(built.received, says);
    }
    Ok(())
}

/// A compaction leaves a current table's rows in new files: readers read those once the mark is settled again, and the
/// edition stays the one it was.
#[tokio::test]
async fn a_current_table_is_read_in_the_newest_files_of_its_rows() -> anyhow::Result<()> {
    let lake = born().await?;
    let whole = ran(&lake, "1").await?;
    let table = current_of(set()[1])?;
    let rows = whole[1].1.context("its rows")?;
    let compacted = rows ^ 1;
    let held = lake.served.table(table);
    let compaction = json!({"requirements": [], "updates": [
        {"action": "add-snapshot", "snapshot": {
            "snapshot-id": compacted, "parent-snapshot-id": rows, "schema-id": held.current_schema_id(),
            "sequence-number": held.last_sequence_number() + 1, "timestamp-ms": held.last_updated_ms() + 1,
            "manifest-list": "file:///fixture/compacted.avro", "summary": {"operation": "replace"}}},
        {"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": compacted}]});
    lake.served.commit(&table.table_name, &compaction)?;
    assert_eq!(read(&lake).await?, whole);

    let (_, deployment) = lake.run(None).await?;
    settle(&deployment, FIRST, "deployment").await?;
    let mut now = whole;
    now[1].1 = Some(compacted);
    assert_eq!(read(&lake).await?, now);
    assert_eq!(mark(&lake)?["run"], "1");
    Ok(())
}

#[tokio::test]
async fn an_edition_answers_with_the_commits_whose_rows_are_in_it() -> anyhow::Result<()> {
    let lake = born().await?;
    let stands = [ran(&lake, "1").await?, ran(&lake, "2").await?];
    let answer = |run: &str, moved, editions: &[Stand]| Settled::Released {
        table: FIRST,
        run: run.to_owned(),
        moved,
        commits: (0..set().len())
            .map(|at| {
                let logs = editions.iter().rev().filter_map(|stand| stand[at].0);
                (set()[at].table_name.to_string(), logs.collect())
            })
            .collect(),
    };
    let (_, catalog) = lake.run(Some("2")).await?;
    let settled = settle(&catalog, FIRST, "2").await?;
    assert_eq!(settled, answer("2", false, &stands));
    let (_, person) = lake.run(None).await?;
    let settled = take_back(&person, FIRST).await?;
    assert_eq!(settled, answer("1", true, &stands[..1]));
    Ok(())
}

/// A run a check refused, or that no check judged, leaves readers with what a run before it published, and shows them
/// what that one did not live to.
#[tokio::test]
async fn a_discarded_run_shows_readers_nothing_of_it() -> anyhow::Result<()> {
    let lake = born().await?;
    let whole = ran(&lake, "1").await?;
    write(&lake, "dead", &set()).await?;
    let (_, dead) = lake.run(Some("dead")).await?;
    dead.publish_candidates().await?;
    assert_eq!(read(&lake).await?, whole);

    write(&lake, "refused", &set()).await?;
    let (committer, catalog) = lake.run(Some("refused")).await?;
    discard(&catalog, &Finished::new(), |table| {
        follow(&committer, table)
    })
    .await?;
    for table in set() {
        assert_eq!(lake.served.head(table, "candidate-refused"), None);
    }
    let now = read(&lake).await?;
    assert_eq!(now, held(&lake)?);
    assert!(now.iter().zip(&whole).all(|(now, was)| now.0 != was.0));
    Ok(())
}

#[tokio::test]
async fn readers_taken_back_stay_there_until_they_are_let_go() -> anyhow::Result<()> {
    let lake = born().await?;
    let first = ran(&lake, "1").await?;
    let second = ran(&lake, "2").await?;
    let (_, person) = lake.run(None).await?;
    assert_eq!(read(&lake).await?, second);

    take_back(&person, FIRST).await?;
    assert_eq!(read(&lake).await?, first);
    take_back(&person, FIRST).await?;
    let third = ran(&lake, "3").await?;
    assert_eq!(read(&lake).await?, first, "no run moves them");
    let settled = settle(&person, FIRST, "4").await?;
    assert!(matches!(settled, Settled::Behind { .. }), "{settled:?}");

    let settled = let_go(&person, FIRST, "a person").await?;
    assert!(
        matches!(settled, Settled::Released { moved: true, .. }),
        "{settled:?}"
    );
    assert_eq!(read(&lake).await?, third);
    Ok(())
}

/// The mark stays, and says what for, while a table's current rows are behind it, a run's candidate waits for its checks or
/// a rebuild is not published.
#[tokio::test]
async fn the_mark_waits_for_what_is_on_its_way() -> anyhow::Result<()> {
    let lake = born().await?;
    let whole = ran(&lake, "1").await?;
    let (_, other) = lake.run(None).await?;
    let behind = async |because: &str| {
        let settled = settle(&other, FIRST, "deployment").await?;
        let Settled::Behind { because: said, .. } = &settled else {
            anyhow::bail!("{settled:?}");
        };
        ensure!(said.contains(because), "{said}");
        ensure!(read(&lake).await? == whole, "readers moved");
        anyhow::Ok(())
    };

    write(&lake, "2", &set()).await?;
    behind("candidate-2 is not published").await?;
    let (_, catalog) = lake.run(Some("2")).await?;
    catalog.publish_candidates().await?;
    behind("its current table holds the rows of").await?;
    published(&lake, "2").await?;
    let whole = read(&lake).await?;
    assert_eq!(whole, held(&lake)?);

    let rebuilt = json!({"requirements": [], "updates": [
        {"action": "set-snapshot-ref", "ref-name": "rebuild-1", "type": "branch", "snapshot-id": whole[1].0}]});
    lake.served.commit(&set()[1].table_name, &rebuilt)?;
    let settled = settle(&catalog, FIRST, "2").await?;
    assert_eq!(
        settled,
        Settled::Behind {
            table: FIRST,
            because: format!("{}: rebuild-1 is not published", set()[1].table_name),
        },
        "to the lane that writes the table too"
    );
    Ok(())
}

/// Readers read a table built a 시도 at a time as far as it is built, and never go back to such an edition.
#[tokio::test]
async fn a_table_built_in_part_is_said_so() -> anyhow::Result<()> {
    let lake = born().await?;
    ran(&lake, "1").await?;
    let mut states = PartitionStates {
        owed: ["11", "28"].map(str::to_owned).into(),
        ..PartitionStates::default()
    };
    for (run, sido) in [("2", "11"), ("3", "28")] {
        let from = BuiltFrom {
            pins: BTreeMap::new(),
            code_version: "code".to_owned(),
            served_edition: "edition".to_owned(),
            editions: BTreeMap::new(),
        };
        states.record(sido, "code", &from, 1, None);
        let states = states.property()?;
        let summary = [
            ONE_ROW,
            (VERSION_SEQ_PROPERTY, run),
            (PARTITION_STATE_PROPERTY, states.as_str()),
        ];
        let (committer, _) = lake.run(Some(run)).await?;
        let head = lake.served.head(set()[1], "main");
        append_saying(&committer, set()[1], run, head, &summary).await?;
        published(&lake, run).await?;
        let mark = mark(&lake)?;
        let part = if run == "2" { json!(true) } else { Value::Null };
        assert_eq!((&mark["run"], &mark["part"]), (&json!(run), &part));
        assert_eq!(mark["before"]["run"], "1", "the last whole one");
        assert_eq!(read(&lake).await?, held(&lake)?);
    }
    Ok(())
}
