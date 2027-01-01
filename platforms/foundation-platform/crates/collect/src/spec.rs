//! The shape of a source's `source.yaml`: where it is asked, and what each of its datasets is.

use std::collections::{BTreeMap, BTreeSet};

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, NaiveDate, Utc};
use collection_domain::{source_slug, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat};
use foundation_publisher_core::provider_outcome::Unanswered;
use foundation_shared_kernel::ids::SourceCatalogId;
use serde::Deserialize;
use serde_json::Value as JsonValue;
use uuid::Uuid;

use crate::sources::court_auction::Site;

/// One source.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub provider: String,
    pub base_url: String,
    pub user_agent: String,
    pub request_timeout_seconds: u64,
    /// Any refusal is the site refusing the collector: the run asks nothing more, and fails.
    #[serde(default)]
    pub stops_when_refused: bool,
    pub terms_url: Option<String>,
    /// What holds of every dataset of [`Mode::Releases`].
    pub releases: Option<Limits>,
    /// What holds of every dataset of [`Mode::Months`].
    pub months: Option<MonthRules>,
    /// What holds of every dataset of [`Mode::Windows`].
    pub windows: Option<WindowRules>,
    /// How the files its answers name are downloaded.
    pub media: Option<MediaRules>,
    /// How the site is asked, for one asked as its own screens ask it.
    pub site: Option<Site>,
    /// [`Dataset::may_be_empty`] of every dataset that does not say its own.
    pub may_be_empty: Option<Extent>,
    pub datasets: BTreeMap<String, Dataset>,
}

/// What the releases of a source are, and how much of what Bronze lacks one run takes; the rest waits for the next.
#[derive(Clone, Copy, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// The listed bytes of the files it downloads; without it, every file.
    pub new_bytes_per_run: Option<u64>,
    /// The largest file the provider's own download agent may be given; without it, none.
    pub agent_file_bytes: u64,
    /// What every file is, when all are the same.
    pub format: Option<FileFormat>,
}

/// How a source's media are downloaded.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MediaRules {
    /// The only host asked for a file.
    pub host: String,
    /// How long the provider may send nothing of a file.
    pub timeout_seconds: u64,
    /// A larger file is not stored.
    pub max_file_bytes: u64,
    /// How many are asked together, for a source that names many in one answer.
    #[serde(default = "one")]
    pub at_once: usize,
}

const fn one() -> usize {
    1
}

/// How the months of a source are asked, and when one is asked again.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MonthRules {
    /// The rows of a page, the most the provider gives.
    pub page_rows: u64,
    /// By age, the youngest first; a month older than the last is asked once.
    pub asked_again: Vec<Again>,
}

/// How the days of a source are asked.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindowRules {
    pub path: String,
    /// The first day there may be a file of.
    pub first_day: NaiveDate,
    /// How many days one ask may name.
    pub days: u64,
    /// The codes that say the key, or the code asked, is not ours.
    pub refused_by: Vec<String>,
}

/// How often a month is asked again while it is young enough.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Again {
    pub up_to_months: i32,
    pub every_days: i64,
}

/// One dataset of a source, a Bronze source of its own (`<provider id>__<slug>`).
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Dataset {
    /// The key it is listed under: the catalog's `dataset_slug`.
    #[serde(skip)]
    pub slug: String,
    pub name_ko: String,
    pub institution_ko: String,
    /// How often the provider publishes it, when nothing else says so.
    pub published: Option<String>,
    /// How much of one reading may hold nothing and still be an answer; absent, none of it: an empty answer is then the
    /// provider not answering us, and nothing is told by it.
    pub may_be_empty: Option<Extent>,
    pub mode: Mode,
}

/// How much of one reading of a dataset.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd)]
#[serde(rename_all = "snake_case")]
pub enum Extent {
    /// One of the parts it is asked in: a 시군구 of a month, a division of a list.
    Part,
    /// All of it.
    Whole,
}

/// The shape a dataset is received in.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Answers(Answers),
    Files(Files),
    Listing(Listing),
    Months(Months),
    Pages(Pages),
    Posts(Posts),
    Releases(Releases),
    Rows(Rows),
    /// What a site's own screen sends, as only the source's code reads it.
    Screens(BTreeMap<String, JsonValue>),
    Table(Table),
    Windows(Windows),
}

/// Every answer of one run: each stands alone, and what it was asked is what it is.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Answers {
    /// The provider's address of the API, whose last name is its operation.
    pub path: String,
    /// What a run's file is called in Bronze.
    pub file: String,
    /// The rows of a page, the most the provider gives; none when an answer is one page.
    pub page_rows: Option<u64>,
    /// The days it is listed for, when it is listed by day.
    pub opened: Option<Window>,
    /// The dataset whose rows it is asked for.
    pub asked_of: Option<String>,
}

