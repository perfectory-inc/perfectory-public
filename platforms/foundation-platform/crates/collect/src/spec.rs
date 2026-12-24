//! The shape of a source's `source.yaml`: where it is asked, and what each of its datasets is.

use std::collections::BTreeMap;

use anyhow::{ensure, Context};
use chrono::{DateTime, Utc};
use collection_domain::{source_slug, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat};
use foundation_shared_kernel::ids::SourceCatalogId;
use serde::Deserialize;
use uuid::Uuid;

/// One source.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Spec {
    pub provider: String,
    pub base_url: String,
    pub user_agent: String,
    pub request_timeout_seconds: u64,
    pub datasets: BTreeMap<String, Dataset>,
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
    /// How often the provider publishes it.
    pub published: String,
    pub mode: Mode,
}

/// The shape a dataset is received in.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Files(Files),
    Pages(Pages),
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

/// What a file is, by its bytes.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum FileFormat {
    Zip,
    Csv,
}

impl Spec {
    /// The source `text` describes.
    ///
    /// # Errors
    /// Refuses an unknown or missing field.
    pub fn of(text: &str) -> anyhow::Result<Self> {
        let mut spec: Self = serde_saphyr::from_str(text).context("source.yaml")?;
        for (slug, dataset) in &mut spec.datasets {
            dataset.slug.clone_from(slug);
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
            auth_kind: SourceAuthKind::NoAuth,
            payload_format: match &dataset.mode {
                Mode::Files(files) => match files.format {
                    FileFormat::Zip => SourcePayloadFormat::Zip,
                    FileFormat::Csv => SourcePayloadFormat::Csv,
                },
                Mode::Pages(_) => SourcePayloadFormat::Json,
            },
            license_name: None,
            license_url: None,
            terms_url: None,
            collection_frequency: Some(format!("checked daily, published {}", dataset.published)),
            is_active: true,
            created_at: at,
            updated_at: at,
            version: 1,
        })
    }
}

impl Dataset {
    /// The dataset in a Bronze key: `<slug>` in the key's alphabet.
    #[must_use]
    pub fn leaf(&self) -> String {
        self.slug.replace('_', "-")
    }

    /// The provider's `id` of one edition in the ledger's alphabet, under the dataset's name.
    #[must_use]
    pub fn edition_id(&self, id: &str) -> String {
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
            Mode::Pages(pages) => format!("stdData{}", pages.pk),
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
        }
    }

    #[must_use]
    pub const fn content_type(self) -> &'static str {
        match self {
            Self::Zip => "application/zip",
            Self::Csv => "text/csv",
        }
    }
}
