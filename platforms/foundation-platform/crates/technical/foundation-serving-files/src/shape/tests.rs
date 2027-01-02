use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use anyhow::Context as _;
use arrow_array::{ArrayRef, Int64Array, RecordBatch, StringArray};
use bytes::Bytes;
use chrono::{DateTime, TimeDelta, Utc};
use parquet::file::metadata::{PageIndexPolicy, ParquetMetaData, ParquetMetaDataPushDecoder};
use parquet::DecodeResult;
use serde_json::json;

use super::{
    dataset_of, file_key, file_of, files_of, list_key, Document, Edition, FileLine, List, Name,
    Pointer, EDITION_KEY, KEYS_A_FILE,
};
use crate::shelf::RUN;
use crate::synthetic::{lands, rows};

/// What a reader knows after its first read of a file, and where that read began.
fn first_read(bytes: &Bytes, line: &FileLine) -> anyhow::Result<(ParquetMetaData, u64)> {
    let start = line.bytes - line.tail_bytes;
    let mut footer = ParquetMetaDataPushDecoder::try_new(line.bytes)?
        .with_page_index_policy(PageIndexPolicy::Required);
    footer.push_range(start..line.bytes, bytes.slice(usize::try_from(start)?..))?;
    match footer.try_decode()? {
        DecodeResult::Data(index) => Ok((index, start)),
        other => anyhow::bail!("the first read is too short for the index: {other:?}"),
    }
}

/// Where a column's bytes begin and end.
fn bytes_of(index: &ParquetMetaData, column: &str) -> anyhow::Result<std::ops::Range<u64>> {
    let chunk = index
        .row_group(0)
        .columns()
        .iter()
        .find(|chunk| chunk.column_path().string() == column)
        .with_context(|| format!("no column {column}"))?;
    let (start, length) = chunk.byte_range();
    Ok(start..start + length)
}

/// The first row of each page of a column.
fn pages_of(index: &ParquetMetaData, column: &str) -> anyhow::Result<Vec<i64>> {
    let at = index
        .row_group(0)
        .columns()
        .iter()
        .position(|chunk| chunk.column_path().string() == column)
        .with_context(|| format!("no column {column}"))?;
    let pages = index
        .page_index()
        .and_then(|pages| pages.page_locations(0, at))
        .context("no page index")?;
    Ok(pages.iter().map(|page| page.first_row_index).collect())
}

#[test]
fn a_file_tells_its_line_its_first_and_last_key_its_size_and_its_name() -> anyhow::Result<()> {
    let lands = lands(1, 1_000);
    let (bytes, line) = file_of(&rows(&lands)?, 16, RUN)?;

    assert_eq!((&line.first_key, &line.last_key), (&lands[0], &lands[999]));
    assert_eq!(line.bytes, u64::try_from(bytes.len())?);
    assert_eq!(line.name, Name::of(&bytes, RUN));
    Ok(())
}

#[test]
fn the_first_read_brings_the_keys_and_the_index_and_no_document() -> anyhow::Result<()> {
    let (bytes, line) = file_of(&rows(&lands(1, 1_000))?, 16, RUN)?;
    let (index, start) = first_read(&bytes, &line)?;

    assert!(
        bytes_of(&index, "key")?.start >= start,
        "the keys are in it"
    );
    assert!(bytes_of(&index, "document")?.end <= start, "no document is");
    Ok(())
}

#[test]
fn a_small_file_is_one_read() -> anyhow::Result<()> {
    let (_, line) = file_of(&rows(&lands(1, 100))?, 16, RUN)?;

    assert_eq!(line.tail_bytes, line.bytes);
    Ok(())
}

#[test]
fn keys_too_many_for_one_read_wait_until_they_are_asked_for() -> anyhow::Result<()> {
    let lands = lands(1, 20_000);
    let keys: ArrayRef = Arc::new(StringArray::from_iter_values(&lands));
    let (bytes, line) = file_of(&RecordBatch::try_from_iter([("key", keys)])?, 1_024, RUN)?;
    let (index, start) = first_read(&bytes, &line)?;

    assert!(
        bytes_of(&index, "key")?.end <= start,
        "the index alone is read first"
    );
    Ok(())
}

