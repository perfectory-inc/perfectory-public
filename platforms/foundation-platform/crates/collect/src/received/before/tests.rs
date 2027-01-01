use chrono::DateTime;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_outbox::{
    object_storage::{ObjectWriteMode, PutObjectRequest},
    FileObjectStorage,
};

use super::*;
use crate::{
    bronze_line_objects::gzipped,
    received::{
        index,
        tests::{emptied, whole},
    },
    seen::Seen,
    sources,
};

/// The migration that made the tables of the old ledgers.
const MIGRATION: &str = include_str!(
    "../../../../../migrations/20270106100000_what_came_is_written_beside_the_files.sql"
);

/// A source whose files each hold many answers.
const ANSWERS: &str = "kicoxorkr__industrial_land_sale_notice_detail";

/// What the old ledgers held: an edition that changed and came back, a file moved to a key with its digest, one written over
/// in place, one received twice, a word; and two files of answers.
const OLD: &str = "
    INSERT INTO catalog.source_catalog (id, slug, name, provider, dataset_name, auth_kind, payload_format)
    SELECT ('00000000-0000-0000-0000-00000000000' || number)::uuid, slug, slug, 'synthetic', slug, 'none', 'zip'
      FROM (VALUES (1, 'synthetic__file'), (2, 'kicoxorkr__industrial_land_sale_notice_detail')) AS source(number, slug);
    INSERT INTO catalog.ingestion_run (id, source_catalog_id, trigger, status)
    SELECT lpad(run::text, 32, '0')::uuid, '00000000-0000-0000-0000-000000000001', 'manual', 'running'
      FROM generate_series(1, 9) AS run;
    INSERT INTO catalog.bronze_object
        (id, source_catalog_id, ingestion_run_id, dedupe_key, source_identity_key, object_key, checksum_sha256, content_type,
         size_bytes, collected_at, request_params, provider_file_id, provider_file_name, provider_updated_at, snapshot_date,
         snapshot_granularity, snapshot_basis)
    SELECT gen_random_uuid(), ('00000000-0000-0000-0000-00000000000' || source)::uuid, lpad(run::text, 32, '0')::uuid,
           key || byte, key, 'bronze/source=' || replace(key, '#', '--sha256-' || repeat(byte, 64)), repeat(byte, 64),
           'application/zip', 10, ('2099-01-0' || run || ' 05:00+00')::timestamptz,
           jsonb_strip_nulls(jsonb_build_object('operation', 'op', 'provider_file_id', file)), file, file || '.zip',
           updated::date, '2099-01-01', 'day', basis
      FROM (VALUES
          (1, 1, 'a', 'synthetic__file/leaf#.zip', 'leaf', NULL, 'collected_at_fallback'),
          (1, 2, 'b', 'synthetic__file/leaf#.zip', 'leaf', NULL, 'collected_at_fallback'),
          (1, 1, 'c', 'synthetic__file/N1.zip', 'N1', '2098-12-20', 'provider_updated_at'),
          (1, 1, 'd', 'synthetic__file/N2.zip', 'N2', NULL, 'collected_at_fallback'),
          (1, 1, 'f', 'synthetic__file/N3.zip', 'N3', NULL, 'collected_at_fallback'),
          (2, 1, '1', 'kicoxorkr__industrial_land_sale_notice_detail/detail-000#.gz', NULL, NULL, 'collected_at_fallback'),
          (2, 2, '2', 'kicoxorkr__industrial_land_sale_notice_detail/detail-000#.gz', NULL, NULL, 'collected_at_fallback')
      ) AS given(source, run, byte, key, file, updated, basis);
    UPDATE catalog.bronze_object SET object_key = 'bronze/source=synthetic__file/N1--sha256-' || checksum_sha256 || '.zip'
     WHERE provider_file_id = 'N1';
    UPDATE catalog.bronze_object
       SET checksum_sha256 = repeat('e', 64), ingestion_run_id = lpad('3', 32, '0')::uuid, collected_at = '2099-01-03 05:00+00'
     WHERE provider_file_id = 'N2';
    UPDATE catalog.bronze_object SET ingestion_run_id = lpad('4', 32, '0')::uuid, collected_at = '2099-01-04 05:00+00'
     WHERE provider_file_id = 'N3';
    INSERT INTO collect.seen (source, item, fingerprint, state, run_id, seen_at) VALUES
        ('synthetic__file', 'leaf', repeat('a', 64), 'landed', lpad('1', 32, '0')::uuid, '2099-01-01 05:00+00'),
        ('synthetic__file', 'leaf', repeat('b', 64), 'landed', lpad('2', 32, '0')::uuid, '2099-01-02 05:00+00'),
        ('synthetic__file', 'leaf', repeat('a', 64), 'noted', NULL, '2099-01-07 05:00+00'),
        ('synthetic__file', 'asked-until', '2099-01-01', 'noted', NULL, '2099-01-07 05:00+00'),
        ('kicoxorkr__industrial_land_sale_notice_detail', 'detail-000', repeat('1', 64), 'landed', lpad('1', 32, '0')::uuid,
         '2099-01-01 05:00+00'),
        ('kicoxorkr__industrial_land_sale_notice_detail', 'counted by rule', '1', 'noted', NULL, '2099-01-01 05:00+00')";

