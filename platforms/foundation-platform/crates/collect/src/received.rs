//! What a source gave and said is written down beside its files, a small JSON object each time
//! (`bronze/source=<source>/received/<when>-<run>.json`). `collect.received` and `collect.known` are those objects read, and
//! one way leads there ([`Ledger::index`]): at a landing, after a run that was cut short and into an empty database.

pub mod before;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        atomic::{AtomicI64, Ordering},
        OnceLock,
    },
};

use anyhow::{ensure, Context as _};
use chrono::{DateTime, NaiveDate, NaiveDateTime, SecondsFormat, TimeDelta, Utc};
use collection_domain::bronze_content_object_key_checksum;
use foundation_outbox::{
    object_storage::{ObjectWriteMode, PutObjectRequest},
    ObjectStorageService, ObjectStorageStreamingService, PublishError,
};
use foundation_publisher_core::pipes;
use foundation_shared_kernel::Sha256Hex;
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use serde::Deserialize;
use serde_json::{json, Value as JsonValue};
use sqlx::{PgPool, Postgres, Transaction};
use uuid::Uuid;

use crate::{
    put::{put_bytes, Put},
    seen::{Seen, Told},
    sources,
};

/// What the fields of a record mean, which each says of itself. Bronze never changes one, so a field that comes to mean
/// something else makes another form, and this code reads none it does not know.
const FORM: i64 = 1;
/// How a record's name says when it was written.
const WRITTEN: &str = "%Y%m%dT%H%M%S%6fZ";
/// How long before the newest record of the table one it lacks may have been written: runs write at the same time, and one
/// that was cut short leaves its last record for the next.
const LATE: TimeDelta = TimeDelta::days(1);
/// How many records are read together, and how many in one transaction.
const READS_AT_ONCE: usize = 16;
const RECORDS_AT_ONCE: usize = 1_000;

/// The rows of `collect.received` that records (`$2` their names, `$3` their texts) of the source `$1` are.
const LINES: &str = "
    SELECT $1::text AS source, told.record, line.number::integer AS line, line.it ->> 'item' AS item, line.it ->> 'now' AS now,
           line.it -> 'object' ->> 'key' AS object_key, line.it -> 'object' ->> 'sha256' AS sha256,
           (line.it -> 'object' ->> 'bytes')::bigint AS bytes, line.it -> 'object' ->> 'type' AS content_type,
           (line.it ->> 'day')::date AS day, coalesce(line.it -> 'said', '{}') AS said, (line.it ->> 'run')::uuid AS run,
           (line.it ->> 'collected_at')::timestamptz AS collected_at, (line.it ->> 'at')::timestamptz AS landed_at
      FROM unnest($2::text[], $3::text[]) AS told(record, body)
     CROSS JOIN LATERAL jsonb_array_elements(told.body::jsonb -> 'received') WITH ORDINALITY AS line(it, number)";

/// How the files of a source are read that each hold many answers.
#[derive(Clone, Copy)]
pub struct Rule {
    pub told: Told,
    /// Raised with every change of what `told` says: the source's files are then all read again.
    pub version: i16,
}

/// Where what one source gives in one run is written down.
#[derive(Clone)]
pub struct Ledger<'a> {
    pub source: String,
    pub storage: &'a dyn ObjectStorageService,
    /// None writes the records alone: the next run that has the tables reads them in.
    pub tables: Option<PgPool>,
    /// None of a source whose files are each one item.
    pub rule: Option<Rule>,
    /// When the run started.
    pub at: DateTime<Utc>,
}

/// A file that came, and what the provider said of it.
pub struct Came {
    /// The provider's own name of it; none of a file that holds many answers.
    pub item: Option<String>,
    pub key: String,
    pub content_type: String,
    /// The day the provider says it is of.
    pub day: Option<NaiveDate>,
    /// What else it said, by name; what it did not say is null.
    pub said: JsonValue,
}

/// A file that landed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Landed {
    pub key: String,
    pub sha256: String,
    pub bytes: u64,
    /// It is not the file that was there: a load has it to read.
    pub new: bool,
}

