use chrono::Duration;
use collection_domain::{SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat};
use collection_infrastructure::PgBronzeIngestUnitOfWork;
use foundation_disposable_database::{shared_login, TestResult};
use foundation_outbox::FileObjectStorage;
use foundation_shared_kernel::ids::SourceCatalogId;
use serde_json::json;

use super::*;
use crate::{
    bronze::Bronze,
    bronze_line_objects::{JsonLinesWriter, LineObjects, Target},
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
            .map(|(item, sha)| (item.replace(&leaf, ""), sha))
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
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn the_lines_of_landed_objects_say_what_was_answered() -> TestResult {
    let pool = shared_login("foundation_api").await?;
    let slug = format!("courtauctiongokr__lines_{}", Uuid::now_v7().simple());
    let root = tempfile::tempdir()?;
    let storage = FileObjectStorage::new(root.path())?;
    let ledger = PgBronzeIngestUnitOfWork::new(pool.clone());
    let first = DateTime::parse_from_rfc3339("2020-01-02T03:04:05Z")?.to_utc();
    let next = first + Duration::days(1);
    let read = || {
        Seen::load_lines(&pool, &slug, &storage, |line| {
            Some((line["key"].as_str()?.to_owned(), line["said"].to_string()))
        })
    };
    let rows = || {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM collect.seen WHERE source = $1")
            .bind(&slug)
            .fetch_one(&pool)
    };
    assert_eq!(read().await?.items().count(), 0);
    for (at, lines) in [
        (
            first,
            [
                json!({"key": "a", "said": 1}),
                json!({"key": "b", "said": 1}),
            ],
        ),
        (next, [json!({"key": "a", "said": 2}), json!({"said": 9})]),
    ] {
        let source = SourceCatalogEntry {
            id: SourceCatalogId::new(Uuid::new_v4()),
            slug: slug.clone(),
            name: slug.clone(),
            provider: "courtauction.go.kr".to_owned(),
            dataset_name: slug.clone(),
            base_url: None,
            auth_kind: SourceAuthKind::NoAuth,
            payload_format: SourcePayloadFormat::Json,
            license_name: None,
            license_url: None,
            terms_url: None,
            collection_frequency: None,
            is_active: true,
            created_at: at,
            updated_at: at,
            version: 1,
        };
        let lane = LineObjects {
            source,
            operation: "syntheticOperation",
            collected_at: at,
            file_id: Box::new(|_| "synthetic-lines".to_owned()),
            content_qualified: true,
            params: Box::new(|| JsonValue::Null),
        };
        let mut writer = JsonLinesWriter::new(
            lane,
            Target::Live {
                uow: &ledger,
                storage: &storage,
            },
        )?;
        writer
            .push_group(&lines.map(|line| line.to_string()))
            .await?;
        assert_eq!(writer.finish().await?.len(), 1);
    }
    let seen = read().await?;
    let answered: Vec<_> = seen
        .items()
        .filter(|(item, ..)| !item.starts_with("bronze/"))
        .collect();
    assert_eq!(answered, [("a", "2", next), ("b", "1", first)]);
    // Two objects and their three answers; read again, nothing more.
    assert_eq!(rows().await?, 5);
    read().await?;
    assert_eq!(rows().await?, 5);
    let [ledger, bronze] = landed(&pool, &slug).await?;
    assert_eq!(ledger, bronze);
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