#[test]
fn a_block_holds_the_rows_asked_for_and_the_keys_lie_in_their_own_blocks() -> anyhow::Result<()> {
    let (bytes, line) = file_of(&rows(&lands(1, 1_000))?, 16, RUN)?;
    let (index, _) = first_read(&bytes, &line)?;

    assert_eq!(
        pages_of(&index, "document")?,
        (0..1_000).step_by(16).collect::<Vec<i64>>()
    );
    assert_eq!(
        pages_of(&index, "number")?,
        (0..1_000).step_by(16).collect::<Vec<i64>>()
    );
    assert_eq!(
        pages_of(&index, "key")?,
        (0..1_000).step_by(256).collect::<Vec<i64>>()
    );
    Ok(())
}

#[test]
fn a_block_ends_soon_after_a_huge_document() -> anyhow::Result<()> {
    let huge = "x".repeat(300_000);
    let documents = (0..64).map(|at| if at == 20 { huge.as_str() } else { "small" });
    let columns: [(&str, ArrayRef); 2] = [
        (
            "key",
            Arc::new(StringArray::from_iter_values(
                (0..64).map(|at| format!("{at:02}")),
            )),
        ),
        (
            "document",
            Arc::new(StringArray::from_iter_values(documents)),
        ),
    ];
    let (bytes, line) = file_of(&RecordBatch::try_from_iter(columns)?, 16, RUN)?;
    let (index, _) = first_read(&bytes, &line)?;

    // Document 20 is the huge one. The writer looks at the size every few rows.
    let blocks = pages_of(&index, "document")?;
    assert!(
        blocks.iter().any(|first| (21..=24).contains(first)),
        "{blocks:?}"
    );
    Ok(())
}

#[test]
fn the_same_rows_make_the_same_file() -> anyhow::Result<()> {
    let lands = lands(1, 100);
    let (first, _) = file_of(&rows(&lands)?, 16, RUN)?;
    let (again, _) = file_of(&rows(&lands)?, 16, RUN)?;
    let (other, _) = file_of(&rows(&lands[1..])?, 16, RUN)?;

    assert_eq!(Name::of(&first, RUN), Name::of(&again, RUN));
    assert_ne!(Name::of(&first, RUN), Name::of(&other, RUN));
    Ok(())
}

#[test]
fn rows_without_a_key_or_out_of_order_make_no_file() -> anyhow::Result<()> {
    let of = |name: &str, keys: ArrayRef| -> anyhow::Result<RecordBatch> {
        Ok(RecordBatch::try_from_iter([(name, keys)])?)
    };
    let refused = [
        (
            "no row",
            of("key", Arc::new(StringArray::from(Vec::<&str>::new())))?,
        ),
        (
            "no key column",
            of("id", Arc::new(StringArray::from(vec!["a", "b"])))?,
        ),
        (
            "a key that is no text",
            of("key", Arc::new(Int64Array::from(vec![1, 2])))?,
        ),
        (
            "a row without a key",
            of("key", Arc::new(StringArray::from(vec![Some("a"), None])))?,
        ),
        (
            "out of order",
            of("key", Arc::new(StringArray::from(vec!["b", "a"])))?,
        ),
    ];
    for (why, rows) in refused {
        assert!(file_of(&rows, 16, RUN).is_err(), "{why}");
    }

    let twice = of("key", Arc::new(StringArray::from(vec!["a", "a"])))?;
    let (_, twice) = file_of(&twice, 16, RUN)?;
    assert_eq!(
        (twice.first_key.as_str(), twice.last_key.as_str()),
        ("a", "a")
    );
    Ok(())
}

fn name(sha256: &str) -> Name {
    Name {
        sha256: sha256.to_owned(),
        run: RUN.to_owned(),
    }
}

fn line(first_key: &str, last_key: &str) -> FileLine {
    FileLine {
        first_key: first_key.to_owned(),
        last_key: last_key.to_owned(),
        name: name("ff"),
        bytes: 10,
        tail_bytes: 4,
        made_of: String::new(),
    }
}