/// Lays the two files of answers in the store and notes what they tell as a run did.
async fn answered(admin: &PgPool, store: &FileObjectStorage) -> TestResult {
    let rule = sources::rule_of(ANSWERS)?.context("the files hold many answers")?;
    let mut seen = Seen::default();
    for (byte, outcome) in [("1", "failed"), ("2", "read")] {
        let lines = ["A", byte].map(|id| {
            json!({"notice_id": id, "read_outcome": outcome, "list_fingerprint": byte}).to_string()
        });
        let body = gzipped(&lines)?;
        let digest = byte.repeat(64);
        for (item, now) in seen.count(&body, rule.told, DateTime::UNIX_EPOCH)? {
            sqlx::query(
                "INSERT INTO collect.seen (source, item, fingerprint, state, seen_at)
                 VALUES ($1, $2, $3, 'noted', ('2099-01-0' || $4 || ' 05:00+00')::timestamptz)",
            )
            .bind(ANSWERS)
            .bind(item)
            .bind(now)
            .bind(byte)
            .execute(admin)
            .await?;
        }
        store
            .put_object(PutObjectRequest {
                key: format!("bronze/source={ANSWERS}/detail-000--sha256-{digest}.gz"),
                body,
                content_type: "application/gzip".to_owned(),
                cache_control: "no-store".to_owned(),
                write_mode: ObjectWriteMode::CreateOnly,
                sha256: None,
            })
            .await?;
    }
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create databases and roles, and psql"]
async fn what_the_old_ledgers_held_lies_in_bronze_and_makes_the_tables_again() -> TestResult {
    run_in_production_database("received_before", |admin| async move {
        let root = tempfile::tempdir()?;
        let store = FileObjectStorage::new(root.path())?;
        sqlx::raw_sql(OLD).execute(&admin).await?;
        answered(&admin, &store).await?;
        let moves = MIGRATION
            .split_once("INSERT INTO collect.zip")
            .context("the migration moves what the ledgers held")?
            .1;
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!("INSERT INTO collect.zip{moves}")))
            .execute(&admin)
            .await?;
        let tables = login(&admin, "foundation_api").await?;

        let report = |written: i32, answers: JsonValue| {
            json!({
                "written": written, "objects": 0, "keys": 0, "words": 0, "answers": {ANSWERS: answers},
            })
        };
        // No run has counted the answers yet.
        let first = write(&tables, &store, &HashSet::new()).await?;
        assert_eq!(first, report(2, JsonValue::Null));
        let held = whole(&admin).await?;
        assert_eq!(held.each_ref().map(Vec::len), [11, 5, 8]);

        // A lost database is made again of what lies in Bronze, the answers counted from their files.
        emptied(&admin).await?;
        let keys = store.list_keys_after("bronze/", "bronze/").await?;
        let listed: HashSet<&str> = keys.iter().map(String::as_str).collect();
        assert_eq!(listed.len(), 4);
        assert_eq!(index(&tables, &store, listed.iter().copied()).await?, 2);
        sqlx::raw_sql("DELETE FROM collect.known WHERE source LIKE 'kicox%'; UPDATE collect.received SET counted = NULL")
            .execute(&admin)
            .await?;
        assert_eq!(whole(&admin).await?, held);
        emptied(&admin).await?;
        index(&tables, &store, listed.iter().copied()).await?;
        assert_eq!(write(&tables, &store, &listed).await?, report(0, json!(0)));

        // A word, a file and an answer the old ledgers hold otherwise are each told.
        sqlx::raw_sql(
            "INSERT INTO collect.seen (source, item, fingerprint, state, seen_at) VALUES
                 ('synthetic__file', 'asked-until', '2099-01-02', 'noted', '2099-01-08 05:00+00'),
                 ('kicoxorkr__industrial_land_sale_notice_detail', 'A', 'read 3', 'noted', '2099-01-08 05:00+00');
             UPDATE catalog.bronze_object SET size_bytes = 11 WHERE provider_file_id = 'N1'",
        )
        .execute(&admin)
        .await?;
        let other = write(&tables, &store, &listed).await?;
        let told = json!({"written": 0, "objects": 2, "keys": 0, "words": 2, "answers": {ANSWERS: 1}});
        assert_eq!(other, told);

        // Bronze that does not give back what the tables hold ends the run.
        sqlx::raw_sql("UPDATE collect.received SET bytes = 12 WHERE item = 'N2' AND object_key IS NOT NULL")
            .execute(&admin)
            .await?;
        let refused = write(&tables, &store, &listed).await;
        let refused = refused.err().context("the record says something else")?;
        assert!(refused.to_string().ends_with("in 2 lines"), "{refused}");
        Ok(())
    })
    .await
}
