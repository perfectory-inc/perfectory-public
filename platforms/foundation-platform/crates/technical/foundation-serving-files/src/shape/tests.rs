use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Context as _;
use arrow_array::{ArrayRef, Int64Array, RecordBatch, StringArray};
use bytes::Bytes;
use parquet::file::metadata::{PageIndexPolicy, ParquetMetaData, ParquetMetaDataPushDecoder};
use parquet::DecodeResult;
use serde_json::json;

use super::{
    file_key, file_of, files_of, list_key, Edition, FileLine, List, Name, EDITION_KEY, KEYS_A_FILE,
};
use crate::synthetic::{lands, rows, RUN};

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
fn a_list_tells_where_its_rows_come_from_once_for_all_of_them() -> anyhow::Result<()> {
    let list: List = serde_json::from_value(json!({
        "files": [
            {"first_key": "a", "last_key": "b", "name": {"sha256": "ff", "run": RUN}, "bytes": 10, "tail_bytes": 4},
        ],
        "facts": {
            "energy": {"sources": [{"name": "건물에너지", "as_of": {"99": "2026-09"}}]},
            "ownership": {
                "sources": [{"name": "토지소유정보", "as_of": {"99": "2026-11-20"}}],
                "other_sources": [{"name": "토지(임야)대장", "as_of": {}}],
                "every_parcel": true,
                "closed_revision": 7,
            },
        },
    }))?;

    assert_eq!(list.files(), [line("a", "b")]);
    let (energy, ownership) = (&list.facts()["energy"], &list.facts()["ownership"]);
    assert_eq!(energy.sources[0].as_of["99"], "2026-09");
    assert!(energy.other_sources.is_empty() && !energy.every_parcel && energy.closed_revision == 0);
    assert_eq!(ownership.other_sources[0].name, "토지(임야)대장");
    assert!(ownership.every_parcel && ownership.closed_revision == 7);
    assert_eq!(
        serde_json::from_value::<List>(serde_json::to_value(&list)?)?,
        list
    );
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

#[test]
fn everything_lies_under_one_prefix_and_no_two_runs_write_one_name() {
    assert_eq!(EDITION_KEY, "serving/edition.json");
    assert_eq!(
        file_key("land", &name("ab")),
        "serving/land/files/ab-0a1b2c3d.parquet"
    );
    assert_eq!(
        list_key("land", &name("ab")),
        "serving/land/lists/ab-0a1b2c3d.json"
    );
    let (one, other) = (Name::of(b"same", "r1"), Name::of(b"same", "r2"));
    assert_eq!(one.sha256, other.sha256);
    assert_ne!(file_key("land", &one), file_key("land", &other));
}