#[test]
fn a_list_keeps_its_files_in_order_and_no_key_in_two_of_them() -> anyhow::Result<()> {
    let list = List::new(
        vec![line("a", "b"), line("c", "c"), line("d", "f")],
        BTreeMap::new(),
    )?;
    assert_eq!(list.files().len(), 3);

    for (why, files) in [
        ("out of order", vec![line("c", "d"), line("a", "b")]),
        ("a key in both", vec![line("a", "b"), line("b", "c")]),
        ("ends before it begins", vec![line("b", "a")]),
    ] {
        let written = json!({ "files": files, "facts": {} }).to_string();
        assert!(List::new(files, BTreeMap::new()).is_err(), "{why}");
        assert!(
            serde_json::from_str::<List>(&written).is_err(),
            "{why}, read"
        );
    }
    Ok(())
}

#[test]
fn a_list_tells_what_its_rows_were_built_from_once_for_all_of_them() -> anyhow::Result<()> {
    let list: List = serde_json::from_value(json!({
        "files": [
            {"first_key": "a", "last_key": "b", "name": {"sha256": "ff", "run": RUN}, "bytes": 10, "tail_bytes": 4},
        ],
        "facts": {
            "energy": {
                "sources": ["건물에너지"],
                "built": {"99": {"as_of": {"건물에너지": "2026-09"}}},
            },
            "ownership": {
                "sources": ["토지소유정보"],
                "other_sources": ["토지(임야)대장"],
                "every_parcel": true,
                "built": {"99": {
                    "as_of": {"토지소유정보": "2026-11-20"},
                    "tables": {"silver.ownership": 12},
                    "version": "3",
                    "closed_revision": 7,
                    "places": 41,
                }},
            },
        },
    }))?;

    assert_eq!(list.files(), [line("a", "b")]);
    let (energy, ownership) = (&list.facts()["energy"], &list.facts()["ownership"]);
    assert_eq!(energy.built["99"].as_of["건물에너지"], "2026-09");
    assert!(energy.section.other_sources.is_empty() && !energy.section.every_parcel);
    assert_eq!(energy.built["99"].closed_revision, 0);
    assert_eq!(ownership.section.other_sources, ["토지(임야)대장"]);
    let built = &ownership.built["99"];
    assert!(ownership.section.every_parcel && built.closed_revision == 7);
    assert_eq!((built.tables["silver.ownership"], built.places), (12, 41));
    assert_eq!(
        serde_json::from_value::<List>(serde_json::to_value(&list)?)?,
        list
    );
    Ok(())
}

#[test]
fn a_document_keeps_the_text_of_each_section() -> anyhow::Result<()> {
    for text in [
        r#"{"sections":{"energy":{"kwh": 1.50},"place":[1,  2]},"other_source":["energy"]}"#,
        r#"{"sections":{"place":null}}"#,
    ] {
        let document: Document<'_> = serde_json::from_str(text)?;
        assert_eq!(serde_json::to_string(&document)?, text);
    }
    Ok(())
}

/// The keys of each file.
fn cut(keys: &[String]) -> Vec<Vec<String>> {
    let texts: Vec<&str> = keys.iter().map(String::as_str).collect();
    files_of(&texts, 10)
        .into_iter()
        .map(|rows| keys[rows].to_vec())
        .collect()
}

#[test]
fn a_key_that_comes_or_goes_changes_its_own_file_and_no_other() {
    let keys = [lands(1, 300), lands(2, 10_000), lands(3, 5)].concat();
    let files = cut(&keys);
    assert_eq!(files.concat(), keys, "every row is in one file, in order");
    assert!(files.iter().all(|file| file.len() <= KEYS_A_FILE));
    assert_eq!(
        (&files[0][..], files.last().map(Vec::len)),
        (&keys[..300], Some(5)),
        "a town's rows lie with no other's, however few"
    );

    let large = &files[1..files.len() - 1];
    assert!(
        large.len() <= 2 * 10_000_usize.div_ceil(KEYS_A_FILE),
        "{} files",
        large.len()
    );

    let mut fewer = keys.clone();
    fewer.remove(5_000);
    let mut more = keys;
    more.insert(5_000, format!("{}0", more[4_999]));
    for changed in [fewer, more] {
        let new = cut(&changed)
            .into_iter()
            .filter(|file| !files.contains(file))
            .count();
        assert_eq!(new, 1);
    }
}

#[test]
fn the_rows_of_one_key_are_never_parted() {
    let keys = vec!["9999900001"; KEYS_A_FILE + 1];
    assert_eq!(files_of(&keys, 10).len(), 1);
    assert_eq!(files_of(&["a", "ab", "b"], 10), [0..1, 1..2, 2..3]);
    assert!(files_of(&[], 10).is_empty());
}

