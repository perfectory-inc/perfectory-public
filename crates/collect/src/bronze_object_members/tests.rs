use std::{
    collections::HashMap,
    io::{Cursor, Read, Write},
    sync::atomic::{AtomicU32, Ordering},
};

use chrono::{NaiveDate, NaiveDateTime};
use zip::{write::SimpleFileOptions, CompressionMethod, ZipArchive, ZipWriter};

use super::zip_directory::TAIL_BYTES;
use super::*;

/// Objects held in memory, read by exact ranges like R2 answers them.
#[derive(Default)]
struct MemoryObjects {
    held: HashMap<String, Vec<u8>>,
    asked: AtomicU32,
}

#[async_trait]
impl ObjectRanges for MemoryObjects {
    async fn read(&self, key: &str, start: u64, end: u64) -> anyhow::Result<Vec<u8>> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let object = self
            .held
            .get(key)
            .ok_or_else(|| anyhow::anyhow!("NoSuchKey {key}"))?;
        anyhow::ensure!(end <= object.len() as u64, "InvalidRange {start}..{end}");
        Ok(object[start as usize..end as usize].to_vec())
    }
}

fn single(key: &str, bytes: Vec<u8>) -> MemoryObjects {
    MemoryObjects {
        held: HashMap::from([(key.to_owned(), bytes)]),
        ..MemoryObjects::default()
    }
}

/// What `bytes` turned out to be, and the requests that took.
async fn measure_bytes(bytes: Vec<u8>) -> (Outcome, u32) {
    let size = bytes.len() as u64;
    let object = single("o.zip", bytes);
    let outcome = measure(&object, "o.zip", size).await;
    (outcome, object.asked.into_inner())
}

fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(year, month, day)
        .and_then(|date| date.and_hms_opt(hour, minute, second))
        .unwrap()
}

/// An archive written by the `zip` crate.
fn crate_zip(
    entries: &[(&str, Vec<u8>, CompressionMethod)],
    zip64_comment: Option<String>,
) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let time = zip::DateTime::from_date_and_time(2024, 5, 6, 7, 8, 10).unwrap();
    for (name, body, method) in entries {
        let options = SimpleFileOptions::default()
            .compression_method(*method)
            .last_modified_time(time);
        if name.ends_with('/') {
            writer.add_directory(*name, options).unwrap();
        } else {
            writer.start_file(*name, options).unwrap();
            writer.write_all(body).unwrap();
        }
    }
    if let Some(comment) = zip64_comment {
        writer.set_raw_zip64_extensible_data_sector(comment.into_bytes().into_boxed_slice());
    }
    writer.finish().unwrap().into_inner()
}

/// What the `zip` crate itself reads from the same bytes: (name, modified).
fn crate_reading(bytes: &[u8]) -> Vec<(String, Option<NaiveDateTime>)> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..archive.len())
        .map(|index| {
            let file = archive.by_index_raw(index).unwrap();
            let modified = file.last_modified().map(|time| {
                at(
                    i32::from(time.year()),
                    u32::from(time.month()),
                    u32::from(time.day()),
                    u32::from(time.hour()),
                    u32::from(time.minute()),
                    u32::from(time.second()),
                )
            });
            (file.name().unwrap().into_owned(), modified)
        })
        .collect()
}

fn our_reading(outcome: Outcome) -> Vec<(String, Option<NaiveDateTime>)> {
    let Outcome::Zip(members) = outcome else {
        panic!("expected a ZIP, got {outcome:?}");
    };
    members
        .into_iter()
        .map(|member| (member.name, member.modified))
        .collect()
}

#[tokio::test]
async fn a_small_zip_is_read_in_one_request_and_agrees_with_the_zip_crate() {
    let bytes = crate_zip(
        &[
            ("table/", Vec::new(), CompressionMethod::Stored),
            (
                "table/first.csv",
                b"a,b\n1,2\n".repeat(50),
                CompressionMethod::Deflated,
            ),
            ("시험자료.csv", b"plain".to_vec(), CompressionMethod::Stored),
        ],
        None,
    );
    let (outcome, requests) = measure_bytes(bytes.clone()).await;
    assert_eq!(requests, 1);
    assert_eq!(our_reading(outcome), crate_reading(&bytes));
}