/// A file Bronze holds that no record tells of: a run was cut between the two.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Untold {
    pub key: String,
    pub bytes: i64,
    /// Since when the store has it.
    pub since: DateTime<Utc>,
    /// The day it is of, when its name says it.
    pub day: Option<NaiveDate>,
}

/// One written record: its name and its text.
type Record = (String, String);

fn sha256_of(body: &str) -> String {
    Sha256Hex::of(body.as_bytes()).into()
}

/// The text of the record at `key`.
fn text_of(key: &str, body: Vec<u8>) -> anyhow::Result<String> {
    #[derive(Deserialize)]
    struct Formed {
        form: Option<i64>,
    }
    let Formed { form } =
        serde_json::from_slice(&body).with_context(|| format!("{key} is no record"))?;
    ensure!(
        form == Some(FORM),
        "{key} is a record of the form {form:?}, and this code knows {FORM} alone"
    );
    String::from_utf8(body).with_context(|| format!("{key} is no text"))
}

/// Puts a record where none stands.
async fn put(
    storage: &dyn ObjectStorageService,
    key: &str,
    body: &str,
) -> Result<(), PublishError> {
    storage
        .put_object(PutObjectRequest {
            key: key.to_owned(),
            body: body.as_bytes().to_vec(),
            content_type: "application/json".to_owned(),
            cache_control: "no-store, max-age=0".to_owned(),
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: Some(sha256_of(body)),
        })
        .await
}

