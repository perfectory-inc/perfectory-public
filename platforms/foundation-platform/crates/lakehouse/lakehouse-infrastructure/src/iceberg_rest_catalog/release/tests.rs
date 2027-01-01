//! What a run makes of the mark, and what a reader sees of a table under one.

use std::collections::BTreeMap;

use lakehouse_domain::{current_tables, history_of, TableName};
use serde_json::{json, Value};

use super::super::{main_head, IcebergTableMetadata};
use super::{view_release, Release, ReleasedEdition, Stands};

type Outcome = Result<(), Box<dyn std::error::Error>>;

const FIRST: &str = "gold.place_id_bridge";
const OTHER: &str = "gold.place_id_registry";

const fn at(log: i64, current: i64) -> Stands {
    Stands {
        log,
        current: Some(current),
    }
}

fn tables(first: Stands, other: Stands) -> BTreeMap<String, Stands> {
    BTreeMap::from([(FIRST.to_owned(), first), (OTHER.to_owned(), other)])
}

/// The tables as `run` left them, every region of each built.
fn edition(run: &str, tables: BTreeMap<String, Stands>) -> ReleasedEdition {
    ReleasedEdition {
        run: run.to_owned(),
        tables,
        built: BTreeMap::new(),
        part: false,
    }
}

/// What `run` leaves the mark as, where it may not stay.
fn moved(was: Option<Release>, run: &str, to: BTreeMap<String, Stands>) -> Result<Release, String> {
    Release::after(was, edition(run, to)).ok_or_else(|| format!("{run} left the mark"))
}

/// The mark after two runs that each moved rows of both tables.
fn two_editions() -> Result<Release, String> {
    let first = moved(None, "run1", tables(at(11, 111), at(21, 121)))?;
    moved(Some(first), "run2", tables(at(12, 112), at(22, 122)))
}

#[test]
fn a_set_is_born_with_a_mark_that_names_no_table_and_is_no_way_back() -> Outcome {
    let born = moved(None, "born", BTreeMap::new())?;
    assert_eq!(born.edition.tables, BTreeMap::new());
    let asked_again = edition("later", BTreeMap::new());
    assert_eq!(Release::after(Some(born.clone()), asked_again), None);
    let first = moved(Some(born), "run1", tables(at(11, 111), at(21, 121)))?;
    assert_eq!(first.before, None);
    Ok(())
}

#[test]
fn a_run_that_moved_no_row_leaves_the_mark() -> Outcome {
    let was = two_editions()?;
    let stands = was.edition.tables.clone();
    assert_eq!(Release::after(Some(was), edition("run3", stands)), None);
    Ok(())
}

#[test]
fn a_run_that_moved_rows_makes_an_edition_and_keeps_the_one_before() -> Outcome {
    let was = two_editions()?;
    let now = moved(Some(was.clone()), "run3", tables(at(13, 113), at(22, 122)))?;
    assert_eq!(now.edition.run, "run3");
    assert_eq!(now.edition.tables[FIRST], at(13, 113));
    assert_eq!(
        now.before,
        Some(was.edition),
        "one edition back and no more"
    );
    Ok(())
}

#[test]
fn a_run_that_marks_twice_makes_one_edition() -> Outcome {
    let was = two_editions()?;
    let half = moved(Some(was.clone()), "run3", tables(at(13, 113), at(22, 122)))?;
    let whole = moved(Some(half), "run3", tables(at(13, 113), at(23, 123)))?;
    assert_eq!(
        whole.before,
        Some(was.edition),
        "the way back is to before the run, not to its middle"
    );
    Ok(())
}

