use std::sync::atomic::AtomicUsize;

use async_trait::async_trait;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_outbox::FileObjectStorage;

use super::*;
use crate::bronze_line_objects::gzipped;

/// A store on the disk that gives back only so many objects.
struct Store {
    files: FileObjectStorage,
    gives: AtomicUsize,
    _root: tempfile::TempDir,
}

impl Store {
    fn giving(objects: usize) -> anyhow::Result<Self> {
        let root = tempfile::tempdir()?;
        Ok(Self {
            files: FileObjectStorage::new(root.path())?,
            gives: AtomicUsize::new(objects),
            _root: root,
        })
    }
}

#[async_trait]
impl ObjectStorageService for Store {
    async fn put_object(&self, request: PutObjectRequest) -> Result<(), PublishError> {
        self.files.put_object(request).await
    }

    async fn read_object_sha256(&self, key: &str) -> Result<Option<String>, PublishError> {
        self.files.read_object_sha256(key).await
    }

    async fn read_object_bytes(&self, key: &str) -> Result<Vec<u8>, PublishError> {
        let give = |left: usize| left.checked_sub(1);
        if self
            .gives
            .try_update(Ordering::AcqRel, Ordering::Acquire, give)
            .is_err()
        {
            return Err(PublishError::Infrastructure(format!("{key} is not given")));
        }
        self.files.read_object_bytes(key).await
    }

    async fn list_keys_after(
        &self,
        prefix: &str,
        after: &str,
    ) -> Result<Vec<String>, PublishError> {
        self.files.list_keys_after(prefix, after).await
    }
}

/// How often each item was named, over the files before: only reading them in turn gives it.
fn told(
    seen: &Seen,
    lines: &mut dyn Iterator<Item = anyhow::Result<JsonValue>>,
) -> anyhow::Result<BTreeMap<String, String>> {
    let mut told = BTreeMap::new();
    for line in lines {
        let item = line?["item"].as_str().context("item")?.to_owned();
        let before = told.get(&item).map(String::as_str).or(seen.get(&item));
        let before: u32 = before.map_or(Ok(0), str::parse)?;
        told.insert(item, (before + 1).to_string());
    }
    Ok(told)
}

/// Each item is told by how often it was named.
const COUNTED: Rule = Rule { told, version: 1 };

/// Its files say nothing of any item, and are counted all the same.
const SILENT: Rule = Rule {
    told: |_, _| Ok(BTreeMap::new()),
    ..COUNTED
};

/// The two made-up sources: files that are each one item, and files of many answers.
const FILES: (&str, Option<Rule>) = ("test__files", None);
const ANSWERS: (&str, Option<Rule>) = ("test__answers", Some(COUNTED));

fn ledger<'a>(
    (source, rule): (&str, Option<Rule>),
    storage: &'a dyn ObjectStorageService,
    tables: Option<&PgPool>,
    day: i64,
) -> Ledger<'a> {
    Ledger {
        source: source.to_owned(),
        storage,
        tables: tables.cloned(),
        rule,
        at: DateTime::UNIX_EPOCH + TimeDelta::days(day),
    }
}

/// A file as its provider calls it.
fn came(source: &str, item: Option<&str>, bytes: &[u8]) -> Came {
    let sha256 = String::from(Sha256Hex::of(bytes));
    Came {
        item: item.map(str::to_owned),
        key: format!("bronze/source={source}/{source}--sha256-{sha256}.bin"),
        content_type: "application/octet-stream".to_owned(),
        day: None,
        said: json!({"operation": source, "edition_title": null}),
    }
}

fn answers(items: &[&str]) -> anyhow::Result<Vec<u8>> {
    let lines = items
        .iter()
        .map(|item| json!({"item": item}).to_string())
        .collect::<Vec<_>>();
    gzipped(&lines)
}

