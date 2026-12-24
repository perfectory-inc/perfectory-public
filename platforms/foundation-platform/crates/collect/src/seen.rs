//! What a source has given already: `collect.seen`, an append-only ledger whose last row of an item is its state.
//!
//! `landed` rows are the Bronze ledger's own facts, so a ledger that lost them is filled from it again when it is
//! [`Seen::load`]ed: a run killed between the Bronze commit and its row here, or a table made after the objects. `noted`
//! rows are what the provider said of an item (the file an earlier edition names, the day the current one stands for),
//! and asking again tells it again. A source whose objects each hold many answers is [`Seen::load_lines`]ed: there the
//! `noted` rows are what the lines of its landed objects answered.

use std::{collections::BTreeMap, io::BufRead as _};

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use flate2::read::MultiGzDecoder;
use foundation_outbox::ObjectStorageService;
use foundation_shared_kernel::ids::IngestionRunId;
use serde_json::Value as JsonValue;
use sqlx::PgPool;
use uuid::Uuid;

/// What one Bronze source has given, as this run found it and has added to it.
pub struct Seen {
    ledger: Option<PgPool>,
    source: String,
    items: BTreeMap<String, (String, DateTime<Utc>)>,
    last_landed: Option<String>,
}

impl Seen {
    /// Nothing seen and nothing kept.
    #[cfg(any(test, feature = "test-fixtures"))]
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
        let last_landed = sqlx::query_scalar::<_, String>(
            "SELECT item FROM collect.seen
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
                .map(|(item, fingerprint, at)| (item, (fingerprint, at)))
                .collect(),
            last_landed,
        })
    }

    /// As [`Self::load`], for a source whose gzip JSON Lines objects each hold many answers. `answer` names what one line
    /// answered, an item and its fingerprint. The answers of each object not counted yet are noted with its landing, as of
    /// when it was collected, so a run writes nothing here: the next one counts what it landed.
    ///
    /// # Errors
    /// The database refuses, or an object cannot be read back.
    pub async fn load_lines(
        ledger: &PgPool,
        source: &str,
        storage: &dyn ObjectStorageService,
        answer: impl Fn(&JsonValue) -> Option<(String, String)> + Send + Sync,
    ) -> anyhow::Result<Self> {
        let uncounted: Vec<(String, String, Uuid, DateTime<Utc>)> = sqlx::query_as(
            "SELECT held.item, held.fingerprint, held.run_id, held.seen_at
               FROM collect.seen_in_bronze AS held
              WHERE held.source = $1
                AND NOT EXISTS (
                    SELECT FROM collect.seen
                     WHERE seen.source = held.source AND seen.item = held.item
                       AND seen.run_id = held.run_id AND seen.fingerprint = held.fingerprint)
              ORDER BY held.seen_at, held.item",
        )
        .bind(source)
        .fetch_all(ledger)
        .await
        .with_context(|| format!("failed to read what Bronze holds of {source}"))?;
        for (key, sha256, run, at) in uncounted {
            let object = storage
                .read_object_bytes(&key)
                .await
                .with_context(|| format!("failed to read {key} back"))?;
            let (items, fingerprints): (Vec<_>, Vec<_>) = answers(&object, &answer)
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
            .bind(&key)
            .bind(sha256)
            .bind(run)
            .bind(at)
            .bind(items)
            .bind(fingerprints)
            .execute(ledger)
            .await
            .with_context(|| format!("failed to record what {key} answered"))?;
        }
        Self::load(ledger, source).await
    }

    /// The last fingerprint of `item`; none when it was never seen.
    #[must_use]
    pub fn get(&self, item: &str) -> Option<&str> {
        self.items
            .get(item)
            .map(|(fingerprint, _)| fingerprint.as_str())
    }

    /// Every item with its last fingerprint and when that was seen.
    pub fn items(&self) -> impl Iterator<Item = (&str, &str, DateTime<Utc>)> {
        self.items
            .iter()
            .map(|(item, (fingerprint, at))| (item.as_str(), fingerprint.as_str(), *at))
    }

    /// The item that landed last.
    #[must_use]
    pub fn last_landed(&self) -> Option<&str> {
        self.last_landed.as_deref()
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
        self.last_landed = Some(item.to_owned());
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
        self.items
            .insert(item.to_owned(), (fingerprint.to_owned(), at));
        Ok(())
    }
}

/// What the lines of a gzip JSON Lines object answered; the last line of an item counts.
fn answers(
    object: &[u8],
    answer: impl Fn(&JsonValue) -> Option<(String, String)>,
) -> anyhow::Result<BTreeMap<String, String>> {
    let mut answered = BTreeMap::new();
    for line in std::io::BufReader::new(MultiGzDecoder::new(object)).lines() {
        answered.extend(answer(&serde_json::from_str(&line?)?));
    }
    Ok(answered)
}

#[cfg(test)]
mod tests;