#[test]
fn an_edition_built_in_part_is_never_the_way_back() -> Outcome {
    let was = two_editions()?;
    let one_region = ReleasedEdition {
        part: true,
        ..edition("run3", tables(at(13, 113), at(22, 122)))
    };
    let part = Release::after(Some(was.clone()), one_region).ok_or("run3 left the mark")?;
    assert_eq!(part.before, Some(was.edition.clone()));
    let whole = moved(Some(part), "run4", tables(at(14, 114), at(22, 122)))?;
    assert_eq!(
        whole.before,
        Some(was.edition),
        "a run a region: the way back is to before the first of them"
    );
    Ok(())
}

#[test]
fn an_edition_that_names_a_table_the_set_lost_is_no_way_back() -> Outcome {
    let renamed = || {
        BTreeMap::from([
            (FIRST.to_owned(), at(12, 112)),
            ("gold.place_id_list".to_owned(), at(22, 122)),
        ])
    };
    let now = moved(Some(two_editions()?), "deployment", renamed())?;
    assert_eq!((&now.edition.tables, now.before), (&renamed(), None));
    Ok(())
}

#[test]
fn rows_whole_once_stay_the_way_back_whatever_is_built_anew_over_them() -> Outcome {
    let was = two_editions()?;
    let stands = || tables(at(12, 112), at(22, 122));
    let begun = ReleasedEdition {
        part: true,
        ..edition("run3", stands())
    };
    assert_eq!(
        Release::after(Some(was.clone()), begun),
        None,
        "a region built anew with no row changed"
    );
    let part = Release {
        edition: ReleasedEdition {
            part: true,
            ..was.edition.clone()
        },
        ..was.clone()
    };
    assert_eq!(
        moved(Some(part), "run3", stands())?,
        was,
        "the last region changed no row: the edition is whole as it stands"
    );
    Ok(())
}

#[test]
fn a_current_table_in_other_files_is_the_same_edition() -> Outcome {
    let was = two_editions()?;
    let now = moved(Some(was.clone()), "run3", tables(at(12, 212), at(22, 122)))?;
    assert_eq!(
        now.edition.run, "run2",
        "no row moved: the edition is run2's"
    );
    assert_eq!(now.edition.tables[FIRST], at(12, 212));
    assert_eq!(now.before, was.before);
    Ok(())
}

#[test]
fn readers_taken_back_stay_there_until_a_person_lets_go() -> Outcome {
    let was = two_editions()?;
    let before = was.before.clone().ok_or("no edition before")?;
    let held = was.back()?.ok_or("readers were not taken back")?;
    assert_eq!(held.edition, before);
    assert!(held.held);
    assert_eq!(held.clone().back()?, None, "asked twice, taken back once");

    let newest = tables(at(13, 113), at(23, 123));
    assert_eq!(
        Release::after(Some(held.clone()), edition("run3", newest.clone())),
        None,
        "the next run does not take readers to what they were taken back from"
    );

    let on = held.on().ok_or("the hold was not let go")?;
    assert_eq!(on.clone().on(), None);
    let now = moved(Some(on), "reconcile-1", newest)?;
    assert_eq!(now.before, Some(before));
    Ok(())
}

#[test]
fn there_is_no_way_back_from_the_first_edition() -> Outcome {
    let first = moved(None, "run1", tables(at(11, 111), at(21, 121)))?;
    assert!(first.back().is_err_and(|reason| reason.contains("run1")));
    Ok(())
}

#[test]
fn the_mark_is_a_property_of_these_words() -> Outcome {
    let log_only = Stands {
        log: 21,
        current: None,
    };
    let first = moved(None, "run1", tables(at(11, 111), log_only))?;
    let mark = moved(Some(first), "run2", tables(at(12, 112), log_only))?;
    let text = json!({
        "run": "run2",
        "tables": {(FIRST): {"log": 12, "current": 112}, (OTHER): {"log": 21}},
        "before": {"run": "run1",
                   "tables": {(FIRST): {"log": 11, "current": 111}, (OTHER): {"log": 21}}}
    });
    assert_eq!(serde_json::to_value(&mark)?, text);
    assert_eq!(serde_json::from_value::<Release>(text)?, mark);
    Ok(())
}

