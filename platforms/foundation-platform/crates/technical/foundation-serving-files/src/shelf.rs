//! The bucket of this crate's tests: what lies there, and what was asked of it.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::future::Future;
use std::ops::Range;
use std::path::Path;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use anyhow::Context as _;
use arrow_array::RecordBatch;
use bytes::Bytes;
use serde_json::{json, Map};
use tokio::sync::Mutex;

use crate::shape::{file_key, file_of, list_key, FileLine, List, Name, Pointer, EDITION_KEY};
use crate::synthetic::RUN;
use crate::{read, write};

/// What another run does.
type Rival = Pin<Box<dyn Future<Output = anyhow::Result<()>> + Send>>;

/// The bucket, in memory: what lies there, and everything it was asked for.
#[derive(Default)]
pub struct Shelf {
    pub objects: Mutex<BTreeMap<String, Bytes>>,
    pub reads: Mutex<Vec<(String, Option<Range<u64>>)>>,
    /// How the next reads go wrong, first to last.
    pub trouble: Mutex<VecDeque<Trouble>>,
    puts: Mutex<Vec<String>>,
    /// What happens right before the pointer is moved next.
    pub rival: Mutex<Option<Rival>>,
    /// The pointer's next move is made, and its answer says it was not.
    pub answer_lost: AtomicBool,
}

pub enum Trouble {
    NoAnswer,
    Refusal,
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
    async fn get(&self, key: &str) -> anyhow::Result<Bytes> {
        read::Store::read(self, key, None).await
    }

    async fn range(&self, key: &str, range: Range<u64>) -> anyhow::Result<Bytes> {
        read::Store::read(self, key, Some(range)).await
    }

    async fn put_file(&self, key: &str, path: &Path) -> anyhow::Result<()> {
        write::Store::put(self, key, std::fs::read(path)?.into()).await
    }

    async fn put(&self, key: &str, bytes: Bytes) -> anyhow::Result<()> {
        self.puts.lock().await.push(key.to_owned());
        self.objects.lock().await.insert(key.to_owned(), bytes);
        Ok(())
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

impl Shelf {
    pub async fn put(&self, key: String, bytes: impl Into<Bytes>) {
        self.objects.lock().await.insert(key, bytes.into());
    }

    /// Writes a dataset's files, one for each batch, and their list. Its name in an edition.
    pub async fn dataset(&self, dataset: &str, files: &[RecordBatch]) -> anyhow::Result<Name> {
        let mut lines = Vec::new();
        for rows in files {
            let (bytes, line) = file_of(rows, 16, RUN)?;
            self.put(file_key(dataset, &line.name), bytes).await;
            lines.push(line);
        }
        self.list(dataset, lines).await
    }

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

    pub async fn pointer(&self) -> anyhow::Result<Pointer> {
        let objects = self.objects.lock().await;
        Ok(match objects.get(EDITION_KEY) {
            Some(bytes) => serde_json::from_slice(bytes)?,
            None => Pointer::default(),
        })
    }

    /// Takes away what no list of the pointer names, as the clearing does with what is old enough.
    pub async fn clear(&self) -> anyhow::Result<()> {
        let pointer = self.pointer().await?;
        let mut objects = self.objects.lock().await;
        let mut named = BTreeSet::from([EDITION_KEY.to_owned()]);
        for (dataset, name) in pointer.lists() {
            let key = list_key(dataset, name);
            let list: List = serde_json::from_slice(objects.get(&key).context("no such list")?)?;
            named.extend(
                list.files()
                    .iter()
                    .map(|line| file_key(dataset, &line.name)),
            );
            named.insert(key);
        }
        objects.retain(|key, _| named.contains(key));
        drop(objects);
        Ok(())
    }
}
