//! Whole files: the edition the provider shows now, and the earlier ones it keeps.

use std::collections::BTreeMap;

use anyhow::{bail, ensure, Context as _};
use async_trait::async_trait;
use chrono::NaiveDate;
use serde_json::{json, Value as JsonValue};

use crate::{
    bronze::Bronze,
    http::Http,
    source::{Source, Task, Whole},
    spec::FileFormat,
};

/// The item that keeps the day the newest landed edition stands for.
const BASE_DAY: &str = "base-day";

/// One edition, as the provider lists it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Listed {
    /// Its key, without a blank.
    pub key: String,
    pub title: String,
}

impl Listed {
    /// Its task names both, so a failure tells a person which edition it was.
    fn task(&self) -> Task {
        Task(format!("{} {}", self.key, self.title))
    }

    fn of(task: &Task) -> anyhow::Result<Self> {
        let (key, title) = task
            .0
            .split_once(' ')
            .with_context(|| format!("{:?} is no key and title", task.0))?;
        Ok(Self {
            key: key.to_owned(),
            title: title.to_owned(),
        })
    }

    /// The first four digits of the title that are a year.
    fn year(&self) -> anyhow::Result<u16> {
        (0..self.title.len())
            .filter_map(|at| self.title.get(at..at + 4))
            .filter(|four| four.starts_with("19") || four.starts_with("20"))
            .find_map(|four| four.parse().ok())
            .with_context(|| format!("the title {:?} gives no year", self.title))
    }

    /// What the ledger row of its file keeps of it; `dated` by the title when the file does not say its year.
    fn said(&self, dated: bool) -> anyhow::Result<JsonValue> {
        let mut said = json!({"edition_title": self.title});
        if dated {
            said["edition_year"] = json!(self.year()?);
        }
        Ok(said)
    }
}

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
    /// The edition shown now.
    async fn current(&self, http: &Http) -> anyhow::Result<Listed>;

    /// The editions listed beside the `current` one, oldest first.
    async fn earlier(&self, current: &Listed, http: &Http) -> anyhow::Result<Vec<Listed>>;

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
    /// The title gives the year ([`crate::spec::Files::year_in_title`]).
    pub year_in_title: bool,
}

#[async_trait]
impl<S: Shelf> Source for Current<S> {
    async fn plan(&self, _held: &Bronze<'_>, http: &Http) -> anyhow::Result<Vec<Task>> {
        Ok(vec![self.shelf.current(http).await?.task()])
    }

    async fn fetch(&self, task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let listed = Listed::of(task)?;
        let said = listed.said(self.year_in_title)?;
        let edition = self.shelf.edition(&listed.key, http).await?;
        let day = edition.base_day?.map(|day| day.to_string());
        if let (Some(landed), Some(shown)) = (out.seen.get(BASE_DAY), day.as_deref()) {
            ensure!(
                shown >= landed,
                "the provider shows an edition of {shown}, before the landed one's {landed}"
            );
        }
        // shortcut: the edition that landed before its title was kept is received once more, for a row that says its year;
        // goes with the commit that ends the first receipt of the earlier editions.
        let untitled = self.year_in_title && out.seen.get(&listed.key).is_none();
        if untitled || !out.holds(&edition.file) {
            let bytes = self.shelf.download(&edition.file, http).await?;
            self.format.check(&bytes)?;
            out.edition(&edition.file, bytes, Whole::body(), &said)
                .await?;
        }
        let at = out.at;
        if untitled {
            out.seen.note(&listed.key, &edition.file, at).await?;
        }
        if let Some(day) = day {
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
    /// As [`Current::year_in_title`]: every edition listed, the current one too, then has a year of its own.
    pub year_in_title: bool,
}

#[async_trait]
impl<S: Shelf> Source for Earlier<S> {
    async fn plan(&self, held: &Bronze<'_>, http: &Http) -> anyhow::Result<Vec<Task>> {
        let current = self.shelf.current(http).await?;
        let mut editions = self.shelf.earlier(&current, http).await?;
        if self.year_in_title {
            let mut years = BTreeMap::new();
            for edition in editions.iter().chain([&current]) {
                if let Some(other) = years.insert(edition.year()?, &edition.title) {
                    bail!("{other:?} and {:?} are of the same year", edition.title);
                }
            }
        }
        editions.retain(|edition| held.seen.get(&edition.key).is_none());
        editions.truncate(self.per_run);
        Ok(editions.iter().map(Listed::task).collect())
    }

    async fn fetch(&self, task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()> {
        let listed = Listed::of(task)?;
        let mut said = listed.said(self.year_in_title)?;
        // It lands after the ones that replaced it, and must not be read as the newest.
        said["earlier_edition"] = json!(true);
        let edition = self.shelf.edition(&listed.key, http).await?;
        // The current file comes back in the list under a key of its own: known by its id, it is not fetched again.
        if !out.holds(&edition.file) {
            let bytes = self.shelf.download(&edition.file, http).await?;
            // An earlier edition may be of another format than the current one.
            FileFormat::of(&bytes)
                .check(&bytes)
                .with_context(|| format!("the file {}", edition.file))?;
            out.edition(&edition.file, bytes, Whole::body(), &said)
                .await?;
        }
        let at = out.at;
        out.seen.note(&listed.key, &edition.file, at).await
    }
}