/// Four days of both: a file that changed and came back and a word beside it, and answers that name `B` every day.
async fn four_days(
    storage: &dyn ObjectStorageService,
    tables: Option<&PgPool>,
) -> anyhow::Result<()> {
    let given: [(&[u8], &[&str]); 4] = [
        (b"a", &["A", "B"]),
        (b"b", &["B", "C"]),
        (b"a", &["B", "D"]),
        (b"a", &["B", "A"]),
    ];
    for (day, (file, items)) in (0..).zip(given) {
        let files = ledger(FILES, storage, tables, day);
        files.open().await?;
        let landed = files.land(came(FILES.0, Some("FILE"), file), file.to_vec());
        // Without the tables only the store says whether it is new, and it held `a` all along.
        let days_of_new = if tables.is_some() { 3 } else { 2 };
        assert_eq!(landed.await?.new, day < days_of_new, "day {day}");
        files.note("asked-until", &day.to_string()).await?;

        let counted = ledger(ANSWERS, storage, tables, day);
        counted.open().await?;
        let object = answers(items)?;
        let landed = counted.land(came(ANSWERS.0, None, &object), object).await?;
        assert!(landed.new, "day {day}");
    }
    Ok(())
}

/// Every row of `from`, in the order the names of the records give.
async fn rows(admin: &PgPool, columns: &str, from: &str) -> TestResult<Vec<String>> {
    let rows = format!(
        "SELECT concat_ws(' ', {columns}) FROM collect.{from} ORDER BY source, record, line, 1"
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(rows.as_str()))
        .fetch_all(admin)
        .await?)
}

/// What a run and a load are told, without the names of the records.
async fn as_told(admin: &PgPool) -> TestResult<[Vec<String>; 2]> {
    Ok([
        rows(admin, "source, item, now, at", "known").await?,
        rows(admin, "source, item, object_key, collected_at", "landed").await?,
    ])
}

/// Both tables and the view, whole.
pub(super) async fn whole(admin: &PgPool) -> TestResult<[Vec<String>; 3]> {
    Ok([
        rows(admin, "to_jsonb(received)", "received").await?,
        rows(admin, "to_jsonb(known)", "known").await?,
        rows(admin, "to_jsonb(landed)", "landed").await?,
    ])
}

