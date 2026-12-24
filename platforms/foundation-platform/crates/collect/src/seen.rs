//! What a source has given already: `collect.seen`, an append-only ledger whose last row of an item is its state.
//!
//! `landed` rows are the Bronze ledger's own facts, so a ledger that lost them is filled from it again when it is
//! [`Seen::load`]ed: a run killed between the Bronze commit and its row here, or a table made after the objects. `noted`
//! rows are what the provider said of an item (the file an earlier edition names, the day the current one stands for),
//! and asking again tells it again.

use std::collections::BTreeMap;

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use foundation_shared_kernel::ids::IngestionRunId;
use sqlx::PgPool;
use uuid::Uuid;

/// The last thing an item gave.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Given {
    fingerprint: String,
    at: DateTime<Utc>,
}

/// What one Bronze source has given, as this run found it and has added to it.
pub struct Seen {
    ledger: Option<PgPool>,
    source: String,
    items: BTreeMap<String, Given>,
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
                .map(|(item, fingerprint, at)| (item, Given { fingerprint, at }))
                .collect(),
            last_landed,
        })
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
        let given = Given {
            fingerprint: fingerprint.to_owned(),
            at,
        };
        self.items.insert(item.to_owned(), given);
        Ok(())
    }
}

#[cfg(test)]
mod tests;
