use chrono::Duration;
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_disposable_database::{shared_login, TestResult};
use foundation_outbox::FileObjectStorage;

use super::*;
use crate::{
    bronze::Bronze,
    content_spool::{SpoolDir, SPOOL_MIN_FREE_BYTES},
    mode::releases::{Body, Listed, Spool},
    source::Whole,
    spec::Spec,
};

type Landing = (String, String, Uuid, DateTime<Utc>);

/// `landed` rows of `source`: what the ledger says, and what Bronze says.
async fn landed(pool: &PgPool, source: &str) -> TestResult<[Vec<Landing>; 2]> {
    let rows = |from: &str| {
        format!("SELECT item, fingerprint, run_id, seen_at FROM {from} source = $1 ORDER BY seen_at, item")
    };
    Ok([
        sqlx::query_as(&rows("collect.seen WHERE state = 'landed' AND"))
            .bind(source)
            .fetch_all(pool)
            .await?,
        sqlx::query_as(&rows("collect.seen_in_bronze WHERE"))
            .bind(source)
            .fetch_all(pool)
            .await?,
    ])
}

/// Two files, the first one's bytes again under another id, and a pass, an hour apart.
async fn land_some(spec: &Spec, slug: &str, seen: Seen, pool: &PgPool) -> anyhow::Result<Seen> {
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path())?;
    let ledger = PgBronzeIngestUnitOfWork::new(pool.clone());
    // The ledger ends a run now, and a run ends after it starts.
    let at = DateTime::parse_from_rfc3339("2020-01-02T03:04:05Z")?.to_utc();
    let mut out = Bronze::new(spec, &spec.datasets[slug], seen, &ledger, &storage, at);
    for (id, bytes) in [
        ("FILE_1", b"a,b\n"),
        ("FILE_2", b"a,b\n"),
        ("FILE_3", b"c,d\n"),
    ] {
        out.file(id, bytes.to_vec(), Whole::body()).await?;
        out.at += Duration::hours(1);
    }
    out.pass("rows_1", &["{}".to_owned()], Whole::counted(1, 1)?)
        .await?;
    anyhow::ensure!(out.landed() == 3, "{} landed", out.landed());
    Ok(out.seen)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_ledger_filled_from_bronze_is_the_one_the_runs_wrote() -> TestResult {
    let pool = shared_login("foundation_api").await?;
    let unique = Uuid::now_v7().simple().to_string();
    let (written, lost) = (format!("written_{unique}"), format!("lost_{unique}"));
    let dataset = |slug: &str| {
        format!(
            "  {slug}:\n    name_ko: 합성\n    institution_ko: 합성기관\n    published: yearly\n    mode:\n      files:\n        pk: \"1\"\n        format: csv\n"
        )
    };
    let spec = Spec::of(&format!(
        "provider: data.go.kr\nbase_url: https://example.invalid\nuser_agent: test\nrequest_timeout_seconds: 1\ndatasets:\n{}{}",
        dataset(&written),
        dataset(&lost)
    ))?;
    let sources = [&written, &lost].map(|slug| format!("datagokr__{slug}"));

    let seen = Seen::load(&pool, &sources[0]).await?;
    assert!(seen.last_landed().is_none());
    let seen = land_some(&spec, &written, seen, &pool).await?;
    let [ledger, bronze] = landed(&pool, &sources[0]).await?;
    assert_eq!(ledger.len(), 3);
    assert_eq!(ledger, bronze);

    // The same landings, none of them recorded here.
    land_some(&spec, &lost, Seen::nothing(&sources[1]), &pool).await?;
    assert!(landed(&pool, &sources[1]).await?[0].is_empty());
    let filled = Seen::load(&pool, &sources[1]).await?;
    let [ledger, bronze] = landed(&pool, &sources[1]).await?;
    assert_eq!(ledger.len(), 3);
    assert_eq!(ledger, bronze);
    let plain = |seen: &Seen, slug: &str| {
        let leaf = slug.replace('_', "-");
        let mut items = seen.items.clone();
        // What the provider said of the second id is not Bronze's to tell.
        items.remove(&format!("{leaf}-file-2"));
        items
            .into_iter()
            .map(|(item, given)| (item.replace(&leaf, ""), given.fingerprint))
            .collect::<Vec<_>>()
    };
    assert_eq!(plain(&filled, &lost), plain(&seen, &written));
    assert_eq!(
        filled
            .last_landed()
            .map(|item| item.replace(&lost.replace('_', "-"), "")),
        Some("-rows-1".to_owned())
    );

    // A second load adds nothing, and what was noted is read back.
    let again = Seen::load(&pool, &sources[0]).await?;
    assert_eq!(landed(&pool, &sources[0]).await?[0].len(), 3);
    assert_eq!(again.items, seen.items);
    assert_eq!(again.last_landed(), seen.last_landed());
    assert_eq!(again.last_landed_at(), seen.last_landed_at());
    Ok(())
}