#[test]
fn the_pointer_names_a_list_for_each_dataset() -> anyhow::Result<()> {
    let edition: Edition = serde_json::from_str(
        r#"{"schema_version":1,"edition":"202612-7","switched_at_utc":"2026-12-31T00:00:00Z","datasets":{"land":{"list":{"sha256":"ab","run":"0a1b2c3d"},"built_from":"x"}}}"#,
    )?;

    assert_eq!(
        (edition.schema_version, edition.edition.as_str()),
        (1, "202612-7")
    );
    assert_eq!(edition.datasets["land"].list, name("ab"));
    Ok(())
}

fn hour(hour: i64) -> DateTime<Utc> {
    DateTime::UNIX_EPOCH + TimeDelta::hours(hour)
}

/// The lists the pointer names, each with its dataset, in order.
fn named(pointer: &Pointer) -> Vec<String> {
    let lists = pointer.lists();
    let mut lists: Vec<String> = lists
        .map(|(dataset, list)| format!("{dataset} {}", list.sha256))
        .collect();
    lists.sort_unstable();
    lists
}

/// A pointer to the lists `a1` of lands and `u1` of units, in the edition `e1`.
fn first() -> Pointer {
    Pointer::default()
        .with("e1", "land", name("a1"), hour(0))
        .with("e1", "unit", name("u1"), hour(0))
        .switched(hour(0))
}

#[test]
fn a_list_that_stepped_down_is_named_for_a_day_and_the_last_of_its_dataset_longer() {
    let pointer =
        first()
            .with("e1", "land", name("a2"), hour(1))
            .with("e1", "land", name("a3"), hour(2));
    assert_eq!(pointer.edition.datasets["land"].list, name("a3"));
    assert_eq!(
        named(&pointer),
        ["land a1", "land a2", "land a3", "unit u1"]
    );

    let back = pointer.clone().with("e1", "land", name("a2"), hour(3));
    assert_eq!(back.edition.datasets["land"].list, name("a2"));
    let former: Vec<_> = back.former.iter().map(|former| &former.list).collect();
    assert_eq!(former, [&name("a1"), &name("a3")], "a2 is in service again");

    // The day after, by the move of another dataset.
    let pointer = pointer.with("e1", "unit", name("u2"), hour(26));
    assert_eq!(
        named(&pointer),
        ["land a2", "land a3", "unit u1", "unit u2"]
    );
    assert_eq!(pointer.former[0].until, hour(2));

    assert_eq!(
        pointer.clone().with("e1", "unit", name("u2"), hour(27)),
        pointer,
        "the same list again is no step"
    );
}

#[test]
fn what_is_built_for_another_edition_comes_into_service_at_once() {
    let first = first();
    assert_eq!(first.edition.edition, "e1");
    assert_eq!((&first.next, first.former.len()), (&None, 0));

    let building = first.clone().with("e2", "land", name("b1"), hour(1));
    assert_eq!(building.edition, first.edition, "what is read stays");
    assert_eq!(building.list_of("e1", "land"), Some(&name("a1")));
    assert_eq!(building.list_of("e2", "land"), Some(&name("b1")));
    assert_eq!(building.list_of("e2", "unit"), Some(&name("u1")));
    assert_eq!(building.list_of("e2", "other"), None);
    assert!(building.names("e1") && building.names("e2") && !building.names("e3"));
    assert_eq!(named(&building), ["land a1", "land b1", "unit u1"]);

    let another = building.clone().with("e3", "unit", name("c1"), hour(2));
    assert_eq!(another.list_of("e3", "land"), Some(&name("a1")));
    assert_eq!(named(&another), ["land a1", "unit c1", "unit u1"]);

    let after = building.switched(hour(3));
    assert_eq!((after.edition.edition.as_str(), &after.next), ("e2", &None));
    assert_eq!(after.edition.datasets["land"].list, name("b1"));
    assert_eq!(after.edition.datasets["unit"].list, name("u1"));
    assert_eq!(named(&after), ["land a1", "land b1", "unit u1"]);
}