#[tokio::test]
async fn a_directory_beyond_the_tail_costs_exactly_one_more_request() {
    let entries: Vec<_> = (0..3_000)
        .map(|n| {
            (
                format!("part/{n:05}-{}.txt", "x".repeat(60)),
                Vec::new(),
                CompressionMethod::Stored,
            )
        })
        .collect();
    let named: Vec<_> = entries
        .iter()
        .map(|(n, b, m)| (n.as_str(), b.clone(), *m))
        .collect();
    let bytes = crate_zip(&named, None);
    assert!(
        bytes.len() as u64 > 2 * TAIL_BYTES,
        "the directory must not fit in the tail"
    );
    let (outcome, requests) = measure_bytes(bytes.clone()).await;
    assert_eq!(requests, 2);
    assert_eq!(our_reading(outcome), crate_reading(&bytes));
}

#[tokio::test]
async fn a_zip64_end_record_far_before_the_tail_is_followed() {
    // A ZIP64 end record with a 200 KB extensible sector puts the record and the directory
    // before the tail: tail, ZIP64 record, directory.
    let bytes = crate_zip(
        &[("only.csv", b"1\n".to_vec(), CompressionMethod::Stored)],
        Some("z".repeat(200_000)),
    );
    let (outcome, requests) = measure_bytes(bytes.clone()).await;
    assert_eq!(our_reading(outcome), crate_reading(&bytes));
    assert_eq!(requests, 3);
}

/// One central directory entry for a hand-built archive.
struct Entry {
    name: Vec<u8>,
    extra: Vec<u8>,
    date: u16,
    time: u16,
}

impl Entry {
    fn named(name: &[u8]) -> Self {
        Self {
            name: name.to_vec(),
            extra: Vec::new(),
            date: (44 << 9) | (5 << 5) | 6,
            time: (7 << 11) | (8 << 5) | 5,
        }
    }
}

fn extra_block(id: u16, data: &[u8]) -> Vec<u8> {
    let mut block = id.to_le_bytes().to_vec();
    block.extend_from_slice(&u16::try_from(data.len()).unwrap().to_le_bytes());
    block.extend_from_slice(data);
    block
}

/// A ZIP whose local headers are replaced by a few bytes: the directory reader never looks at
/// them. With `zip64`, every 32-bit field of the end record is saturated and the counts live in
/// the ZIP64 end record, as a writer of a multi-gigabyte archive leaves them.
fn handmade(entries: &[Entry], zip64: bool) -> Vec<u8> {
    let mut bytes = b"DATA".to_vec();
    let directory_start = bytes.len() as u64;
    for entry in entries {
        bytes.extend_from_slice(b"PK\x01\x02");
        bytes.extend_from_slice(&[45, 3, 45, 0]);
        // Flags and compression method.
        bytes.extend_from_slice(&[0; 4]);
        bytes.extend_from_slice(&entry.time.to_le_bytes());
        bytes.extend_from_slice(&entry.date.to_le_bytes());
        // CRC and both sizes.
        bytes.extend_from_slice(&[0; 12]);
        bytes.extend_from_slice(&u16::try_from(entry.name.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(&u16::try_from(entry.extra.len()).unwrap().to_le_bytes());
        // Comment length, disk, internal and external attributes; then the local header offset.
        bytes.extend_from_slice(&[0; 10]);
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&entry.name);
        bytes.extend_from_slice(&entry.extra);
    }
    let directory_size = bytes.len() as u64 - directory_start;
    let count = entries.len() as u64;
    if zip64 {
        let record = bytes.len() as u64;
        bytes.extend_from_slice(b"PK\x06\x06");
        bytes.extend_from_slice(&44_u64.to_le_bytes());
        bytes.extend_from_slice(&[45, 3, 45, 0]);
        bytes.extend_from_slice(&[0; 8]);
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&count.to_le_bytes());
        bytes.extend_from_slice(&directory_size.to_le_bytes());
        bytes.extend_from_slice(&directory_start.to_le_bytes());
        bytes.extend_from_slice(b"PK\x06\x07");
        bytes.extend_from_slice(&0_u32.to_le_bytes());
        bytes.extend_from_slice(&record.to_le_bytes());
        bytes.extend_from_slice(&1_u32.to_le_bytes());
    }
    bytes.extend_from_slice(b"PK\x05\x06");
    bytes.extend_from_slice(&[0; 4]);
    let (short_count, size, offset) = if zip64 {
        (u16::MAX, u32::MAX, u32::MAX)
    } else {
        (
            u16::try_from(count).unwrap(),
            u32::try_from(directory_size).unwrap(),
            u32::try_from(directory_start).unwrap(),
        )
    };
    bytes.extend_from_slice(&short_count.to_le_bytes());
    bytes.extend_from_slice(&short_count.to_le_bytes());
    bytes.extend_from_slice(&size.to_le_bytes());
    bytes.extend_from_slice(&offset.to_le_bytes());
    bytes.extend_from_slice(&0_u16.to_le_bytes());
    bytes
}

