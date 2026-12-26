//! What a source has given already: `collect.seen`, an append-only ledger whose last row of an item is its state.
//!
//! `landed` rows are the Bronze ledger's own facts, so a ledger that lost them is filled from it again when it is
//! [`Seen::load`]ed: a run killed between the Bronze commit and its row here, or a table made after the objects. `noted`
//! rows are what the provider said of an item (the file an earlier edition names, the day the current one stands for),
//! and asking again tells it again. Of a source whose objects each hold many answers the `noted` rows are what the lines of
//! its landed objects tell ([`Seen::load_answers`]), so they too are made again from Bronze.

use std::{collections::BTreeMap, io::BufRead as _};

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use flate2::read::MultiGzDecoder;
use foundation_outbox::ObjectStorageService;
use foundation_shared_kernel::ids::IngestionRunId;
use serde_json::Value as JsonValue;
use sqlx::PgPool;
use uuid::Uuid;

/// The last thing an item gave.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Given {
    fingerprint: String,
    at: DateTime<Utc>,
}

/// What the lines of one landed object tell of the items they answer, given what was seen before them.
pub type Told = fn(
    &Seen,
    &mut dyn Iterator<Item = anyhow::Result<JsonValue>>,
) -> anyhow::Result<BTreeMap<String, String>>;

/// What one Bronze source has given, as this run found it and has added to it.
pub struct Seen {
    ledger: Option<PgPool>,
    source: String,
    items: BTreeMap<String, Given>,
    last_landed: Option<(String, DateTime<Utc>)>,
}

impl Seen {
    /// Nothing seen and nothing kept: of a source that only lands.
    #[must_use]
    pub fn nothing(source: &str) -> Self {
        Self {
            ledger: None,
            source: source.to_owned(),
            items: BTreeMap::new(),
            last_landed: None,
        }
    }

    /// What `ledger` holds of `source`, the landings Bronze records and it does not added first.
    ///
    /// # Errors
    /// The database refuses.
    pub async fn load(ledger: &PgPool, source: &str) -> anyhow::Result<Self> {
        sqlx::query(
            "INSERT INTO collect.seen (source, item, fingerprint, state, run_id, seen_at)
             SELECT held.source, held.item, held.fingerprint, 'landed', held.run_id, held.seen_at
               FROM collect.seen_in_bronze AS held
              WHERE held.source = $1
                AND NOT EXISTS (
                    SELECT FROM collect.seen
                     WHERE seen.source = held.source AND seen.item = held.item
                       AND seen.run_id = held.run_id AND seen.fingerprint = held.fingerprint)
              ORDER BY held.seen_at, held.item",
        )
        .bind(source)
        .execute(ledger)
        .await
        .with_context(|| format!("failed to fill collect.seen of {source} from Bronze"))?;
        Self::read(ledger, source).await
    }

