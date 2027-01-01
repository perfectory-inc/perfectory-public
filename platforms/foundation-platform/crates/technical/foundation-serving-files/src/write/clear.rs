//! Clearing away what no answer is read from any more.
//!
//! The pointer's lists say what stays, and nothing else does: a file is not known by the lane that made it, so those of a
//! run that failed, of a list that stepped down and of a lane that is no more all go the same way.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use anyhow::ensure;
use chrono::{DateTime, TimeDelta, Utc};
use futures_util::stream::{self, TryStreamExt as _};
use serde::Serialize;

use super::{Store, Writer};
use crate::shape::{dataset_of, file_key, list_key, Name};

/// How long what no list names is left alone. A run puts its files first and names them last, and none lasts longer.
const LEFT_ALONE: TimeDelta = TimeDelta::days(1);

/// How many files are taken away at a time.
const AT_ONCE: usize = 32;

/// A store that tells what lies in it, and takes it away.
pub trait Shelves: Store {
    /// All that lies under `prefix`.
    fn lying(&self, prefix: &str) -> impl Future<Output = anyhow::Result<Vec<Lying>>> + Send;

    /// Takes away what lies at `key`.
    fn remove(&self, key: &str) -> impl Future<Output = anyhow::Result<()>> + Send;
}

/// Something that lies in the store.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lying {
    /// Where.
    pub key: String,
    /// How many bytes it has.
    pub bytes: u64,
    /// Since when.
    pub since: DateTime<Utc>,
}

/// What a clearing did, or would do, by dataset.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Cleared {
    /// What it took away.
    pub gone: BTreeMap<String, Count>,
    /// What stays.
    pub stays: BTreeMap<String, Count>,
    /// The datasets no lane makes any more, which it took out of service.
    pub out_of_service: BTreeSet<String>,
}

/// So many files and lists.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Count {
    /// How many.
    pub files: u64,
    /// Their bytes.
    pub bytes: u64,
}

impl<S: Shelves> Writer<S> {
    /// Takes away the files and the lists that no list of the pointer names and that have lain there for a day at `now`.
    ///
    /// A dataset that is not among `made`, those that a lane makes, goes out of service first, and its files a day later.
    /// It does so only once its list has lain there for a day: a lane newer than the caller may have made it.
    ///
    /// A `preview` says the same and moves nothing.
    ///
    /// # Errors
    ///
    /// The pointer names no dataset that a lane makes, as where there is none; its lists name no file, or one of them cannot
    /// be read: then nothing is taken away. Or the store fails.
    pub async fn clear(
        &self,
        made: &BTreeSet<String>,
        now: DateTime<Utc>,
        preview: bool,
    ) -> anyhow::Result<Cleared> {
        // What lies there is asked before what is named: a run that ends meanwhile names what it put itself.
        let lying = self.store.lying("serving/").await?;
        let old: BTreeSet<&str> = lying
            .iter()
            .filter(|file| now - file.since >= LEFT_ALONE)
            .map(|file| file.key.as_str())
            .collect();
        let gone = |dataset: &str, list: &Name| {
            !made.contains(dataset) && old.contains(list_key(dataset, list).as_str())
        };

        let (before, _) = self.pointer().await?;
        ensure!(
            before.lists().any(|(dataset, _)| made.contains(dataset)),
            "the pointer names no dataset that a lane makes"
        );
        let pointer = if preview {
            before.clone().without(gone, now)
        } else {
            self.turn(|pointer| Ok(pointer.without(gone, now))).await?;
            self.pointer().await?.0
        };
        let mut named = BTreeSet::new();
        let mut files = 0;
        for (dataset, name) in pointer.lists() {
            let list = self.list(dataset, name).await?;
            files += list.files().len();
            named.extend(
                list.files()
                    .iter()
                    .map(|line| file_key(dataset, &line.name)),
            );
            named.insert(list_key(dataset, name));
        }
        ensure!(files > 0, "the lists name no file");

        let mut cleared = Cleared::default();
        cleared
            .out_of_service
            .extend(before.edition.datasets.into_keys());
        let stays = |dataset: &String| pointer.edition.datasets.contains_key(dataset);
        cleared.out_of_service.retain(|dataset| !stays(dataset));
        let mut unnamed = Vec::new();
        for file in &lying {
            let Some(dataset) = dataset_of(&file.key) else {
                continue;
            };
            let count = if old.contains(file.key.as_str()) && !named.contains(&file.key) {
                unnamed.push(file.key.clone());
                &mut cleared.gone
            } else {
                &mut cleared.stays
            };
            let count = count.entry(dataset.to_owned()).or_default();
            count.files += 1;
            count.bytes += file.bytes;
        }
        if preview {
            return Ok(cleared);
        }
        stream::iter(unnamed.into_iter().map(Ok))
            .try_for_each_concurrent(AT_ONCE, |key: String| async move {
                self.store.remove(&key).await
            })
            .await?;
        Ok(cleared)
    }
}