impl Ledger<'_> {
    /// What the source gave before, once every record of it is in the tables.
    ///
    /// # Errors
    /// The store or the database refuses, or a file cannot be read back.
    pub async fn open(&self) -> anyhow::Result<Seen> {
        let Some(tables) = &self.tables else {
            return Ok(Seen::default());
        };
        let prefix = self.prefix();
        let newest: Option<String> =
            sqlx::query_scalar("SELECT max(record) FROM collect.received WHERE source = $1")
                .bind(&self.source)
                .fetch_one(tables)
                .await
                .with_context(|| format!("failed to read the newest record of {}", self.source))?;
        let since = newest.as_deref().and_then(written_at);
        let since = since.map(|at| (at - LATE).format(WRITTEN).to_string());
        let after = format!("{prefix}{}", since.unwrap_or_default());
        let keys = self.storage.list_keys_after(&prefix, &after).await?;
        let names: Vec<String> = keys
            .iter()
            .filter_map(|key| key.strip_prefix(&prefix)?.strip_suffix(".json"))
            .map(str::to_owned)
            .collect();
        let held: BTreeSet<String> = sqlx::query_scalar(
            "SELECT DISTINCT record FROM collect.received WHERE source = $1 AND record = ANY($2)",
        )
        .bind(&self.source)
        .bind(&names)
        .fetch_all(tables)
        .await
        .with_context(|| format!("failed to read the records held of {}", self.source))?
        .into_iter()
        .collect();
        let lacked: Vec<String> = names
            .into_iter()
            .filter(|name| !held.contains(name))
            .collect();
        let mut counted = self.read_in(tables, &lacked).await?;
        if self.rule.is_some() {
            if lacked.is_empty() {
                // What a run left uncounted, or another version of the rule counted.
                counted = self.index(tables, &[], None).await?;
            }
            println!(
                "collect.received {}: {counted} landed files read back",
                self.source
            );
        }
        Seen::read(tables, &self.source).await
    }

    /// Reads the records called `names`, in order, into the tables, returning how many landed files were read back.
    async fn read_in(&self, tables: &PgPool, names: &[String]) -> anyhow::Result<usize> {
        let mut counted = 0;
        for some in names.chunks(RECORDS_AT_ONCE) {
            let records: Vec<Record> = stream::iter(some.to_vec())
                .map(|name| self.read(name))
                .buffered(READS_AT_ONCE)
                .try_collect()
                .await?;
            counted += self.index(tables, &records, None).await?;
        }
        Ok(counted)
    }

    /// Puts one file in Bronze and writes down that it came.
    ///
    /// # Errors
    /// Bronze holds other bytes at its key, or the store or the database refuses.
    pub async fn land(&self, came: Came, body: Vec<u8>) -> anyhow::Result<Landed> {
        let counted = self.rule.map(|_| body.clone());
        let put = put_bytes(self.storage, &came.key, &came.content_type, body).await?;
        self.came(came, put, counted.as_deref()).await
    }

    /// Writes down that the file `put` in Bronze came; `body` is what it holds, when it is at hand and has answers to count.
    ///
    /// # Errors
    /// The store or the database refuses.
    pub async fn came(&self, came: Came, put: Put, body: Option<&[u8]>) -> anyhow::Result<Landed> {
        let now = came.item.is_some().then_some(&put.sha256);
        let record = self
            .write(json!({
                "item": came.item, "now": now, "day": came.day, "said": came.said,
                "object": {"key": came.key, "sha256": put.sha256, "bytes": put.bytes, "type": came.content_type},
            }))
            .await?;
        let new = match &self.tables {
            Some(tables) => {
                let at_hand = body.map(|body| (came.key.as_str(), body));
                self.index(tables, std::slice::from_ref(&record), at_hand)
                    .await?;
                self.took_a_place(tables, &record.0).await?
            }
            None => put.new,
        };
        Ok(Landed {
            key: came.key,
            sha256: put.sha256,
            bytes: put.bytes,
            new,
        })
    }

    /// Writes down what the provider said of `item` without a file.
    ///
    /// # Errors
    /// The store or the database refuses.
    pub async fn note(&self, item: &str, now: &str) -> anyhow::Result<()> {
        let record = self.write(json!({"item": item, "now": now})).await?;
        match &self.tables {
            Some(tables) => self.index(tables, &[record], None).await.map(|_| ()),
            None => Ok(()),
        }
    }

    fn prefix(&self) -> String {
        format!("bronze/source={}/received/", self.source)
    }

    /// Writes `line` beside the source's files as a record of its own.
    async fn write(&self, mut line: JsonValue) -> anyhow::Result<Record> {
        line["run"] = json!(run());
        line["collected_at"] = json!(to_the_microsecond(self.at));
        self.write_at(line, moment).await
    }

    /// As [`Self::write`], at the first of the moments `next` gives that no other record of the run is named by.
    async fn write_at(
        &self,
        mut line: JsonValue,
        mut next: impl FnMut() -> DateTime<Utc> + Send,
    ) -> anyhow::Result<Record> {
        loop {
            let at = next();
            line["at"] = json!(to_the_microsecond(at));
            let name = format!("{}-{}", at.format(WRITTEN), run());
            let key = format!("{}{name}.json", self.prefix());
            let body = json!({"form": FORM, "received": [without_nulls(&line)]}).to_string();
            match put(self.storage, &key, &body).await {
                Ok(()) => return Ok((name, body)),
                Err(PublishError::ObjectAlreadyExists { .. }) => {
                    // This very record, sent again after its answer was lost; or that of another process of the run.
                    if self.storage.read_object_sha256(&key).await? == Some(sha256_of(&body)) {
                        return Ok((name, body));
                    }
                }
                Err(error) => return Err(error).with_context(|| format!("failed to write {key}")),
            }
        }
    }

    async fn read(&self, name: String) -> anyhow::Result<Record> {
        let key = format!("{}{name}.json", self.prefix());
        let body = self.storage.read_object_bytes(&key).await;
        let body = body.with_context(|| format!("failed to read {key}"))?;
        Ok((name, text_of(&key, body)?))
    }

    /// Reads `records` into the tables and counts the answers of every file that is not counted, returning how many files
    /// that were. `at_hand` is a file that need not be read back: its key and what it holds.
    async fn index(
        &self,
        tables: &PgPool,
        records: &[Record],
        at_hand: Option<(&str, &[u8])>,
    ) -> anyhow::Result<usize> {
        let refused = || format!("failed to write down what came of {}", self.source);
        let (names, bodies): (Vec<&str>, Vec<&str>) = records
            .iter()
            .map(|(name, body)| (name.as_str(), body.as_str()))
            .unzip();
        let mut table = self.locked(tables).await?;
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "INSERT INTO collect.received (source, record, line, item, now, object_key, sha256, bytes, content_type, day,
                                           said, run, collected_at, landed_at)
             {LINES}
             ON CONFLICT DO NOTHING"
        )))
        .bind(&self.source)
        .bind(&names)
        .bind(&bodies)
        .execute(&mut *table)
        .await
        .with_context(refused)?;
        let Some(rule) = self.rule else {
            sqlx::query(
                "INSERT INTO collect.known (source, item, now, at, record, line)
                 SELECT DISTINCT ON (item) source, item, now, collected_at, record, line
                   FROM collect.received
                  WHERE source = $1 AND record = ANY($2) AND item IS NOT NULL
                  ORDER BY item, record DESC, line DESC
                 ON CONFLICT (source, item) DO UPDATE
                    SET now = excluded.now, at = excluded.at, record = excluded.record, line = excluded.line
                  WHERE (known.record, known.line) < (excluded.record, excluded.line)",
            )
            .bind(&self.source)
            .bind(&names)
            .execute(&mut *table)
            .await
            .with_context(refused)?;
            table.commit().await.with_context(refused)?;
            return Ok(0);
        };
        let mut counted = 0;
        // The first file is counted with its line, each one after it on its own.
        while let Some(files) = self.count_next(&mut table, rule, at_hand).await? {
            counted += files;
            table.commit().await.with_context(refused)?;
            table = self.locked(tables).await?;
        }
        table.commit().await.with_context(refused)?;
        Ok(counted)
    }

    /// A transaction no other of the source runs beside.
    async fn locked(&self, tables: &PgPool) -> anyhow::Result<Transaction<'static, Postgres>> {
        let mut table = tables.begin().await.context("failed to begin")?;
        sqlx::query("SELECT pg_advisory_xact_lock(hashtextextended('collect.received ' || $1, 0))")
            .bind(&self.source)
            .execute(&mut *table)
            .await
            .with_context(|| format!("failed to wait for {}", self.source))?;
        Ok(table)
    }

    /// Counts the answers of the oldest file `rule` has not counted: how many files it read, 0 when they are to be counted
    /// anew. None when each is counted.
    async fn count_next(
        &self,
        table: &mut Transaction<'static, Postgres>,
        rule: Rule,
        at_hand: Option<(&str, &[u8])>,
    ) -> anyhow::Result<Option<usize>> {
        let refused = || format!("failed to count the answers of {}", self.source);
        let next: Option<(String, i32, String, DateTime<Utc>, bool)> = sqlx::query_as(
            "SELECT record, line, object_key, collected_at,
                    EXISTS (SELECT FROM collect.received AS after
                             WHERE after.source = next.source AND after.counted IS NOT NULL
                               AND (after.record, after.line) >= (next.record, next.line))
               FROM collect.received AS next
              WHERE source = $1 AND object_key IS NOT NULL AND counted IS DISTINCT FROM $2
              ORDER BY record, line
              LIMIT 1",
        )
        .bind(&self.source)
        .bind(rule.version)
        .fetch_optional(&mut **table)
        .await
        .with_context(refused)?;
        let Some((record, line, key, at, out_of_turn)) = next else {
            return Ok(None);
        };
        if out_of_turn {
            // Files after it are counted, or another version of the rule counted it. An answer is told by the ones before
            // it, so every file is counted again from the first.
            for forget in [
                "UPDATE collect.received SET counted = NULL WHERE source = $1 AND counted IS NOT NULL",
                "DELETE FROM collect.known WHERE source = $1",
            ] {
                let forgotten = sqlx::query(forget).bind(&self.source);
                forgotten
                    .execute(&mut **table)
                    .await
                    .with_context(refused)?;
            }
            return Ok(Some(0));
        }
        let read;
        let body = match at_hand {
            Some((held, body)) if held == key => body,
            _ => {
                let back = self.storage.read_object_bytes(&key).await;
                read = back.with_context(|| format!("failed to read {key} back"))?;
                read.as_slice()
            }
        };
        let unread = || format!("failed to read the lines of {key}");
        let mut seen = Seen::known(&mut **table, &self.source).await?;
        let told = seen.count(body, rule.told, at).with_context(unread)?;
        let (items, now): (Vec<String>, Vec<String>) = told.into_iter().unzip();
        sqlx::query(
            "INSERT INTO collect.known (source, item, now, at, record, line)
             SELECT $1, told.item, told.now, $4, $5, $6
               FROM unnest($2::text[], $3::text[]) AS told(item, now)
             ON CONFLICT (source, item) DO UPDATE
                SET now = excluded.now, at = excluded.at, record = excluded.record, line = excluded.line",
        )
        .bind(&self.source)
        .bind(items)
        .bind(now)
        .bind(at)
        .bind(&record)
        .bind(line)
        .execute(&mut **table)
        .await
        .with_context(refused)?;
        sqlx::query(
            "UPDATE collect.received SET counted = $4 WHERE source = $1 AND record = $2 AND line = $3",
        )
        .bind(&self.source)
        .bind(&record)
        .bind(line)
        .bind(rule.version)
        .execute(&mut **table)
        .await
        .with_context(refused)?;
        Ok(Some(1))
    }

    /// Whether the file of `record` is another than the last one it could take the place of.
    async fn took_a_place(&self, tables: &PgPool, record: &str) -> anyhow::Result<bool> {
        sqlx::query_scalar(
            "SELECT now.object_key IS DISTINCT FROM (
                        SELECT before.object_key FROM collect.received AS before
                         WHERE before.source = now.source AND before.file = now.file
                           AND (before.record, before.line) < (now.record, now.line)
                         ORDER BY before.record DESC, before.line DESC
                         LIMIT 1)
               FROM collect.received AS now
              WHERE now.source = $1 AND now.record = $2 AND now.line = 1",
        )
        .bind(&self.source)
        .bind(record)
        .fetch_one(tables)
        .await
        .with_context(|| format!("failed to read what came before {record}"))
    }
}