    /// As [`Self::load`], for a source whose gzip JSON Lines objects each hold many answers. What the lines of an object not
    /// counted yet tell is noted with its landing, as of when it was collected; a run only lands, and the next load counts it.
    ///
    /// # Errors
    /// The database refuses, or an object cannot be read back.
    pub async fn load_answers(
        ledger: &PgPool,
        source: &str,
        storage: &dyn ObjectStorageService,
        told: Told,
    ) -> anyhow::Result<Self> {
        let mut seen = Self::read(ledger, source).await?;
        let uncounted: Vec<(String, String, String, Uuid, DateTime<Utc>)> = sqlx::query_as(
            "SELECT object.object_key, held.item, held.fingerprint, held.run_id, held.seen_at
               FROM collect.seen_in_bronze AS held
               JOIN catalog.source_catalog AS source ON source.slug = held.source
               JOIN catalog.bronze_object AS object
                 ON object.source_catalog_id = source.id AND object.ingestion_run_id = held.run_id
                    AND object.checksum_sha256 = held.fingerprint
              WHERE held.source = $1
                AND NOT EXISTS (
                    SELECT FROM collect.seen
                     WHERE seen.source = held.source AND seen.item = held.item
                       AND seen.run_id = held.run_id AND seen.fingerprint = held.fingerprint)
              ORDER BY held.seen_at, object.object_key",
        )
        .bind(source)
        .fetch_all(ledger)
        .await
        .with_context(|| format!("failed to read what Bronze holds of {source}"))?;
        for (key, item, sha256, run, at) in uncounted {
            let object = storage
                .read_object_bytes(&key)
                .await
                .with_context(|| format!("failed to read {key} back"))?;
            let (items, fingerprints): (Vec<_>, Vec<_>) = seen
                .count(&object, told, at)
                .with_context(|| format!("failed to read the lines of {key}"))?
                .into_iter()
                .unzip();
            sqlx::query(
                "WITH landed AS (
                    INSERT INTO collect.seen (source, item, fingerprint, state, run_id, seen_at)
                    VALUES ($1, $2, $3, 'landed', $4, $5))
                 INSERT INTO collect.seen (source, item, fingerprint, state, seen_at)
                 SELECT $1, item, fingerprint, 'noted', $5
                   FROM unnest($6::text[], $7::text[]) AS answered(item, fingerprint)",
            )
            .bind(source)
            .bind(&item)
            .bind(&sha256)
            .bind(run)
            .bind(at)
            .bind(items)
            .bind(fingerprints)
            .execute(ledger)
            .await
            .with_context(|| format!("failed to record what {key} answered"))?;
            seen.give(&item, &sha256, at);
            seen.last_landed = Some((item, at));
        }
        Ok(seen)
    }

    /// Adds what the lines of a gzip JSON Lines `object` tell, and returns it.
    ///
    /// # Errors
    /// The object is none.
    pub fn count(
        &mut self,
        object: &[u8],
        told: Told,
        at: DateTime<Utc>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let mut lines = std::io::BufReader::new(MultiGzDecoder::new(object))
            .lines()
            .map(|line| Ok(serde_json::from_str(&line?)?));
        let told = told(self, &mut lines)?;
        for (item, fingerprint) in &told {
            self.give(item, fingerprint, at);
        }
        Ok(told)
    }

    async fn read(ledger: &PgPool, source: &str) -> anyhow::Result<Self> {
        let items = sqlx::query_as::<_, (String, String, DateTime<Utc>)>(
            "SELECT DISTINCT ON (item) item, fingerprint, seen_at
               FROM collect.seen
              WHERE source = $1
              ORDER BY item, seen_at DESC, id DESC",
        )
        .bind(source)
        .fetch_all(ledger)
        .await
        .with_context(|| format!("failed to read collect.seen of {source}"))?;
        let last_landed = sqlx::query_as::<_, (String, DateTime<Utc>)>(
            "SELECT item, seen_at FROM collect.seen
              WHERE source = $1 AND state = 'landed'
              ORDER BY seen_at DESC, id DESC LIMIT 1",
        )
        .bind(source)
        .fetch_optional(ledger)
        .await
        .with_context(|| format!("failed to read the last landing of {source}"))?;
        Ok(Self {
            ledger: Some(ledger.clone()),
            source: source.to_owned(),
            items: items
                .into_iter()
                .map(|(item, fingerprint, at)| (item, Given { fingerprint, at }))
                .collect(),
            last_landed,
        })
    }

    /// Every item, its last fingerprint and when it gave that.
    pub fn items(&self) -> impl Iterator<Item = (&str, &str, DateTime<Utc>)> {
        self.items
            .iter()
            .map(|(item, given)| (item.as_str(), given.fingerprint.as_str(), given.at))
    }

    /// The last fingerprint of `item`; none when it was never seen.
    #[must_use]
    pub fn get(&self, item: &str) -> Option<&str> {
        self.items.get(item).map(|given| given.fingerprint.as_str())
    }

    /// When `item` gave its last fingerprint.
    #[must_use]
    pub fn when(&self, item: &str) -> Option<DateTime<Utc>> {
        self.items.get(item).map(|given| given.at)
    }

    /// The last fingerprint of the greatest item whose name starts with `prefix`.
    #[must_use]
    pub fn last_under(&self, prefix: &str) -> Option<&str> {
        self.items
            .range(prefix.to_owned()..)
            .take_while(|(item, _)| item.starts_with(prefix))
            .last()
            .map(|(_, given)| given.fingerprint.as_str())
    }

    /// The item that landed last.
    #[must_use]
    pub fn last_landed(&self) -> Option<&str> {
        self.last_landed.as_ref().map(|(item, _)| item.as_str())
    }

    /// When the run that landed the last of them started.
    #[must_use]
    pub fn last_landed_at(&self) -> Option<DateTime<Utc>> {
        self.last_landed.as_ref().map(|(_, at)| *at)
    }

    /// Records that `item` landed in Bronze in `run`, its fingerprint the object's SHA-256.
    pub(crate) async fn landed(
        &mut self,
        item: &str,
        fingerprint: &str,
        run: IngestionRunId,
        at: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        self.keep(item, fingerprint, Some(run.as_uuid()), at)
            .await?;
        self.last_landed = Some((item.to_owned(), at));
        Ok(())
    }

    /// Records what the provider says of `item`, when it says something new.
    ///
    /// # Errors
    /// The database refuses.
    pub async fn note(
        &mut self,
        item: &str,
        fingerprint: &str,
        at: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        if self.get(item) == Some(fingerprint) {
            return Ok(());
        }
        self.keep(item, fingerprint, None, at).await
    }

    async fn keep(
        &mut self,
        item: &str,
        fingerprint: &str,
        landed_in: Option<Uuid>,
        at: DateTime<Utc>,
    ) -> anyhow::Result<()> {
        if let Some(ledger) = &self.ledger {
            sqlx::query(
                "INSERT INTO collect.seen (source, item, fingerprint, state, run_id, seen_at)
                 VALUES ($1, $2, $3, CASE WHEN $4::uuid IS NULL THEN 'noted' ELSE 'landed' END, $4, $5)",
            )
            .bind(&self.source)
            .bind(item)
            .bind(fingerprint)
            .bind(landed_in)
            .bind(at)
            .execute(ledger)
            .await
            .with_context(|| format!("failed to record {item} of {} as seen", self.source))?;
        }
        self.give(item, fingerprint, at);
        Ok(())
    }

    fn give(&mut self, item: &str, fingerprint: &str, at: DateTime<Utc>) {
        let given = Given {
            fingerprint: fingerprint.to_owned(),
            at,
        };
        self.items.insert(item.to_owned(), given);
    }
}

#[cfg(test)]
mod tests;
