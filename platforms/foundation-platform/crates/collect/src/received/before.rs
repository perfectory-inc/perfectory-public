//! What the ledgers held before there were records is in `collect.received` by a migration, one record a source named
//! `<when>-before`. Each is written beside its source's files here, once; what Bronze then gives back is held against the
//! tables, and they against the old ledgers. This goes with those.

use std::collections::HashSet;

use anyhow::{ensure, Context as _};
use foundation_outbox::{
    object_storage::{ObjectWriteMode, PutObjectRequest},
    ObjectStorageService,
};
use foundation_shared_kernel::Sha256Hex;
use serde_json::{json, Value as JsonValue};
use sqlx::PgPool;

use super::LINES;

/// The record `$2` of the source `$1`, as its lines say it.
const BODY: &str = "
    SELECT jsonb_build_object('received', jsonb_agg(jsonb_strip_nulls(jsonb_build_object(
               'item', item, 'now', now, 'day', day, 'said', said, 'run', run, 'collected_at', collected_at, 'at', landed_at,
               'object', CASE WHEN object_key IS NOT NULL THEN
                   jsonb_build_object('key', object_key, 'sha256', sha256, 'bytes', bytes, 'type', content_type) END))
           ORDER BY line))::text
      FROM collect.received
     WHERE source = $1 AND record = $2";

/// In how many rows the old ledgers and what was made of them say something else: the objects, every key one had, and the
/// last word of each item. Of a source whose files each hold many answers the last words are those counted from the files
/// again, by the source, and none while they are not.
const DIFFERS: &str = "
    WITH moved AS MATERIALIZED (
        SELECT * FROM collect.received WHERE record LIKE '%-before'
    ), answers AS MATERIALIZED (
        SELECT source, bool_and(counted IS NOT NULL) AS counted
          FROM moved WHERE object_key IS NOT NULL AND item IS NULL GROUP BY source
    ), object_then AS (
        SELECT source.slug, object.object_key, object.checksum_sha256, object.size_bytes, object.content_type,
               object.ingestion_run_id, object.collected_at, object.created_at
          FROM catalog.bronze_object AS object
          JOIN catalog.source_catalog AS source ON source.id = object.source_catalog_id
    ), object_now AS (
        SELECT source, object_key, sha256, bytes, content_type, run, collected_at, landed_at
          FROM moved WHERE object_key IS NOT NULL AND run IS NOT NULL
    ), key_then AS (
        SELECT prior_row ->> 'object_key' FROM catalog.bronze_object_version
    ), key_now AS (
        SELECT object_key FROM moved
        UNION ALL SELECT said ->> 'replaced_key' FROM moved
        UNION ALL SELECT jsonb_array_elements_text(said -> 'former_keys') FROM moved
    ), word_then AS MATERIALIZED (
        SELECT DISTINCT ON (source, item) source, item, fingerprint AS now, seen_at AS at
          FROM (SELECT seen.source, seen.item, seen.fingerprint, seen.seen_at, seen.id
                  FROM collect.seen LEFT JOIN answers ON answers.source = seen.source
                 WHERE answers.source IS NULL OR seen.state = 'noted' AND seen.item <> 'counted by rule'
                UNION ALL
                -- What a run would have taken over from the objects first.
                SELECT held.source, held.item, held.fingerprint, held.seen_at, NULL
                  FROM collect.seen_in_bronze AS held
                 WHERE held.source NOT IN (SELECT source FROM answers)
                   AND NOT EXISTS (SELECT FROM collect.seen
                                    WHERE seen.source = held.source AND seen.item = held.item
                                      AND seen.run_id = held.run_id AND seen.fingerprint = held.fingerprint)) AS told
         ORDER BY source, item, seen_at DESC, id DESC
    ), word_now AS (
        SELECT DISTINCT ON (source, item) source, item, now, collected_at AS at
          FROM moved WHERE item IS NOT NULL ORDER BY source, item, line DESC
    )
    SELECT jsonb_build_object(
        'objects', (SELECT count(*) FROM ((TABLE object_then EXCEPT TABLE object_now)
                                          UNION ALL (TABLE object_now EXCEPT TABLE object_then)) AS other),
        'keys', (SELECT count(*) FROM (TABLE key_then EXCEPT TABLE key_now) AS other),
        'words', (SELECT count(*) FROM (
                      (SELECT * FROM word_then WHERE source NOT IN (SELECT source FROM answers) EXCEPT TABLE word_now)
                      UNION ALL (TABLE word_now EXCEPT TABLE word_then)) AS other),
        'answers', (SELECT coalesce(jsonb_object_agg(answers.source, CASE WHEN answers.counted THEN (
                               SELECT count(*)
                                 FROM (SELECT * FROM word_then WHERE word_then.source = answers.source) AS before
                                 FULL JOIN (SELECT * FROM collect.known WHERE known.source = answers.source) AS known
                                      USING (item)
                                -- One heard again since is another word.
                                WHERE before.now IS DISTINCT FROM known.now
                                  AND (known.record IS NULL OR known.record LIKE '%-before')) END), '{}')
                      FROM answers))";