/// A ZIP may repeat a name; each directory entry is its own member (why no ZIP crate
/// reads the directory, `zip` 9 keeps one entry per name).
#[tokio::test]
async fn a_repeated_name_is_two_members() {
    let twice = [Entry::named(b"part.csv"), Entry::named(b"part.csv")];
    let dated = Some(at(2024, 5, 6, 7, 8, 10));
    for zip64 in [false, true] {
        let (outcome, requests) = measure_bytes(handmade(&twice, zip64)).await;
        assert_eq!(requests, 1);
        let part = ("part.csv".to_owned(), dated);
        assert_eq!(our_reading(outcome), [part.clone(), part]);
    }
}

#[tokio::test]
async fn a_korean_name_without_the_flag_is_read_as_cp949() {
    let (raw, _, unmappable) = encoding_rs::EUC_KR.encode("시험자료_합계.csv");
    assert!(!unmappable);
    let (outcome, _) = measure_bytes(handmade(&[Entry::named(&raw)], false)).await;
    assert_eq!(our_reading(outcome)[0].0, "시험자료_합계.csv");
}

#[tokio::test]
async fn a_matching_unicode_path_field_names_the_member() {
    let mut crc = flate2::Crc::new();
    crc.update(b"legacy.csv");
    let mut data = vec![1];
    data.extend_from_slice(&crc.sum().to_le_bytes());
    data.extend_from_slice("새이름.csv".as_bytes());
    let mut matching = Entry::named(b"legacy.csv");
    matching.extra = extra_block(0x7075, &data);
    let mut stale = Entry::named(b"renamed.csv");
    stale.extra = extra_block(0x7075, &data);
    let (outcome, _) = measure_bytes(handmade(&[matching, stale], false)).await;
    let read = our_reading(outcome);
    let names: Vec<&str> = read.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names, ["새이름.csv", "renamed.csv"]);
}

#[tokio::test]
async fn a_zero_dos_date_is_no_date() {
    let mut entry = Entry::named(b"undated.csv");
    entry.date = 0;
    let (outcome, _) = measure_bytes(handmade(&[entry], false)).await;
    assert_eq!(our_reading(outcome)[0].1, None);
}