pub(super) async fn emptied(admin: &PgPool) -> TestResult {
    sqlx::raw_sql("TRUNCATE collect.received, collect.known")
        .execute(admin)
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn the_records_alone_make_the_tables_again() -> TestResult {
    run_in_production_database("received_again", |admin| async move {
        let tables = login(&admin, "foundation_api").await?;
        // The runs themselves read nothing back.
        let store = Store::giving(0)?;
        four_days(&store, Some(&tables)).await?;
        let known = rows(&admin, "item, now", "known").await?;
        assert_eq!(known.len(), 6);
        assert!(known.contains(&"B 4".to_owned()), "{known:?}");
        assert!(known.contains(&"asked-until 3".to_owned()), "{known:?}");
        let seen = ledger(FILES, &store, Some(&tables), 9).open().await?;
        assert_eq!(seen.get("FILE"), Some(Sha256Hex::of(b"a").as_str()));
        // It came back on the third day, and the fourth gave the same.
        assert_eq!(seen.last_landed(), Some("FILE"));
        let third_day = DateTime::UNIX_EPOCH + TimeDelta::days(2);
        assert_eq!(seen.last_landed_at(), Some(third_day));
        let landings: Vec<String> = sqlx::query_scalar(
            "SELECT landing FROM collect.landed WHERE source = $1 ORDER BY record",
        )
        .bind(FILES.0)
        .fetch_all(&admin)
        .await?;
        let [first, _, third] = landings.as_slice() else {
            return Err(format!("{landings:?}").into());
        };
        assert!(third.starts_with(&format!("{first}#")), "{landings:?}");

        let written = whole(&admin).await?;
        assert_eq!(written.each_ref().map(Vec::len), [12, 6, 7]);
        emptied(&admin).await?;
        store.gives.store(usize::MAX, Ordering::Release);
        for source in [FILES, ANSWERS] {
            ledger(source, &store, Some(&tables), 9).open().await?;
        }
        assert_eq!(whole(&admin).await?, written);

        // So does one listing of Bronze, which knows of no rule for made-up answers; nothing is read in twice.
        emptied(&admin).await?;
        let keys = store.list_keys_after("bronze/", "bronze/").await?;
        for lacked in [12, 0] {
            let listed = keys.iter().map(String::as_str);
            assert_eq!(index(&tables, &store, listed).await?, lacked);
        }
        ledger(ANSWERS, &store, Some(&tables), 9).open().await?;
        assert_eq!(whole(&admin).await?, written);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_run_cut_anywhere_leaves_the_next_what_it_needs() -> TestResult {
    run_in_production_database("received_cut", |admin| async move {
        let tables = login(&admin, "foundation_api").await?;
        four_days(&Store::giving(0)?, Some(&tables)).await?;
        let uncut = as_told(&admin).await?;

        // Cut after each record was written: the tables hear of none of them.
        emptied(&admin).await?;
        let store = Store::giving(usize::MAX)?;
        four_days(&store, None).await?;
        assert_eq!(as_told(&admin).await?, [Vec::<String>::new(), Vec::new()]);
        ledger(FILES, &store, Some(&tables), 9).open().await?;
        // And again after two of its files were counted: four records and two files are read.
        store.gives.store(6, Ordering::Release);
        let next = ledger(ANSWERS, &store, Some(&tables), 9);
        assert!(next.open().await.is_err());
        let counted: i64 = sqlx::query_scalar("SELECT count(counted) FROM collect.received")
            .fetch_one(&admin)
            .await?;
        assert_eq!(counted, 2);
        store.gives.store(2, Ordering::Release);
        next.open().await?;
        assert_eq!(as_told(&admin).await?, uncut);

        // Cut before the record was: the file is there, and is written down as new when it comes again.
        let files = ledger(FILES, &store, Some(&tables), 9);
        let late = came(FILES.0, Some("LATE"), b"late");
        put_bytes(&store, &late.key, &late.content_type, b"late".to_vec()).await?;
        assert_eq!(files.open().await?.get("LATE"), None);
        let landed = files.land(late, b"late".to_vec()).await?;
        assert!(landed.new);
        assert_eq!(
            files.open().await?.get("LATE"),
            Some(landed.sha256.as_str())
        );
        Ok(())
    })
    .await
}

/// Two runs write at the same time, and one of them started more than a day ago.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_record_read_after_a_later_one_takes_its_own_place() -> TestResult {
    run_in_production_database("received_late", |admin| async move {
        let tables = login(&admin, "foundation_api").await?;
        let store = Store::giving(usize::MAX)?;
        for source in [FILES, ANSWERS] {
            // The first record is written and not read before the second one is.
            let slow = ledger(source, &store, None, 1);
            let quick = ledger(source, &store, Some(&tables), 30);
            let is_one_item = source.1.is_none();
            for (run, item) in [(&slow, "SLOW"), (&quick, "QUICK"), (&slow, "SLOWER")] {
                let object = answers(&[item, "BOTH"])?;
                let named = is_one_item.then_some(item);
                run.land(came(source.0, named, &object), object).await?;
            }
            if is_one_item {
                slow.note("BOTH", "slow").await?;
                quick.note("BOTH", "quick").await?;
            }
            let seen = ledger(source, &store, Some(&tables), 31).open().await?;
            let both = if is_one_item { "quick" } else { "3" };
            assert_eq!(seen.get("BOTH"), Some(both));
            for item in ["SLOW", "QUICK", "SLOWER"] {
                assert!(seen.get(item).is_some(), "{item}");
            }
        }
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_file_is_counted_once_under_each_version_of_the_rule() -> TestResult {
    run_in_production_database("received_rule", |admin| async move {
        let tables = login(&admin, "foundation_api").await?;
        let store = Store::giving(0)?;
        let silent = ledger((ANSWERS.0, Some(SILENT)), &store, Some(&tables), 1);
        for items in [["A", "B"], ["B", "C"]] {
            let object = answers(&items)?;
            silent.land(came(ANSWERS.0, None, &object), object).await?;
        }
        assert_eq!(silent.open().await?.items().count(), 0);

        // Another version reads both again, once.
        store.gives.store(2, Ordering::Release);
        let rule = Rule {
            version: 2,
            ..COUNTED
        };
        for _ in 0..2 {
            let seen = ledger((ANSWERS.0, Some(rule)), &store, Some(&tables), 2)
                .open()
                .await?;
            let items: Vec<_> = seen.items().map(|(item, now, _)| (item, now)).collect();
            assert_eq!(items, [("A", "1"), ("B", "2"), ("C", "1")]);
        }
        Ok(())
    })
    .await
}

/// What a run left behind when it was cut between a file and its record.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_file_without_a_record_is_given_one_in_its_own_place() -> TestResult {
    run_in_production_database("received_untold", |admin| async move {
        let tables = login(&admin, "foundation_api").await?;
        let store = Store::giving(usize::MAX)?;
        let day = |day| DateTime::UNIX_EPOCH + TimeDelta::days(day);
        let source = ledger(FILES, &store, Some(&tables), 9);
        source
            .land(came(FILES.0, Some("FILE"), b"new"), b"new".to_vec())
            .await?;

        // An older upload of the same file, and two the store got in one moment, named without their digests.
        let old = came(FILES.0, None, b"old").key;
        let bare = ["1", "2"].map(|name| format!("bronze/source={}/{name}.zip", FILES.0));
        let mut left = Vec::new();
        for (key, body) in [(&old, "old"), (&bare[0], "one"), (&bare[1], "two")] {
            put_bytes(&store, key, "application/zip", body.into()).await?;
            left.push(Untold {
                key: key.clone(),
                bytes: 3,
                since: day(1),
                day: NaiveDate::from_ymd_opt(2099, 1, 1),
            });
        }
        tell(&tables, &store, &store.files, FILES.0, &left).await?;

        let landed =
            "object_key, sha256, bytes, collected_at = 'epoch'::timestamptz + interval '1 day', day";
        let digest = |body: &str| String::from(Sha256Hex::of(body.as_bytes()));
        let new = came(FILES.0, None, b"new").key;
        assert_eq!(
            rows(&admin, landed, "landed").await?,
            [
                format!("{old} {} 3 t 2099-01-01", digest("old")),
                format!("{} {} 3 t 2099-01-01", bare[0], digest("one")),
                format!("{} {} 3 t 2099-01-01", bare[1], digest("two")),
                format!("{new} {} 3 f", digest("new")),
            ]
        );
        // What the provider said last stands.
        let seen = source.open().await?;
        assert_eq!(seen.get("FILE"), Some(digest("new").as_str()));
        assert_eq!(seen.last_landed(), Some("FILE"));

        let held = whole(&admin).await?;
        emptied(&admin).await?;
        let keys = store.list_keys_after("bronze/", "bronze/").await?;
        index(&tables, &store, keys.iter().map(String::as_str)).await?;
        assert_eq!(whole(&admin).await?, held);
        Ok(())
    })
    .await
}

/// 130 sources and 120,000 lines, as production's: what a start asks is as much as its own source.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_start_reads_its_own_source_alone() -> TestResult {
    run_in_production_database("received_large", |admin| async move {
        // Neither table is filled from the other: that would be a reading of it whole.
        sqlx::raw_sql(
            "INSERT INTO collect.received (source, record, line, item, now, object_key, sha256, bytes, content_type, collected_at, landed_at)
             SELECT 'source_' || source, '20990101T000000000000Z-' || lpad(n::text, 4, '0'), 1, 'item_' || n, 'now', 'key_' || n,
                    repeat('0', 64), 1, 'text/csv', now(), now()
               FROM generate_series(1, 130) AS source, generate_series(1, 923) AS n;
             INSERT INTO collect.known (source, item, now, at, record, line)
             SELECT 'source_' || source, 'item_' || n, 'now', now(), '20990101T000000000000Z-' || lpad(n::text, 4, '0'), 1
               FROM generate_series(1, 130) AS source, generate_series(1, 923) AS n;
             ANALYZE collect.received, collect.known",
        )
        .execute(&admin)
        .await?;
        let tables = login(&admin, "foundation_api").await?;
        let store = Store::giving(0)?;
        let started = std::time::Instant::now();
        let source = ledger(("source_7", None), &store, Some(&tables), 1);
        assert_eq!(source.open().await?.items().count(), 923);
        let took = started.elapsed();
        assert!(took.as_millis() < 300, "a start took {took:?}");
        source.land(came("source_7", Some("item_1"), b"a"), b"a".to_vec()).await?;

        // Each session says what it read when it is asked to, and at its end otherwise.
        let mut sessions = Vec::new();
        while let Some(mut session) = tables.try_acquire() {
            sqlx::query("SELECT pg_stat_force_next_flush()")
                .execute(&mut *session)
                .await?;
            sessions.push(session);
        }
        let (whole, by_name): (i64, i64) = sqlx::query_as(
            "SELECT sum(seq_scan)::bigint, sum(idx_scan)::bigint FROM pg_stat_user_tables
              WHERE schemaname = 'collect' AND relname IN ('received', 'known')",
        )
        .fetch_one(&admin)
        .await?;
        assert!(by_name > 0);
        assert_eq!(whole, 0, "a table was read whole");
        Ok(())
    })
    .await
}

/// A store that made the object and lost its answer: the client asks again and is told that it exists.
struct Twice(FileObjectStorage);

#[async_trait]
impl ObjectStorageService for Twice {
    async fn put_object(&self, request: PutObjectRequest) -> Result<(), PublishError> {
        let key = request.key.clone();
        self.0.put_object(request).await?;
        Err(PublishError::ObjectAlreadyExists { key })
    }

    async fn read_object_sha256(&self, key: &str) -> Result<Option<String>, PublishError> {
        self.0.read_object_sha256(key).await
    }

    async fn read_object_bytes(&self, key: &str) -> Result<Vec<u8>, PublishError> {
        self.0.read_object_bytes(key).await
    }

    async fn list_keys_after(
        &self,
        prefix: &str,
        after: &str,
    ) -> Result<Vec<String>, PublishError> {
        self.0.list_keys_after(prefix, after).await
    }
}

#[tokio::test]
async fn a_record_says_what_came_and_is_written_once() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let store = Twice(FileObjectStorage::new(root.path())?);
    let files = ledger(FILES, &store, None, 1);
    let mut file = came(FILES.0, Some("FILE"), b"a");
    file.day = NaiveDate::from_ymd_opt(2099, 1, 2);
    let key = file.key.clone();
    files.land(file, b"a".to_vec()).await?;
    files.note("asked-until", "2099-01-02").await?;
    let mut lines = lines_of(&store, FILES.0).await?;
    assert_eq!(lines.len(), 2);
    for line in &mut lines {
        let fields = line.as_object_mut().context("a line is an object")?;
        let at = fields.remove("at").context("at")?;
        assert!(at.as_str().is_some_and(|at| at.len() == 27), "{at}");
        assert!(fields.remove("run").is_some());
        assert_eq!(
            fields.remove("collected_at"),
            Some(json!("1970-01-02T00:00:00.000000Z"))
        );
    }
    let sha256 = String::from(Sha256Hex::of(b"a"));
    assert_eq!(
        lines,
        [
            json!({
                "item": "FILE", "now": sha256, "day": "2099-01-02", "said": {"operation": FILES.0},
                "object": {"key": key, "sha256": sha256, "bytes": 1, "type": "application/octet-stream"},
            }),
            json!({"item": "asked-until", "now": "2099-01-02"}),
        ]
    );
    let names = store.list_keys_after("bronze/", "bronze/").await?;
    let names: Vec<&str> = names
        .iter()
        .filter_map(|key| key.strip_prefix(&files.prefix())?.strip_suffix(".json"))
        .collect();
    let long_ago = Utc::now().naive_utc() - TimeDelta::minutes(5);
    // Named by when it was written, and not by when its run started.
    assert!(names.iter().all(|name| written_at(name) > Some(long_ago)));
    assert_eq!(names.len(), 2);

    // Each says of which form it is, and one of a form this code does not know ends the reading.
    for name in &names {
        let (_, text) = files.read((*name).to_owned()).await?;
        assert!(text.starts_with(r#"{"form":1,"received":["#), "{text}");
    }
    for (name, text) in [
        ("none", r#"{"received":[]}"#),
        ("next", r#"{"form":2,"received":[]}"#),
    ] {
        let key = format!("{}{name}.json", files.prefix());
        put(&store.0, &key, text).await?;
        assert!(files.read(name.to_owned()).await.is_err(), "{name}");
    }
    Ok(())
}

#[test]
fn no_two_records_of_a_process_are_named_alike() {
    let moments: Vec<_> = (0..1_000).map(|_| moment()).collect();
    assert!(moments.is_sorted_by(|before, after| before < after));
}
