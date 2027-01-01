//! Files a provider lists, each a release: a file's number, and the day it was uploaded when the provider uses a number
//! again for its next upload. A file may be larger than memory, so none is held in it.

use anyhow::{ensure, Context as _};
use async_trait::async_trait;
use bytes::Bytes;
use chrono::NaiveDate;
use collection_domain::CollectionError;
use foundation_outbox::ObjectStorageStreamingService;
use futures_util::{
    stream::{self, BoxStream},
    StreamExt as _,
};

use crate::{
    body_retry::asking_again_for_a_broken_body,
    bronze::Bronze,
    content_spool::SpoolDir,
    received::Landed,
    seen::Seen,
    spec::{Dataset, Extent},
};

/// How many files are received at once.
const AT_ONCE: usize = 4;

/// One listed file.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listed {
    /// The provider's own number of it.
    pub id: String,
    /// The name the list gives it.
    pub name: String,
    /// The day the provider uploaded it; none when the list says none.
    pub uploaded: Option<NaiveDate>,
    /// What it stands for, as the provider writes it: a day, a month or nothing.
    pub edition: String,
    /// The size the list gives, in bytes.
    pub bytes: u64,
    /// Whether the provider gives it only through a download agent of its own.
    pub by_agent: bool,
    /// Whether the provider never uses the number again: the number alone then names the release and its Bronze key.
    pub once: bool,
}

impl Listed {
    /// The name of the release: a partition of its lane, and the item [`Seen`] keeps of a dated one.
    #[must_use]
    pub fn release(&self) -> String {
        if self.once {
            return self.id.clone();
        }
        self.uploaded.map_or_else(
            || format!("{}-undated", self.id),
            |day| format!("{}-{}", self.id, day.format("%Y%m%d")),
        )
    }

    /// The item [`Seen`] keeps of it: an undated file is known by its number, as Bronze records it.
    #[must_use]
    pub fn item(&self) -> String {
        self.uploaded
            .map_or_else(|| self.id.clone(), |_| self.release())
    }

    /// The day it is of: the one its edition says, the first of the month its edition says, or that of its upload.
    ///
    /// # Errors
    /// Its edition says something else.
    pub fn day(&self) -> anyhow::Result<Option<NaiveDate>> {
        let day_of = |edition: &str| NaiveDate::parse_from_str(edition, "%Y-%m-%d");
        match self.edition.trim() {
            "" | "-" => Ok(self.uploaded),
            edition => day_of(edition)
                .or_else(|_| day_of(&format!("{edition}-01")))
                .map(Some)
                .with_context(|| {
                    format!("the file {} is of {edition:?}, no day or month", self.id)
                }),
        }
    }

    /// The SHA-256 of the bytes held of this release. An undated file is held when any release of its number is: the
    /// number is all there is to tell by.
    #[must_use]
    pub fn held<'a>(&self, seen: &'a Seen) -> Option<&'a str> {
        seen.get(&self.item()).or_else(|| {
            self.uploaded
                .is_none()
                .then(|| seen.last_under(&format!("{}-", self.id)))
                .flatten()
        })
    }
}

/// The body of one file, as the provider sends it.
pub struct Body {
    /// The name the provider sends it under.
    pub name: String,
    pub content_type: String,
    /// The announced length; the body must have it.
    pub bytes: u64,
    pub stream: BoxStream<'static, Result<Bytes, CollectionError>>,
}

/// Where a source's files are listed and given.
#[async_trait]
pub trait Catalogue: Send + Sync {
    /// How many files the provider lists of `dataset` now, and those of them we receive. Asked for by [`listed`].
    async fn list(&self, dataset: &Dataset) -> anyhow::Result<(usize, Vec<Listed>)>;

    /// Signs in, before any file is opened. A refused account is refused once, not once a file.
    async fn sign_in(&self) -> anyhow::Result<()> {
        Ok(())
    }

    /// Opens one file's body.
    async fn open(&self, file: &Listed) -> anyhow::Result<Body>;
}

/// Every file `from` lists of `dataset` that we receive.
///
/// # Errors
/// The list does not come, or holds nothing where the dataset may not.
pub async fn listed(from: &dyn Catalogue, dataset: &Dataset) -> anyhow::Result<Vec<Listed>> {
    let (rows, files) = from.list(dataset).await?;
    dataset.check_rows(Extent::Whole, rows as u64)?;
    Ok(files)
}

/// The way a file larger than memory takes into Bronze: the store, and a disk it waits on when its SHA-256 names its key.
pub struct Spool<'a> {
    pub dir: SpoolDir,
    pub storage: &'a dyn ObjectStorageStreamingService,
}

/// Sorts `files` for receiving: the last uploaded first, an undated one last, otherwise as listed. A dataset whose whole
/// history appears at once (3,811 files, 384 GB, 2026-11-21) then waits behind every other dataset's new files.
pub fn newest_first<T>(files: &mut [T], listed: impl Fn(&T) -> &Listed) {
    files.sort_by_key(|file| std::cmp::Reverse(listed(file).uploaded));
}

/// The files one run takes: the first ones up to `cap` listed bytes, and always the first, so a file larger than the cap
/// lands on its own instead of waiting forever.
#[must_use]
pub fn within<T>(files: &[T], cap: u64, listed: impl Fn(&T) -> &Listed) -> &[T] {
    let mut bytes = 0_u64;
    let taken = files
        .iter()
        .take_while(|file| {
            let first = bytes == 0;
            bytes = bytes.saturating_add(listed(file).bytes.max(1));
            first || bytes <= cap
        })
        .count();
    &files[..taken]
}

/// Refuses a list that names one release twice: two files would be one partition.
///
/// # Errors
/// It does.
pub fn distinct<'a>(files: impl IntoIterator<Item = &'a Listed>) -> anyhow::Result<()> {
    let mut releases = std::collections::BTreeSet::new();
    for file in files {
        ensure!(
            releases.insert(file.release()),
            "the provider lists the release {} twice",
            file.release()
        );
    }
    Ok(())
}

/// Receives `files` into `out`, a few at a time, and returns what failed, by release. Each file lands on its own, so a
/// stopped run keeps what it landed.
///
/// # Errors
/// The provider does not let the collector in.
pub async fn receive(
    files: &[Listed],
    from: &dyn Catalogue,
    spool: &Spool<'_>,
    out: &mut Bronze<'_>,
) -> anyhow::Result<Vec<(String, anyhow::Error)>> {
    if files.is_empty() {
        return Ok(Vec::new());
    }
    from.sign_in().await?;
    let asked: Vec<_> = files
        .iter()
        .map(|file| receive_one(file, from, spool, out))
        .collect();
    let received: Vec<_> = stream::iter(asked)
        .buffer_unordered(AT_ONCE)
        .collect()
        .await;
    let mut failed = Vec::new();
    for (file, outcome) in received {
        match outcome {
            Ok(landed) => out.received(&file.item(), &landed),
            Err(error) => {
                tracing::error!(release = file.release(), error = %format!("{error:#}"), "the file did not land");
                failed.push((file.release(), error));
            }
        }
    }
    Ok(failed)
}

async fn receive_one<'f>(
    file: &'f Listed,
    from: &dyn Catalogue,
    spool: &Spool<'_>,
    out: &Bronze<'_>,
) -> (&'f Listed, anyhow::Result<Landed>) {
    let landed = asking_again_for_a_broken_body(&file.id, || async move {
        let body = from
            .open(file)
            .await
            .with_context(|| format!("failed to open the file {}", file.id))?;
        out.stream(file, body, spool).await
    })
    .await;
    (file, landed)
}

#[cfg(test)]
mod tests;