/// The edition `e2` in service in the place of `e1`, whose lists were `a1` and `u2`. The next day's runs gave both datasets
/// another list since.
fn second() -> Pointer {
    first()
        .with("e1", "unit", name("u2"), hour(1))
        .with("e2", "land", name("b1"), hour(2))
        .switched(hour(3))
        .with("e2", "land", name("b2"), hour(30))
        .with("e2", "unit", name("u3"), hour(60))
}

/// Who asks before the switch and who answers must mean the same lists.
#[test]
fn the_edition_to_come_is_the_one_a_switch_puts_in_service() -> anyhow::Result<()> {
    let first = first();
    assert_eq!(first.coming(), None);
    let building = |list: &str| first.clone().with("e2", "land", name(list), hour(1));
    let coming = |pointer: &Pointer| pointer.coming().context("none is being built");
    let there = coming(&building("b1"))?;
    assert_eq!(there, building("b1").switched(hour(2)).edition);

    let daily = first.clone().with("e1", "unit", name("u2"), hour(1));
    let renamed = first.clone().with("e3", "land", name("b1"), hour(1));
    let states = [
        first.edition.state(),
        there.state(),
        coming(&building("b2"))?.state(),
        daily.edition.state(),
        coming(&renamed)?.state(),
    ];
    let different: BTreeSet<&String> = states.iter().collect();
    assert_eq!(different.len(), states.len(), "{states:?}");
    assert_eq!(coming(&building("b1"))?.state(), states[1]);
    Ok(())
}

#[test]
fn a_step_back_puts_the_edition_before_in_service_as_it_was() -> anyhow::Result<()> {
    let left = second();
    let back = left.clone().back_to_edition("e1", hour(61))?;
    assert_eq!(back.edition.edition, "e1");
    assert_eq!(back.edition.datasets["land"].list, name("a1"));
    let unit = &back.edition.datasets["unit"];
    assert_eq!(unit.list, name("u3"), "the other edition did not change it");
    assert_eq!(back.list_of("e2", "land"), Some(&name("b2")));

    assert_eq!(back.clone().back_to_edition("e1", hour(62))?, back);
    assert!(left.clone().back_to_edition("e0", hour(61)).is_err());
    assert!(first().back_to_edition("e0", hour(61)).is_err());

    let again = back.let_go().switched(hour(63));
    assert_eq!(again.edition, left.edition, "what was left comes again");

    let soon = first()
        .with("e1", "unit", name("u2"), hour(1))
        .with("e2", "land", name("b1"), hour(2))
        .switched(hour(3))
        .back_to_edition("e1", hour(4))?;
    assert_eq!(soon.edition.datasets["unit"].list, name("u2"), "not u1");

    // The lands of the edition before are being built anew.
    let anew = left.clone().with("e1", "unit", name("d1"), hour(60));
    let back = anew.back_to_edition("e1", hour(61))?;
    assert_eq!(back.list_of("e1", "unit"), Some(&name("u3")));
    assert_eq!(back.list_of("e2", "land"), Some(&name("b2")));

    let third = left.with("e3", "unit", name("c1"), hour(60));
    let back = third.back_to_edition("e1", hour(61))?;
    assert_eq!(back.edition.datasets["land"].list, name("a1"));
    assert_eq!(back.list_of("e3", "unit"), Some(&name("c1")));
    Ok(())
}

#[test]
fn the_lists_of_the_edition_before_are_named_until_the_next_one() {
    let later = second().with("e2", "unit", name("u4"), hour(100));
    let there = ["land a1", "land b1", "land b2", "unit u3", "unit u4"];
    assert_eq!(named(&later), there, "b1 is the last of its dataset");

    let next = later.with("e3", "land", name("c1"), hour(101));
    let next = next
        .switched(hour(102))
        .with("e3", "unit", name("u5"), hour(200));
    assert_eq!(named(&next), ["land b2", "land c1", "unit u4", "unit u5"]);
}

#[test]
fn a_dataset_alone_steps_back_to_a_list_of_the_same_edition() -> anyhow::Result<()> {
    let day = second();
    let back = day.clone().back_to_list("land", &name("b1"), hour(61))?;
    assert_eq!(back.edition.edition, "e2");
    assert_eq!(back.edition.datasets["land"].list, name("b1"));
    assert_eq!(back.edition.datasets["unit"], day.edition.datasets["unit"]);
    assert_eq!(back.taken_back, BTreeSet::from(["land".to_owned()]));
    assert_eq!(
        back.clone().back_to_list("land", &name("b1"), hour(62))?,
        back
    );

    let forward = back.let_go().back_to_list("land", &name("b2"), hour(62))?;
    assert_eq!(forward.edition, day.edition);
    for (dataset, list) in [("land", "a1"), ("land", "zz"), ("unit", "b1")] {
        let back = day.clone().back_to_list(dataset, &name(list), hour(61));
        assert!(back.is_err(), "{dataset} {list}");
    }
    Ok(())
}