/// The days around today.
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Window {
    pub days_before: i64,
    pub days_after: i64,
}

/// Whole files, each an edition.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Files {
    /// The provider's own number of the dataset.
    pub pk: String,
    pub format: FileFormat,
    /// A file too large for the source's timeout states its own.
    pub request_timeout_seconds: Option<u64>,
    /// How many of the earlier editions one run may ask for; without it they are not asked.
    pub past_per_run: Option<usize>,
    /// The files do not say their year, only the editions' titles do: a title without one, or two of the same year, stops
    /// the run.
    #[serde(default)]
    pub year_in_title: bool,
}

/// Files the provider lists by number.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Releases {
    /// The part of the provider's site that holds the dataset.
    pub service: String,
    /// The provider's own number of the dataset.
    pub pk: String,
    /// The first day to list from, for a dataset whose page shows only its latest files unless asked.
    pub listed_from: Option<String>,
    /// The one format received of a dataset the provider gives in more than one, as its list names it.
    pub format: Option<String>,
    /// Which of its past files are received; without it, every listed one.
    pub past: Option<Past>,
}

/// The past files of a dataset that are worth their bytes.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Past {
    /// The first edition that is not past: a file of that day or later is received whatever it is.
    pub before: NaiveDate,
    /// What a past file is, as patterns of `<format> <kind> <edition>`; one that matches none is left out.
    pub only: Vec<String>,
}

/// Every page of one month, which is the edition.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Months {
    /// The provider's address of the API, whose last name is its operation.
    pub path: String,
}

/// Every page of one pass, which is the edition.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pages {
    /// The provider's own number of the dataset.
    pub pk: String,
    /// A table that needs more pages is refused before any row is asked.
    pub max_pages: u64,
}

/// Posts of a board, each asked once and again when it changes.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Posts {
    /// What the ledger calls the asking of a post.
    pub operation: String,
    pub list: String,
    /// The rows of a page of the list, the most the provider gives.
    pub page_rows: u32,
    /// Where one post is asked.
    pub post: String,
    /// The fields of a listed row that change with its post; none when a post never changes.
    #[serde(default)]
    pub changed_by: Vec<String>,
    pub walked: Walked,
    /// The dataset that keeps the answers of the list, of a provider that takes posts down.
    pub kept_in: Option<String>,
}

/// How far a run reads a list, newest first.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Walked {
    Whole,
    /// To the first page that owes nothing, once as many posts are known as the provider says it has: a post deeper in the
    /// list is not asked again, whether it changed or was not read whole.
    UntilKnown,
}

/// The answers of a board's list as they came: a lane that asks the posts lands them.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Listing {
    /// The provider's own name of what is asked.
    pub operation: String,
}

/// Rows given whole: a list in one answer, or a record an answer.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rows {
    pub path: String,
    /// The provider's own name of what is asked.
    pub operation: String,
    /// Where the answer holds them, as a JSON pointer.
    pub rows_at: String,
    pub asked: Asked,
}

/// How rows are asked.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum Asked {
    /// One page of more rows than there are.
    Once { page_rows: u32 },
    /// One by one, those the dataset `lacked_by` lacks.
    EachLacking { lacked_by: String, at_most: usize },
}

/// One table a form answers whole, or only its changes since a day.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Table {
    /// The provider's own name of what is asked.
    pub operation: String,
    /// What its one file is called in Bronze.
    pub file: String,
    pub path: String,
    /// The fields that ask for every row.
    pub form: BTreeMap<String, String>,
    pub changes: Changes,
}

/// Files made every day or month, asked by the days they are of.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Windows {
    /// What the ledger calls the asking of a file.
    pub operation: String,
    /// The provider's own code of what is asked. One code is one file, and one file is one dataset ([`Spec::of`]).
    pub code: String,
    /// Which changes are asked: the provider's own word for each day's or each month's.
    pub change: String,
    /// How old days without a file are when they are not asked again: a month's file is made after the month.
    #[serde(default)]
    pub settles_in_days: u64,
    /// The first day of these files that is wanted, when it is not the source's first. Moved, the days are asked from it.
    #[serde(default)]
    pub first_day: Option<NaiveDate>,
}

/// The fields that narrow the form to what changed from a day on.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Changes {
    pub from_field: String,
    pub to_field: String,
    pub to_day: String,
    /// How many days before today the day is when it is chosen.
    pub lookback_days: u16,
    /// How many days it stays; the whole table is read when it moves.
    pub kept_days: u16,
}

/// What a file is, by its bytes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    Zip,
    Csv,
    Html,
}

