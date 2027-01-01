//! The bucket for tests, of this crate and of who reads or writes through it: what lies there, and what was asked of it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::{ready, Future};
use std::ops::Range;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context as _;
use arrow_array::RecordBatch;
use bytes::Bytes;
use chrono::{DateTime, Utc};
use serde_json::{json, Map};
use tokio::sync::Mutex;

use crate::customer::Service;
use crate::shape::{file_key, file_of, list_key, FileLine, List, Name, Pointer, EDITION_KEY};
use crate::write::clear::{Lying, Shelves};
use crate::{read, write};

/// The run that puts there what no writer does.
pub const RUN: &str = "0a1b2c3d";

/// What another run does.
type Rival = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;

/// The bucket, in memory: what lies there, and everything it was asked for.
#[derive(Default)]
pub struct Shelf {
    /// What lies there.
    pub objects: Mutex<BTreeMap<String, Bytes>>,
    /// When each of them was put.
    since: Mutex<BTreeMap<String, DateTime<Utc>>>,
    /// Every read, first to last.
    pub reads: Mutex<Vec<(String, Option<Range<u64>>)>>,
    /// How the next reads go wrong, first to last.
    pub trouble: Mutex<VecDeque<Trouble>>,
    puts: Mutex<Vec<String>>,
    /// What happens right before the pointer is moved next.
    pub rival: Mutex<Option<Rival>>,
    /// The pointer's next move is made, and its answer says it was not.
    pub answer_lost: AtomicBool,
}

/// How a read goes wrong.
pub enum Trouble {
    /// It is never answered.
    NoAnswer,
    /// It fails at once.
    Refusal,
    /// It is answered after this long.
    Late(Duration),
}

impl read::Store for Arc<Shelf> {
    async fn read(&self, key: &str, range: Option<Range<u64>>) -> anyhow::Result<Bytes> {
        self.reads
            .lock()
            .await
            .push((key.to_owned(), range.clone()));
        let trouble = self.trouble.lock().await.pop_front();
        match trouble {
            Some(Trouble::NoAnswer) => std::future::pending().await,
            Some(Trouble::Refusal) => anyhow::bail!("refused"),
            Some(Trouble::Late(by)) => tokio::time::sleep(by).await,
            None => {}
        }
        let object = self
            .objects
            .lock()
            .await
            .get(key)
            .cloned()
            .context("no such object")?;
        Ok(match range {
            Some(range) => object.slice(usize::try_from(range.start)?..usize::try_from(range.end)?),
            None => object,
        })
    }
}

/// As S3's own: the same bytes have the same.
fn version(bytes: &Bytes) -> String {
    Name::of(bytes, RUN).sha256
}

impl write::Store for Arc<Shelf> {
    async fn put(&self, key: &str, bytes: Bytes) -> anyhow::Result<()> {
        self.puts.lock().await.push(key.to_owned());
        Shelf::put(self, key.to_owned(), bytes).await;
        Ok(())
    }

    async fn put_file(&self, key: &str, path: &Path) -> anyhow::Result<()> {
        write::Store::put(self, key, std::fs::read(path)?.into()).await
    }

    async fn pointer(&self) -> anyhow::Result<Option<(Bytes, String)>> {
        let there = self.objects.lock().await.contains_key(EDITION_KEY);
        if !there {
            return Ok(None);
        }
        let bytes = read::Store::read(self, EDITION_KEY, None).await?;
        let version = version(&bytes);
        Ok(Some((bytes, version)))
    }

    async fn move_pointer(&self, bytes: Bytes, held: Option<&str>) -> anyhow::Result<bool> {
        let rival = self.rival.lock().await.take();
        if let Some(rival) = rival {
            rival.await?;
        }
        let there = self.objects.lock().await.get(EDITION_KEY).map(version);
        if there.as_deref() != held {
            return Ok(false);
        }
        write::Store::put(self, EDITION_KEY, bytes).await?;
        Ok(!self.answer_lost.swap(false, Ordering::Relaxed))
    }
}

impl Shelves for Arc<Shelf> {
    async fn lying(&self, prefix: &str) -> anyhow::Result<Vec<Lying>> {
        let since = self.since.lock().await.clone();
        let objects = self.objects.lock().await.clone();
        let there = objects
            .into_iter()
            .filter(|(key, _)| key.starts_with(prefix));
        let lying = there.map(|(key, bytes)| {
            Ok(Lying {
                bytes: u64::try_from(bytes.len())?,
                since: since[&key],
                key,
            })
        });
        lying.collect()
    }