#[tokio::test]
async fn an_object_that_is_not_a_zip_is_recorded_as_such() {
    let (outcome, requests) = measure_bytes(b"pnu,price\n".repeat(20_000)).await;
    assert!(matches!(outcome, Outcome::NotZip(_)), "{outcome:?}");
    assert_eq!(requests, 1, "only the tail is read, never the whole object");
    let (outcome, requests) = measure_bytes(Vec::new()).await;
    assert!(matches!(outcome, Outcome::NotZip(_)), "{outcome:?}");
    assert_eq!(requests, 0);
    let (outcome, _) = measure_bytes(b"PK\x03\x04".to_vec()).await;
    assert!(matches!(outcome, Outcome::NotZip(_)), "{outcome:?}");
}

#[tokio::test]
async fn a_directory_shorter_than_its_count_is_unreadable() {
    let mut bytes = crate_zip(&[("a.csv", b"1".to_vec(), CompressionMethod::Stored)], None);
    let end = bytes.len() - 22;
    assert_eq!(&bytes[end..end + 4], b"PK\x05\x06");
    for field in [end + 8, end + 10] {
        bytes[field..field + 2].copy_from_slice(&2_u16.to_le_bytes());
    }
    let (outcome, _) = measure_bytes(bytes).await;
    assert!(matches!(outcome, Outcome::Unreadable(_)), "{outcome:?}");
}

#[tokio::test]
async fn an_unreadable_object_fails_rather_than_settles() {
    let bytes = crate_zip(&[("a.csv", b"1".to_vec(), CompressionMethod::Stored)], None);
    let outcome = measure(&MemoryObjects::default(), "gone.zip", 100).await;
    assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
    // The record says more bytes than the object has.
    let size = bytes.len() as u64 + 10;
    let outcome = measure(&single("o.zip", bytes), "o.zip", size).await;
    assert!(matches!(outcome, Outcome::Failed(_)), "{outcome:?}");
}

#[test]
fn the_tail_window_holds_every_end_record() {
    assert_eq!(zip_directory::tail_range(10), (0, 10));
    assert_eq!(
        zip_directory::tail_range(TAIL_BYTES * 3),
        (TAIL_BYTES * 2, TAIL_BYTES * 3)
    );
}

#[test]
fn a_zip64_pointer_outside_the_bytes_read_asks_for_the_record() {
    let bytes = handmade(&[Entry::named(b"a.csv")], true);
    let size = bytes.len() as u64;
    // Read only the locator and end record: the ZIP64 record is before them.
    let tail_start = size - 42;
    let verdict = zip_directory::read_tail(&bytes[tail_start as usize..], tail_start, size);
    let Tail::Zip64EndAt { offset } = verdict else {
        panic!("{verdict:?}")
    };
    let record = &bytes[offset as usize..offset as usize + 56];
    assert!(matches!(
        zip_directory::read_zip64_end(record, offset),
        Tail::Directory(directory) if directory.entries == 1 && directory.start == 4
    ));
}

/// Security audit run-1 §5.2: a locator whose ZIP64 end-record offset is within 56 of 2^64
/// wrapped `offset + 56` and panicked on the slice, aborting every measurement run that picked
/// the object. Every offset, near the locator or near the top of a u64, is now unreadable.
#[test]
fn a_zip64_locator_offset_that_would_overflow_is_unreadable_not_a_panic() {
    let near_top = (0..=64).map(|below| u64::MAX - below);
    for zip64_end in (0..=200).chain(near_top).chain([u64::MAX / 2]) {
        for disks in [0_u32, 1] {
            let mut tail = vec![0_u8; 100];
            tail[58..62].copy_from_slice(b"PK\x06\x07");
            tail[66..74].copy_from_slice(&zip64_end.to_le_bytes());
            tail[74..78].copy_from_slice(&disks.to_le_bytes());
            tail[78..82].copy_from_slice(b"PK\x05\x06");
            let verdict = zip_directory::read_tail(&tail, 0, 100);
            assert!(
                matches!(verdict, Tail::Unreadable(_)),
                "offset {zip64_end}, {disks} disks: {verdict:?}"
            );
        }
    }
}