/// Reads into the tables every record among `keys`, what Bronze holds, that they lack: what runs left, and all of them when
/// the database was lost. Returns how many.
///
/// # Errors
/// The store or the database refuses, or a file whose answers are to be counted cannot be read.
pub async fn index(
    tables: &PgPool,
    storage: &dyn ObjectStorageService,
    keys: impl Iterator<Item = &str>,
) -> anyhow::Result<usize> {
    let (sources, names): (Vec<&str>, Vec<&str>) = keys.filter_map(record_at).unzip();
    let lacked: Vec<(String, String)> = sqlx::query_as(
        "SELECT told.source, told.record
           FROM unnest($1::text[], $2::text[]) AS told(source, record)
          WHERE NOT EXISTS (SELECT FROM collect.received AS held
                             WHERE held.source = told.source AND held.record = told.record)
          ORDER BY told.source, told.record COLLATE \"C\"",
    )
    .bind(sources)
    .bind(names)
    .fetch_all(tables)
    .await
    .context("failed to read which records the tables lack")?;
    let count = lacked.len();
    let mut of_source = BTreeMap::<String, Vec<String>>::new();
    for (source, name) in lacked {
        of_source.entry(source).or_default().push(name);
    }
    for (source, names) in of_source {
        let ledger = Ledger {
            rule: sources::rule_of(&source)?,
            source,
            storage,
            tables: Some(tables.clone()),
            at: Utc::now(),
        };
        ledger.read_in(tables, &names).await?;
    }
    Ok(count)
}