impl Spec {
    /// The source `text` describes.
    ///
    /// # Errors
    /// Refuses an unknown or missing field, and a file two datasets would keep.
    pub fn of(text: &str) -> anyhow::Result<Self> {
        let mut spec: Self = serde_saphyr::from_str(text).context("source.yaml")?;
        let mut files = BTreeSet::new();
        for (slug, dataset) in &mut spec.datasets {
            dataset.slug.clone_from(slug);
            dataset.may_be_empty = dataset.may_be_empty.or(spec.may_be_empty);
            if let Mode::Windows(asked) = &dataset.mode {
                let file = (asked.code.clone(), asked.change.clone());
                ensure!(files.insert(file), "{slug} is the file of another dataset");
            }
        }
        Ok(spec)
    }

    /// The datasets a lane names, in its order.
    ///
    /// # Errors
    /// Refuses an unknown or repeated name, and a list of none.
    pub fn selected(&self, names: &str) -> anyhow::Result<Vec<&Dataset>> {
        let mut picked: Vec<&Dataset> = Vec::new();
        for name in names
            .split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            let dataset = self
                .datasets
                .get(name)
                .with_context(|| format!("source.yaml has no dataset {name:?}"))?;
            ensure!(
                !picked.iter().any(|seen| seen.slug == name),
                "the lane names {name:?} twice"
            );
            picked.push(dataset);
        }
        ensure!(!picked.is_empty(), "the lane names no dataset");
        Ok(picked)
    }

    /// How its days are asked.
    ///
    /// # Errors
    /// `source.yaml` does not say.
    pub fn windows(&self) -> anyhow::Result<&WindowRules> {
        self.windows
            .as_ref()
            .context("source.yaml does not say how its days are asked")
    }

    /// The Bronze source of `dataset`.
    ///
    /// # Errors
    /// Refuses a provider without an id, and a slug that is no Bronze source.
    pub fn bronze_source(&self, dataset: &Dataset) -> anyhow::Result<String> {
        Ok(source_slug(&self.provider, &dataset.slug)?)
    }

    /// The catalog row of `dataset`'s Bronze source.
    ///
    /// # Errors
    /// As [`Self::bronze_source`].
    pub fn catalog_entry(
        &self,
        dataset: &Dataset,
        at: DateTime<Utc>,
    ) -> anyhow::Result<SourceCatalogEntry> {
        Ok(SourceCatalogEntry {
            id: SourceCatalogId::new(Uuid::new_v4()),
            slug: self.bronze_source(dataset)?,
            name: dataset.name_ko.clone(),
            provider: self.provider.clone(),
            dataset_name: dataset.slug.clone(),
            base_url: Some(self.base_url.clone()),
            auth_kind: match &dataset.mode {
                Mode::Listing(_) | Mode::Posts(_) if self.provider == "data.go.kr" => {
                    SourceAuthKind::ServiceKey
                }
                Mode::Files(_)
                | Mode::Listing(_)
                | Mode::Pages(_)
                | Mode::Posts(_)
                | Mode::Rows(_)
                | Mode::Screens(_)
                | Mode::Table(_) => SourceAuthKind::NoAuth,
                Mode::Answers(_) | Mode::Months(_) | Mode::Windows(_) => SourceAuthKind::ServiceKey,
                Mode::Releases(_) => SourceAuthKind::Manual,
            },
            payload_format: match &dataset.mode {
                Mode::Files(files) => files.format.into(),
                Mode::Answers(_)
                | Mode::Listing(_)
                | Mode::Months(_)
                | Mode::Pages(_)
                | Mode::Posts(_)
                | Mode::Rows(_)
                | Mode::Screens(_) => SourcePayloadFormat::Json,
                Mode::Table(_) => SourcePayloadFormat::Html,
                Mode::Windows(_) => SourcePayloadFormat::Zip,
                Mode::Releases(_) => self
                    .releases
                    .and_then(|releases| releases.format)
                    .map_or(SourcePayloadFormat::Unknown, Into::into),
            },
            license_name: None,
            license_url: None,
            terms_url: self.terms_url.clone(),
            collection_frequency: dataset
                .published
                .as_ref()
                .map(|published| format!("checked daily, published {published}")),
            is_active: true,
            created_at: at,
            updated_at: at,
            version: 1,
        })
    }
}

impl Dataset {
    /// Refuses a reading's `extent` of no `rows`, unless it may be empty.
    ///
    /// # Errors
    /// It holds none, and may not.
    pub fn check_rows(&self, extent: Extent, rows: u64) -> anyhow::Result<()> {
        if rows > 0 || self.may_be_empty >= Some(extent) {
            return Ok(());
        }
        let slug = &self.slug;
        let why = format!("{slug}: the provider answers nothing where it always has something");
        Err(Unanswered(why).into())
    }