    async fn remove(&self, key: &str) -> anyhow::Result<()> {
        let there = self.objects.lock().await.remove(key);
        there.map(drop).context("no such object")
    }
}

impl Shelf {
    /// Puts an object there.
    pub async fn put(&self, key: String, bytes: impl Into<Bytes>) {
        self.since.lock().await.insert(key.clone(), Utc::now());
        self.objects.lock().await.insert(key, bytes.into());
    }

    /// Writes a dataset's files, one for each batch, and their list. Its name in an edition.
    ///
    /// # Errors
    ///
    /// The rows are not in the order of their keys.
    pub async fn dataset(&self, dataset: &str, files: &[RecordBatch]) -> anyhow::Result<Name> {
        let mut lines = Vec::new();
        for rows in files {
            let (bytes, line) = file_of(rows, 16, RUN)?;
            self.put(file_key(dataset, &line.name), bytes).await;
            lines.push(line);
        }
        self.list(dataset, lines).await
    }

    /// Writes the list of a dataset's files, which says nothing of what they were built from. Its name in an edition.
    ///
    /// # Errors
    ///
    /// The files are not in the order of their keys.
    pub async fn list(&self, dataset: &str, lines: Vec<FileLine>) -> anyhow::Result<Name> {
        let list = serde_json::to_vec(&List::new(lines, BTreeMap::new())?)?;
        let name = Name::of(&list, RUN);
        self.put(list_key(dataset, &name), list).await;
        Ok(name)
    }

    /// Puts an edition in service.
    pub async fn publish(&self, edition: &str, lists: &[(&str, &Name)]) {
        let datasets: Map<_, _> = lists
            .iter()
            .map(|(dataset, list)| ((*dataset).to_owned(), json!({ "list": list })))
            .collect();
        let pointer = json!({ "schema_version": 1, "edition": edition, "datasets": datasets });
        self.put(EDITION_KEY.to_owned(), pointer.to_string()).await;
    }

    /// The objects read since the last asking, in order.
    pub async fn read_since(&self) -> Vec<String> {
        self.reads
            .lock()
            .await
            .drain(..)
            .map(|(key, _)| key)
            .collect()
    }

    /// The objects put since the last asking, in order.
    pub async fn put_since(&self) -> Vec<String> {
        self.puts.lock().await.drain(..).collect()
    }

    /// The pointer; one that names nothing when there is none.
    ///
    /// # Errors
    ///
    /// What lies there is no pointer.
    pub async fn pointer(&self) -> anyhow::Result<Pointer> {
        let objects = self.objects.lock().await;
        Ok(match objects.get(EDITION_KEY) {
            Some(bytes) => serde_json::from_slice(bytes)?,
            None => Pointer::default(),
        })
    }
}

/// The service customers are answered by, for tests: what it answers, by the paths.
#[derive(Default)]
pub struct Answers {
    /// Its answers. Of a path that is not among them there is no such thing.
    pub bodies: Mutex<BTreeMap<String, String>>,
    /// The states of an edition it was asked in.
    pub states: Mutex<BTreeSet<String>>,
    /// It has not opened what it is asked for.
    pub shut: AtomicBool,
    /// What happens right before it answers next.
    pub rival: Mutex<Option<Rival>>,
}

impl Answers {
    /// One that answers so.
    #[must_use]
    pub fn of(bodies: BTreeMap<String, String>) -> Self {
        Self {
            bodies: Mutex::new(bodies),
            ..Self::default()
        }
    }
}

impl Service for Answers {
    fn opens(&self, _: &str) -> impl Future<Output = anyhow::Result<bool>> + Send {
        ready(Ok(!self.shut.load(Ordering::Relaxed)))
    }

    async fn ask(&self, path: &str, state: &str) -> anyhow::Result<Option<Bytes>> {
        let rival = self.rival.lock().await.take();
        if let Some(rival) = rival {
            rival.await?;
        }
        self.states.lock().await.insert(state.to_owned());
        let body = self.bodies.lock().await.get(path).cloned();
        Ok(body.map(Bytes::from))
    }
}