/// Writes down each of `files`, which Bronze holds of `source` and no record tells of. Its record stands where the store got
/// the file, before those of what came since: an edition that was left behind never takes a newer one's place.
///
/// # Errors
/// The store or the database refuses, or a file is there no more.
pub async fn tell(
    tables: &PgPool,
    storage: &dyn ObjectStorageService,
    files_in: &dyn ObjectStorageStreamingService,
    source: &str,
    files: &[Untold],
) -> anyhow::Result<()> {
    let ledger = Ledger {
        source: source.to_owned(),
        storage,
        tables: Some(tables.clone()),
        rule: sources::rule_of(source)?,
        at: Utc::now(),
    };
    let mut names = Vec::new();
    for Untold {
        key,
        bytes,
        since,
        day,
    } in files
    {
        let mut sha256 = bronze_content_object_key_checksum(key).map(str::to_owned);
        if sha256.is_none() {
            sha256 = storage.read_object_sha256(key).await?;
        }
        if sha256.is_none() {
            let read = files_in.read_object_sha256_and_size_by_rehash(key).await?;
            sha256 = read.map(|read| read.checksum_sha256);
        }
        let sha256 = sha256.with_context(|| format!("{key} is there no more"))?;
        let mut next = *since - TimeDelta::microseconds(1);
        let moments = || {
            next += TimeDelta::microseconds(1);
            next
        };
        // Neither what the provider called it nor the run that received it is known.
        let line = json!({
            "day": day, "object": {"key": key, "sha256": sha256, "bytes": bytes},
            "collected_at": to_the_microsecond(*since), "told_at": to_the_microsecond(ledger.at),
        });
        names.push(ledger.write_at(line, moments).await?.0);
    }
    names.sort();
    ledger.read_in(tables, &names).await?;
    Ok(())
}