/// A provider uses a number again for its next upload: each upload is seen as its own, by its run and by Bronze alike.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn uploads_under_one_number_are_told_apart() -> TestResult {
    let pool = shared_login("foundation_api").await?;
    let slug = format!("releases_{}", Uuid::now_v7().simple());
    let spec = Spec::of(&format!(
        "provider: vworld.kr\nbase_url: https://example.invalid\nuser_agent: test\nrequest_timeout_seconds: 1\ndatasets:\n  {slug}:\n    name_ko: 합성\n    institution_ko: 합성기관\n    mode:\n      releases:\n        service: MK\n        pk: \"1\"\n"
    ))?;
    let source = format!("vworldkr__{slug}");
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path().join("store"))?;
    let spool = Spool {
        dir: SpoolDir::with_free_bytes(&root.path().join("spool"), |_| {
            Ok(SPOOL_MIN_FREE_BYTES * 2)
        })?,
        storage: &storage,
    };
    let ledger = PgBronzeIngestUnitOfWork::new(pool.clone());
    let at = DateTime::parse_from_rfc3339("2020-03-02T03:04:05Z")?.to_utc();
    let seen = Seen::load(&pool, &source).await?;
    let mut out = Bronze::new(&spec, &spec.datasets[&slug], seen, &ledger, &storage, at);
    // The third upload is the second one's bytes again.
    let uploads: [(&str, &'static [u8]); 3] = [
        ("2020-01-10", b"PK\x03\x04first"),
        ("2020-02-01", b"PK\x03\x04second"),
        ("2020-03-01", b"PK\x03\x04second"),
    ];
    let mut releases = Vec::new();
    for (day, bytes) in uploads {
        let length = u64::try_from(bytes.len())?;
        let file = Listed {
            id: "30001-9001".to_owned(),
            name: "SYNTHETIC_99.zip".to_owned(),
            uploaded: Some(day.parse()?),
            edition: "2020-01".to_owned(),
            bytes: length,
            by_agent: false,
            once: false,
        };
        assert!(file.held(&out.seen).is_none(), "{day}");
        let body = Body {
            name: file.name.clone(),
            content_type: "application/zip".to_owned(),
            bytes: length,
            stream: Box::pin(futures_util::stream::iter([Ok(bytes::Bytes::from_static(
                bytes,
            ))])),
        };
        let landed = out.stream(&file, body, &spool).await?;
        out.received(&file.item(), &landed).await?;
        out.at += Duration::hours(1);
        releases.push(file);
    }
    assert_eq!(out.landed(), 2);
    let [ledger, bronze] = landed(&pool, &source).await?;
    assert_eq!(ledger, bronze);
    let items: Vec<_> = ledger.iter().map(|row| row.0.as_str()).collect();
    assert_eq!(items, ["30001-9001-20200110", "30001-9001-20200201"]);
    let again = Seen::load(&pool, &source).await?;
    assert_eq!(again.items, out.seen.items);
    assert!(releases.iter().all(|file| file.held(&again).is_some()));
    Ok(())
}

/// A month read again is the same item, last seen at its last reading, by its run and by Bronze alike.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn a_month_is_seen_by_the_name_in_its_key() -> TestResult {
    let pool = shared_login("foundation_api").await?;
    let slug = format!("months_{}", Uuid::now_v7().simple());
    let spec = Spec::of(&format!(
        "provider: data.go.kr\nbase_url: https://example.invalid\nuser_agent: test\nrequest_timeout_seconds: 1\ndatasets:\n  {slug}:\n    name_ko: 합성\n    institution_ko: 합성기관\n    mode:\n      months:\n        path: /SyntheticSvc/getSynthetic\n"
    ))?;
    let source = format!("datagokr__{slug}");
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path())?;
    let ledger = PgBronzeIngestUnitOfWork::new(pool.clone());
    let at = DateTime::parse_from_rfc3339("2020-04-02T03:04:05Z")?.to_utc();
    let mut out = Bronze::new(
        &spec,
        &spec.datasets[&slug],
        Seen::nothing(&source),
        &ledger,
        &storage,
        at,
    );
    for line in ["{\"read\": 1}", "{\"read\": 2}"] {
        out.month("202003", &[line.to_owned()], Whole::counted(1, 1)?)
            .await?;
        out.at += Duration::hours(1);
    }
    assert_eq!(out.landed(), 2);
    let again = Seen::load(&pool, &source).await?;
    assert_eq!(again.items, out.seen.items);
    let item = format!("{}-202003", slug.replace('_', "-"));
    assert_eq!(again.when(&item), Some(at + Duration::hours(1)));
    Ok(())
}

