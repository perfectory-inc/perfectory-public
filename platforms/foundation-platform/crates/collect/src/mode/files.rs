//! Whole files: the edition the provider shows now, and the earlier ones it keeps.

use anyhow::{ensure, Context as _};
use async_trait::async_trait;
use chrono::NaiveDate;

use crate::{
    bronze::Bronze,
    http::Http,
    source::{Source, Task, Whole},
    spec::FileFormat,
};

/// The item that keeps the day the newest landed edition stands for.
const BASE_DAY: &str = "base-day";

/// One edition, as the provider describes it.
#[derive(Debug)]
pub struct Edition {
    /// The provider's id of its file.
    pub file: String,
    /// The day its data stands for, when it states one. Only the current edition's is asked: a provider writes the days
    /// of its earlier editions in other ways too.
    pub base_day: anyhow::Result<Option<NaiveDate>>,
}

/// Where the editions of one dataset are kept, each under a key of its own.
#[async_trait]
pub trait Shelf: Send + Sync {
    /// The key of the edition shown now.
    async fn current(&self, http: &Http) -> anyhow::Result<String>;

    /// The keys of the earlier editions, oldest first.
    async fn earlier(&self, http: &Http) -> anyhow::Result<Vec<String>>;

    /// The edition under `key`.
    async fn edition(&self, key: &str, http: &Http) -> anyhow::Result<Edition>;

    /// The bytes of an edition's file.
    async fn download(&self, file: &str, http: &Http) -> anyhow::Result<Vec<u8>>;
}

/// The edition shown now. One of an earlier day than the landed one's is refused: a person reads why the provider shows
/// it again.
pub struct Current<S> {
    pub shelf: S,
    pub format: FileFormat,
}

#[async_trait]
impl<S: Shelf> Source for Current<S> {
    async fn plan(&self, _held: &Bronze<'_>, http: &Http) -> anyhow::Result<Vec<Task>> {
        Ok(vec![Task(self.shelf.current(http).await?)])
    }

    async fn fetch(&self, task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let edition = self.shelf.edition(&task.0, http).await?;
        let day = edition.base_day?.map(|day| day.to_string());
        if let (Some(landed), Some(shown)) = (out.seen.get(BASE_DAY), day.as_deref()) {
            ensure!(
                shown >= landed,
                "the provider shows an edition of {shown}, before the landed one's {landed}"
            );
        }
        if !out.holds(&edition.file) {
            let bytes = self.shelf.download(&edition.file, http).await?;
            self.format.check(&bytes)?;
            out.file(&edition.file, bytes, Whole::body()).await?;
        }
        if let Some(day) = day {
            let at = out.at;
            out.seen.note(BASE_DAY, &day, at).await?;
        }
        Ok(())
    }
}

/// The earlier editions, oldest first, at most `per_run` a run. Each one's key is noted with the file it names once that
/// file is held, so an edition that failed is asked again by the next run.
pub struct Earlier<S> {
    pub shelf: S,
    pub per_run: usize,
}

#[async_trait]
impl<S: Shelf> Source for Earlier<S> {
    async fn plan(&self, held: &Bronze<'_>, http: &Http) -> anyhow::Result<Vec<Task>> {
        let mut keys = self.shelf.earlier(http).await?;
        keys.retain(|key| held.seen.get(key).is_none());
        keys.truncate(self.per_run);
        Ok(keys.into_iter().map(Task).collect())
    }

    async fn fetch(&self, task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let edition = self.shelf.edition(&task.0, http).await?;
        // The current file comes back in the list under a key of its own: known by its id, it is not fetched again.
        if !out.holds(&edition.file) {
            let bytes = self.shelf.download(&edition.file, http).await?;
            // An earlier edition may be of another format than the current one.
            FileFormat::of(&bytes)
                .check(&bytes)
                .with_context(|| format!("the file {}", edition.file))?;
            out.earlier_file(&edition.file, bytes, Whole::body())
                .await?;
        }
        let at = out.at;
        out.seen.note(&task.0, &edition.file, at).await
    }
}