/// The source whose record lies at `key` of Bronze, and its name; none of a file the source gave.
#[must_use]
pub fn record_at(key: &str) -> Option<(&str, &str)> {
    let (source, name) = key
        .strip_prefix("bronze/source=")?
        .split_once("/received/")?;
    (!source.contains('/')).then_some((source, name.strip_suffix(".json")?))
}

/// The Dagster run this process is part of; an id of its own when it is part of none.
fn run() -> Uuid {
    static RUN: OnceLock<Uuid> = OnceLock::new();
    *RUN.get_or_init(|| {
        let run = pipes::run_id().and_then(|run| run.parse().ok());
        run.unwrap_or_else(Uuid::new_v4)
    })
}

/// Now, and later than every moment this process was told before.
fn moment() -> DateTime<Utc> {
    static LAST: AtomicI64 = AtomicI64::new(0);
    let now = Utc::now().timestamp_micros();
    let next = |last: i64| now.max(last + 1);
    let last = LAST.update(Ordering::AcqRel, Ordering::Acquire, next);
    DateTime::from_timestamp_micros(next(last)).unwrap_or_else(Utc::now)
}

/// When the record `name` was written.
fn written_at(name: &str) -> Option<NaiveDateTime> {
    let (at, _) = name.split_once('-')?;
    NaiveDateTime::parse_from_str(at, WRITTEN).ok()
}

fn to_the_microsecond(at: DateTime<Utc>) -> String {
    at.to_rfc3339_opts(SecondsFormat::Micros, true)
}

fn without_nulls(line: &JsonValue) -> JsonValue {
    match line {
        JsonValue::Object(fields) => fields
            .iter()
            .filter(|(_, field)| !field.is_null())
            .map(|(name, field)| (name.clone(), without_nulls(field)))
            .collect(),
        other => other.clone(),
    }
}

/// The newest object `source` was given of each of `checksums`, by SHA-256.
///
/// # Errors
/// The database refuses.
pub async fn objects_of<'a>(
    tables: &PgPool,
    source: &str,
    checksums: impl Iterator<Item = &'a str>,
) -> anyhow::Result<BTreeMap<String, (String, i64)>> {
    let rows: Vec<(String, String, i64)> = sqlx::query_as(
        "SELECT DISTINCT ON (sha256) sha256, object_key, bytes
           FROM collect.received
          WHERE source = $1 AND sha256 = ANY($2)
          ORDER BY sha256, record DESC, line DESC",
    )
    .bind(source)
    .bind(checksums.collect::<Vec<_>>())
    .fetch_all(tables)
    .await
    .with_context(|| format!("failed to read the objects of {source}"))?;
    Ok(rows
        .into_iter()
        .map(|(sha256, key, bytes)| (sha256, (key, bytes)))
        .collect())
}

/// Every line written down of `source`, in order.
///
/// # Errors
/// The store does not give a record back.
#[cfg(any(test, feature = "test-fixtures"))]
pub async fn lines_of(
    storage: &dyn ObjectStorageService,
    source: &str,
) -> anyhow::Result<Vec<JsonValue>> {
    let prefix = format!("bronze/source={source}/received/");
    let mut lines = Vec::new();
    for key in storage.list_keys_after(&prefix, &prefix).await? {
        let mut record: JsonValue =
            serde_json::from_slice(&storage.read_object_bytes(&key).await?)?;
        if let JsonValue::Array(some) = record["received"].take() {
            lines.extend(some);
        }
    }
    Ok(lines)
}

#[cfg(test)]
mod tests;