/// Keeps the in-test archive reader honest: the bytes the crate wrote are a ZIP it can open.
#[test]
fn the_crate_reads_back_its_own_zip64_archive() {
    let bytes = crate_zip(
        &[("only.csv", b"1\n".to_vec(), CompressionMethod::Stored)],
        Some("z".repeat(10)),
    );
    let mut archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut body = String::new();
    archive
        .by_index(0)
        .unwrap()
        .read_to_string(&mut body)
        .unwrap();
    assert_eq!(body, "1\n");
}

mod postgres {
    use super::*;
    use foundation_disposable_database::{login, run_in_production_database, TestResult};

    /// Writes down that `source` gave the file at `key`.
    async fn came(tables: &PgPool, source: &str, key: &str, bytes: usize) -> TestResult {
        sqlx::query(
            "INSERT INTO collect.received (source, record, line, object_key, sha256, bytes, content_type, collected_at, landed_at)
             VALUES ($1, $2, 1, $2, repeat('0', 64), $3, 'application/zip', now(), now())",
        )
        .bind(source)
        .bind(key)
        .bind(i64::try_from(bytes)?)
        .execute(tables)
        .await?;
        Ok(())
    }

    #[tokio::test]
    #[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
    async fn a_file_is_read_once_and_one_that_did_not_come_again() -> TestResult {
        run_in_production_database("bronze_object_members", |admin| async move {
            let tables = login(&admin, "foundation_api").await?;
            let archive = crate_zip(
                &[
                    ("a.csv", b"1".to_vec(), CompressionMethod::Stored),
                    ("b.csv", b"2".to_vec(), CompressionMethod::Deflated),
                ],
                None,
            );
            // A source's other files are read too and settle as not a ZIP.
            let mut objects = MemoryObjects {
                held: HashMap::from([
                    ("bronze/a.zip".to_owned(), archive.clone()),
                    ("bronze/plain.csv".to_owned(), b"x,y\n1".to_vec()),
                    ("bronze/other.zip".to_owned(), archive.clone()),
                ]),
                ..MemoryObjects::default()
            };
            came(&tables, "testsrc__archive", "bronze/a.zip", archive.len()).await?;
            came(&tables, "testsrc__archive", "bronze/plain.csv", 5).await?;
            came(
                &tables,
                "testsrc__archive",
                "bronze/late.zip",
                archive.len(),
            )
            .await?;
            came(
                &tables,
                "othersrc__archive",
                "bronze/other.zip",
                archive.len(),
            )
            .await?;
            let sources = BTreeSet::from(["testsrc__archive".to_owned()]);

            let first = read_new(&tables, &objects, &sources).await?;
            let counted = |selected, zip, members, failed| Summary {
                selected,
                zip,
                members,
                failed,
            };
            assert_eq!(first, counted(3, 1, 2, 1));
            objects.held.insert("bronze/late.zip".to_owned(), archive);
            let second = read_new(&tables, &objects, &sources).await?;
            assert_eq!(second, counted(1, 1, 2, 0));
            assert_eq!(
                read_new(&tables, &objects, &sources).await?,
                counted(0, 0, 0, 0)
            );

            let kept: Vec<(String, String, Option<Vec<String>>)> = sqlx::query_as(
                "SELECT object_key, outcome, members FROM collect.zip ORDER BY object_key",
            )
            .fetch_all(&tables)
            .await?;
            let names = Some(vec!["a.csv".to_owned(), "b.csv".to_owned()]);
            let zip = |key: &str| (key.to_owned(), "zip".to_owned(), names.clone());
            let plain = ("bronze/plain.csv".to_owned(), "not_zip".to_owned(), None);
            assert_eq!(kept, [zip("bronze/a.zip"), zip("bronze/late.zip"), plain]);

            for statement in [
                "UPDATE collect.zip SET detail = 'x'",
                "DELETE FROM collect.zip",
            ] {
                let refused = sqlx::query(statement).execute(&tables).await;
                assert!(refused.is_err(), "{statement}");
            }
            Ok(())
        })
        .await
    }
}