/// A table whose `main` holds `commits`, oldest first: a snapshot id and its operation.
fn table(commits: &[(i64, &str)]) -> Result<IcebergTableMetadata, serde_json::Error> {
    let mut parent = Value::Null;
    let snapshots = commits
        .iter()
        .map(|(id, operation)| {
            json!({"snapshot-id": id, "parent-snapshot-id": std::mem::replace(&mut parent, json!(id)),
                   "timestamp-ms": id, "manifest-list": format!("s3://lake/t/metadata/snap-{id}.avro"),
                   "summary": {"operation": operation}})
        })
        .collect::<Vec<_>>();
    let head = commits.last().map(|(id, _)| id);
    serde_json::from_value(json!({
        "current-snapshot-id": head,
        "snapshots": snapshots,
        "refs": {"main": {"snapshot-id": head, "type": "branch"}},
        "properties": {}
    }))
}

/// A mark that names `history` at `stands` alone.
fn marked(history: TableName, stands: Stands) -> Result<Release, String> {
    moved(
        None,
        "run1",
        BTreeMap::from([(history.to_string(), stands)]),
    )
}

/// A table that keeps a current table, and that one.
fn pair() -> Result<(TableName, TableName), &'static str> {
    current_tables()
        .first()
        .map(|current| (history_of(current.table_name), current.table_name))
        .ok_or("no table keeps a current table")
}

#[test]
fn a_reader_sees_each_table_at_its_marked_snapshot() -> Outcome {
    let (history, current) = pair()?;
    let release = marked(history, at(11, 21))?;

    let mut log = table(&[(11, "append"), (12, "append")])?;
    view_release(history, &mut log, &release)?;
    assert_eq!(main_head(&log), Some(11), "12's rows are not released yet");

    let mut rows = table(&[(21, "overwrite"), (22, "overwrite")])?;
    view_release(current, &mut rows, &release)?;
    assert_eq!(main_head(&rows), Some(21));
    Ok(())
}

#[test]
fn a_commit_that_moves_no_row_is_seen_without_a_mark_of_its_own() -> Outcome {
    let (history, _) = pair()?;
    let mut log = table(&[(11, "append"), (12, "replace")])?;
    view_release(history, &mut log, &marked(history, at(11, 21))?)?;
    assert_eq!(main_head(&log), Some(12), "a compaction holds 11's rows");
    Ok(())
}

#[test]
fn a_current_table_no_edition_names_is_not_there_for_a_reader() -> Outcome {
    let (history, current) = pair()?;
    let unbuilt = Stands {
        log: 11,
        current: None,
    };
    let mut rows = table(&[(21, "overwrite")])?;
    view_release(current, &mut rows, &marked(history, unbuilt)?)?;
    assert_eq!(main_head(&rows), None, "its rows are not known to be 11's");
    Ok(())
}

#[test]
fn a_table_the_mark_does_not_name_holds_nothing_for_a_reader() -> Outcome {
    let other = TableName::known(FIRST).ok_or("no such table")?;
    let release = marked(other, at(1, 2))?;
    for name in <[TableName; 2]>::from(pair()?) {
        let mut rows = table(&[(11, "append"), (12, "append")])?;
        view_release(name, &mut rows, &release)?;
        assert_eq!(
            main_head(&rows),
            None,
            "its first rows wait for the rest of the set"
        );
    }
    Ok(())
}

#[test]
fn a_marked_snapshot_the_table_no_longer_holds_stops_the_reader() -> Outcome {
    let (history, current) = pair()?;
    let release = marked(history, at(11, 21))?;
    let mut rows = table(&[(22, "overwrite")])?;
    let refused = view_release(current, &mut rows, &release).err();
    assert!(
        refused.is_some_and(|error| error.to_string().contains("no longer holds snapshot 21")),
        "a reader never falls back to rows the mark does not name"
    );
    Ok(())
}