/// Writes each of those records that `listed`, the keys of Bronze, lacks: how many it wrote, and in how many rows the tables
/// and the old ledgers differ.
///
/// # Errors
/// The store or the database refuses, or Bronze does not give back what the tables hold.
pub async fn write(
    tables: &PgPool,
    storage: &dyn ObjectStorageService,
    listed: &HashSet<&str>,
) -> anyhow::Result<JsonValue> {
    let records: Vec<(String, String)> = sqlx::query_as(
        "SELECT DISTINCT source, record FROM collect.received WHERE record LIKE '%-before' ORDER BY source, record",
    )
    .fetch_all(tables)
    .await
    .context("failed to read which sources were there before")?;
    let mut written = 0;
    for (source, record) in records {
        let key = format!("bronze/source={source}/received/{record}.json");
        if !listed.contains(key.as_str()) {
            let body: String = sqlx::query_scalar(BODY)
                .bind(&source)
                .bind(&record)
                .fetch_one(tables)
                .await
                .with_context(|| format!("failed to read {record} of {source}"))?;
            storage
                .put_object(PutObjectRequest {
                    key: key.clone(),
                    sha256: Some(Sha256Hex::of(body.as_bytes()).into()),
                    body: body.into_bytes(),
                    content_type: "application/json".to_owned(),
                    cache_control: "no-store, max-age=0".to_owned(),
                    write_mode: ObjectWriteMode::CreateOnly,
                })
                .await
                .with_context(|| format!("failed to write {key}"))?;
            written += 1;
        }
        let back = String::from_utf8(storage.read_object_bytes(&key).await?)?;
        let differs: i64 = sqlx::query_scalar(&format!(
            "WITH told AS ({LINES}), held AS (
                 SELECT source, record, line, item, now, object_key, sha256, bytes, content_type, day, said, run, collected_at,
                        landed_at
                   FROM collect.received WHERE source = $1 AND record = ANY($2))
             SELECT (SELECT count(*) FROM (TABLE told EXCEPT ALL TABLE held) AS more)
                  + (SELECT count(*) FROM (TABLE held EXCEPT ALL TABLE told) AS fewer)"
        ))
        .bind(&source)
        .bind([&record])
        .bind([&back])
        .fetch_one(tables)
        .await
        .with_context(|| format!("failed to hold {key} against the tables"))?;
        ensure!(differs == 0, "{key} says something else in {differs} lines");
    }
    let mut report: JsonValue = sqlx::query_scalar(DIFFERS)
        .fetch_one(tables)
        .await
        .context("failed to hold the tables against the old ledgers")?;
    report["written"] = json!(written);
    Ok(report)
}

#[cfg(test)]
mod tests;