#[test]
fn a_dataset_that_is_gone_is_in_no_edition_and_its_lists_are_named_for_a_day() -> anyhow::Result<()>
{
    let day = second().with("e3", "unit", name("c1"), hour(60));
    let day = day.back_to_list("unit", &name("u2"), hour(61))?;
    let gone = |dataset: &str, _: &Name| dataset == "unit";

    let after = day.without(gone, hour(62));
    assert!(after.edition.datasets.keys().eq(["land"]));
    assert_eq!(after.list_of("e3", "unit"), None);
    assert!(after.taken_back.is_empty(), "it holds no edition back");
    let there = ["land a1", "land b1", "land b2", "unit u2", "unit u3"];
    assert_eq!(named(&after), there);
    assert_eq!(after.clone().without(gone, hour(62)), after);

    let next_day = after.without(gone, hour(86));
    assert_eq!(named(&next_day), there[..3], "the last of it goes too");
    Ok(())
}

#[test]
fn a_reader_sees_of_the_pointer_what_is_in_service_alone() -> anyhow::Result<()> {
    let before = first();
    let after = before.clone().with("e2", "land", name("b1"), hour(1)).with(
        "e2",
        "land",
        name("b2"),
        hour(2),
    );
    let read = |pointer: &Pointer| -> anyhow::Result<Edition> {
        Ok(serde_json::from_str(&serde_json::to_string(pointer)?)?)
    };
    assert_ne!(before, after);
    assert_eq!(read(&before)?, read(&after)?);
    assert_eq!(read(&after)?, after.edition);
    let written = serde_json::to_string(&after)?;
    assert_eq!(serde_json::from_str::<Pointer>(&written)?, after);
    Ok(())
}

#[test]
fn everything_lies_under_one_prefix_and_no_two_runs_write_one_name() {
    assert_eq!(EDITION_KEY, "serving/edition.json");
    assert_eq!(
        file_key("land", &name("ab")),
        "serving/land/files/ab-0a1b2c3d"
    );
    assert_eq!(
        list_key("land", &name("ab")),
        "serving/land/lists/ab-0a1b2c3d.json"
    );
    let (one, other) = (Name::of(b"same", "r1"), Name::of(b"same", "r2"));
    assert_eq!(one.sha256, other.sha256);
    assert_ne!(file_key("land", &one), file_key("land", &other));
}

#[test]
fn a_dataset_is_known_by_where_its_files_and_lists_lie_and_by_nothing_else() {
    let name = Name::of(b"rows", RUN);
    for key in [file_key("land", &name), list_key("land", &name)] {
        assert_eq!(dataset_of(&key), Some("land"));
    }
    let others = [
        EDITION_KEY.to_owned(),
        "serving/land/packs/99.bin".to_owned(),
        "serving/land/files/no-name".to_owned(),
        format!("serving/land/lists/{name}"),
        format!("serving/land/of/files/{name}"),
        format!("tables/land/files/{name}"),
    ];
    for key in others {
        assert_eq!(dataset_of(&key), None, "{key}");
    }
}

#[test]
fn a_name_is_read_as_it_is_written_and_nothing_else_is_one() -> anyhow::Result<()> {
    let name = Name::of(b"rows", "0a1b2c3d");
    assert_eq!(name.to_string().parse::<Name>()?, name);

    let sha256 = &name.sha256;
    for other in [
        String::new(),
        sha256.clone(),
        format!("{sha256}-"),
        format!("{}-0a", &sha256[1..]),
        format!("0{sha256}-0a"),
        format!("{}-0a", sha256.to_uppercase()),
        format!("{sha256}-0a/../lists"),
        format!("{sha256}-.."),
        format!("{sha256}/0a"),
    ] {
        assert!(other.parse::<Name>().is_err(), "{other}");
    }
    Ok(())
}