/// An object of answers is counted once, by the load after the run that landed it, and what it tells is as of its run.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn what_the_answers_of_bronze_tell_is_counted_once() -> TestResult {
    let pool = shared_login("foundation_api").await?;
    let slug = format!("answers_{}", Uuid::now_v7().simple());
    let spec = Spec::of(&format!(
        "provider: data.go.kr\nbase_url: https://example.invalid\nuser_agent: test\nrequest_timeout_seconds: 1\ndatasets:\n  {slug}:\n    name_ko: 합성\n    institution_ko: 합성기관\n    mode:\n      answers:\n        path: /SyntheticSvc/getSynthetic\n        file: synthetic\n"
    ))?;
    let source = format!("datagokr__{slug}");
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path())?;
    let ledger = PgBronzeIngestUnitOfWork::new(pool.clone());
    let at = DateTime::parse_from_rfc3339("2020-05-02T03:04:05Z")?.to_utc();
    // How many answers named each item, over the ones before.
    let told: Told = |seen, lines| {
        let mut told = BTreeMap::new();
        for line in lines {
            let item = line?["item"].as_str().context("item")?.to_owned();
            let before = told.get(&item).map(String::as_str).or(seen.get(&item));
            let before: u32 = before.map_or(Ok(0), str::parse)?;
            told.insert(item, (before + 1).to_string());
        }
        Ok(told)
    };
    let rule = Rule::first(told);
    let seen = Seen::load_answers(&pool, &source, &storage, rule).await?;
    let mut out = Bronze::new(&spec, &spec.datasets[&slug], seen, &ledger, &storage, at);
    for lines in [["A", "B"], ["B", "C"]] {
        let lines = lines.map(|item| format!("{{\"item\": \"{item}\"}}"));
        out.answers(&lines, Whole::body()).await?;
        out.at += Duration::hours(1);
    }
    assert_eq!(out.landed(), 2);
    assert!(landed(&pool, &source).await?[0].is_empty());

    let seen = Seen::load_answers(&pool, &source, &storage, rule).await?;
    let [ledger, bronze] = landed(&pool, &source).await?;
    assert_eq!(ledger.len(), 2);
    assert_eq!(ledger, bronze);
    let later = at + Duration::hours(1);
    for (item, answers, when) in [("A", "1", at), ("B", "2", later), ("C", "1", later)] {
        assert_eq!(
            (seen.get(item), seen.when(item)),
            (Some(answers), Some(when))
        );
    }

    let again = Seen::load_answers(&pool, &source, &storage, rule).await?;
    assert_eq!(landed(&pool, &source).await?[0].len(), 2);
    assert_eq!(again.items, seen.items);
    assert_eq!(again.last_landed(), seen.last_landed());
    assert_eq!(again.last_landed_at(), Some(later));

    // Another way of reading the same lines counts every object again, from nothing, and once.
    let last: Told = |_, lines| {
        let items = lines.map(|line| Ok(line?["item"].as_str().context("item")?.to_owned()));
        items
            .map(|item: anyhow::Result<_>| Ok((item?, "read".to_owned())))
            .collect()
    };
    let rule = Rule {
        told: last,
        version: 2,
    };
    for _ in 0..2 {
        let seen = Seen::load_answers(&pool, &source, &storage, rule).await?;
        for (item, when) in [("A", at), ("B", later), ("C", later)] {
            assert_eq!(
                (seen.get(item), seen.when(item)),
                (Some("read"), Some(when))
            );
        }
        assert_eq!(landed(&pool, &source).await?[0].len(), 2);
        let noted: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM collect.seen WHERE source = $1 AND fingerprint = 'read'",
        )
        .bind(&source)
        .fetch_one(&pool)
        .await?;
        assert_eq!(noted, 4);
    }
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn nothing_seen_is_changed_or_removed() -> TestResult {
    let pool = shared_login("foundation_api").await?;
    for statement in [
        "UPDATE collect.seen SET fingerprint = 'x'",
        "DELETE FROM collect.seen",
    ] {
        assert!(
            sqlx::query(statement).execute(&pool).await.is_err(),
            "{statement}"
        );
    }
    Ok(())
}