    /// The dataset in a Bronze key: `<slug>` in the key's alphabet, or the name of its one file.
    #[must_use]
    pub fn leaf(&self) -> String {
        match &self.mode {
            Mode::Answers(answers) => answers.file.clone(),
            Mode::Table(table) => table.file.clone(),
            _ => self.slug.replace('_', "-"),
        }
    }

    /// The provider's `id` of one edition in the ledger's alphabet, under the dataset's name; answers and a table have no editions.
    #[must_use]
    pub fn edition_id(&self, id: &str) -> String {
        if matches!(self.mode, Mode::Answers(_) | Mode::Table(_)) {
            return self.leaf();
        }
        format!(
            "{}-{}",
            self.leaf(),
            id.to_ascii_lowercase().replace('_', "-")
        )
    }

    /// The provider operation the ledger names.
    #[must_use]
    pub fn operation(&self) -> String {
        match &self.mode {
            Mode::Files(files) => format!("fileData{}", files.pk),
            Mode::Answers(Answers { path, .. }) | Mode::Months(Months { path }) => {
                path.rsplit('/').next().unwrap_or_default().to_owned()
            }
            Mode::Pages(pages) => format!("stdData{}", pages.pk),
            Mode::Listing(listing) => listing.operation.clone(),
            Mode::Posts(posts) => posts.operation.clone(),
            Mode::Releases(_) | Mode::Screens(_) => self.slug.clone(),
            Mode::Rows(rows) => rows.operation.clone(),
            Mode::Table(table) => table.operation.clone(),
            Mode::Windows(windows) => windows.operation.clone(),
        }
    }

    /// Its API.
    ///
    /// # Errors
    /// It is received in another shape.
    pub fn answers(&self) -> anyhow::Result<&Answers> {
        match &self.mode {
            Mode::Answers(answers) => Ok(answers),
            _ => bail!("{} is not received by its answers", self.slug),
        }
    }

    /// Its board.
    ///
    /// # Errors
    /// It is received in another shape.
    pub fn posts(&self) -> anyhow::Result<&Posts> {
        match &self.mode {
            Mode::Posts(posts) => Ok(posts),
            _ => bail!("{} is not received by its posts", self.slug),
        }
    }

    /// How its rows are asked.
    ///
    /// # Errors
    /// It is received in another shape.
    pub fn rows(&self) -> anyhow::Result<&Rows> {
        match &self.mode {
            Mode::Rows(rows) => Ok(rows),
            _ => bail!("{} is not received by its rows", self.slug),
        }
    }

    /// What its days are asked for.
    ///
    /// # Errors
    /// It is received in another shape.
    pub fn windows(&self) -> anyhow::Result<&Windows> {
        match &self.mode {
            Mode::Windows(windows) => Ok(windows),
            _ => bail!("{} is not received by its days", self.slug),
        }
    }

    /// Its listing.
    ///
    /// # Errors
    /// It is received in another shape.
    pub fn releases(&self) -> anyhow::Result<&Releases> {
        match &self.mode {
            Mode::Releases(releases) => Ok(releases),
            _ => bail!("{} is not received by its releases", self.slug),
        }
    }
}

impl From<FileFormat> for SourcePayloadFormat {
    fn from(format: FileFormat) -> Self {
        match format {
            FileFormat::Zip => Self::Zip,
            FileFormat::Csv => Self::Csv,
            FileFormat::Html => Self::Html,
        }
    }
}

impl FileFormat {
    const ZIP_MAGIC: &'static [u8] = b"PK\x03\x04";

    /// What `bytes` are: a zip opens with its magic, anything else is read as a CSV.
    #[must_use]
    pub fn of(bytes: &[u8]) -> Self {
        if bytes.starts_with(Self::ZIP_MAGIC) {
            Self::Zip
        } else {
            Self::Csv
        }
    }

    /// Refuses bytes that are not the file: a zip opens as one, and a CSV is neither empty nor markup (a portal
    /// answers a login or notice page with HTTP 200).
    ///
    /// # Errors
    /// The bytes are not this format.
    pub fn check(self, bytes: &[u8]) -> anyhow::Result<()> {
        let head = bytes.trim_ascii_start();
        ensure!(
            Self::of(bytes) == self
                && (self == Self::Zip || !(head.is_empty() || head.starts_with(b"<"))),
            "the download is not a {} ({} bytes)",
            self.extension(),
            bytes.len()
        );
        Ok(())
    }

    #[must_use]
    pub const fn extension(self) -> &'static str {
        match self {
            Self::Zip => "zip",
            Self::Csv => "csv",
            Self::Html => "html",
        }
    }

    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Zip => "application/zip",
            Self::Csv => "text/csv",
            Self::Html => "text/html;charset=UTF-8",
        }
    }
}
