//! What a source has given already, as one run knows it: the last word of each item (`collect.known`) and its last file.

use std::{collections::BTreeMap, io::BufRead as _};

use anyhow::Context as _;
use chrono::{DateTime, Utc};
use flate2::read::MultiGzDecoder;
use serde_json::Value as JsonValue;
use sqlx::{PgExecutor, PgPool};

/// The last thing an item gave.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Given {
    now: String,
    at: DateTime<Utc>,
}

/// The lines of a file, as they come.
pub type Lines<'a> = &'a mut dyn Iterator<Item = anyhow::Result<JsonValue>>;

/// What the lines of one landed file tell of the items they answer, given what was seen before them.
pub type Told = fn(&Seen, Lines<'_>) -> anyhow::Result<BTreeMap<String, String>>;

/// What one source has given, as this run found it and has added to it.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Seen {
    items: BTreeMap<String, Given>,
    /// The item of the last file, and when the run that landed it started; a file that holds many answers is of no item.
    last_landed: Option<(Option<String>, DateTime<Utc>)>,
}

impl Seen {
    /// What the tables hold of `source`.
    ///
    /// # Errors
    /// The database refuses.
    pub async fn read(tables: &PgPool, source: &str) -> anyhow::Result<Self> {
        let mut seen = Self::known(tables, source).await?;
        seen.last_landed = sqlx::query_as(
            "SELECT item, collected_at FROM collect.landed
              WHERE source = $1 ORDER BY record DESC, line DESC LIMIT 1",
        )
        .bind(source)
        .fetch_optional(tables)
        .await
        .with_context(|| format!("failed to read the last landing of {source}"))?;
        Ok(seen)
    }

    /// The last word of each item of `source`.
    pub(crate) async fn known(tables: impl PgExecutor<'_>, source: &str) -> anyhow::Result<Self> {
        let items: Vec<(String, String, DateTime<Utc>)> =
            sqlx::query_as("SELECT item, now, at FROM collect.known WHERE source = $1")
                .bind(source)
                .fetch_all(tables)
                .await
                .with_context(|| format!("failed to read what is known of {source}"))?;
        Ok(Self {
            items: items
                .into_iter()
                .map(|(item, now, at)| (item, Given { now, at }))
                .collect(),
            last_landed: None,
        })
    }

    /// Adds what the lines of `file`, gzip JSON Lines collected at `at`, tell, and returns it.
    ///
    /// # Errors
    /// The file is none.
    pub fn count(
        &mut self,
        file: &[u8],
        told: Told,
        at: DateTime<Utc>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let mut lines = std::io::BufReader::new(MultiGzDecoder::new(file))
            .lines()
            .map(|line| Ok(serde_json::from_str(&line?)?));
        self.hear(&mut lines, told, at)
    }

    /// Adds what `lines` tell, and returns it.
    ///
    /// # Errors
    /// A line is no answer.
    pub fn hear(
        &mut self,
        lines: Lines<'_>,
        told: Told,
        at: DateTime<Utc>,
    ) -> anyhow::Result<BTreeMap<String, String>> {
        let told = told(self, lines)?;
        for (item, now) in &told {
            self.give(item, now, at);
        }
        Ok(told)
    }

    /// Every item, its last word and when it gave that.
    pub fn items(&self) -> impl Iterator<Item = (&str, &str, DateTime<Utc>)> {
        self.items
            .iter()
            .map(|(item, given)| (item.as_str(), given.now.as_str(), given.at))
    }

    /// The last word of `item`; none when it was never seen.
    #[must_use]
    pub fn get(&self, item: &str) -> Option<&str> {
        self.items.get(item).map(|given| given.now.as_str())
    }

    /// When `item` gave its last word.
    #[must_use]
    pub fn when(&self, item: &str) -> Option<DateTime<Utc>> {
        self.items.get(item).map(|given| given.at)
    }

    /// The last word of the greatest item whose name starts with `prefix`.
    #[must_use]
    pub fn last_under(&self, prefix: &str) -> Option<&str> {
        self.items
            .range(prefix.to_owned()..)
            .take_while(|(item, _)| item.starts_with(prefix))
            .last()
            .map(|(_, given)| given.now.as_str())
    }

    /// The item that landed last.
    #[must_use]
    pub fn last_landed(&self) -> Option<&str> {
        self.last_landed.as_ref()?.0.as_deref()
    }

    /// When the run that landed the last file started.
    #[must_use]
    pub fn last_landed_at(&self) -> Option<DateTime<Utc>> {
        self.last_landed.as_ref().map(|(_, at)| *at)
    }

    /// Adds what `item` gives now.
    pub fn give(&mut self, item: &str, now: &str, at: DateTime<Utc>) {
        let given = Given {
            now: now.to_owned(),
            at,
        };
        self.items.insert(item.to_owned(), given);
    }

    /// Adds that a file landed, of `item` when it is of one.
    pub(crate) fn landed(&mut self, item: Option<&str>, at: DateTime<Utc>) {
        self.last_landed = Some((item.map(str::to_owned), at));
    }
}

#[cfg(test)]
mod tests;
