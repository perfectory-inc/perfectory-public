//! V-World 데이터셋 파일: a dataset's page lists its files, and a signed-in session downloads them. The files over about
//! 500 MB come only through the site's own download agent.

use std::collections::BTreeMap;

use anyhow::{ensure, Context as _};
use async_trait::async_trait;
use chrono::NaiveDate;
use collection_infrastructure::{
    vworld_dataset_file::ACCOUNT_PROVIDER, VWorldDatasetFileClient, VWorldDatasetFileConfig,
    VWorldDatasetFileDownloadRequest, VWorldDatasetFileInventoryItem,
    VWorldDatasetFileInventorySelector, VWorldDatasetFileKind, VWorldDatasetLoginClient,
    VWorldDatasetLoginConfig,
};
use foundation_publisher_core::provider_outcome;
use foundation_shared_kernel::settings;
use regex::{Regex, RegexSet};
use serde_json::Value as JsonValue;
use tokio::sync::OnceCell;

use crate::{
    mode::releases::{Body, Catalogue, Listed},
    spec::{Dataset, Past, Spec},
    vworld_credentials::{vworld_password_name, vworld_username_name, VWorldLoginSettings},
};

/// This source's description.
pub const SOURCE: &str = include_str!("../../../../datasets/sources/vworld-dataset/source.yaml");

/// The largest page the site lists.
const PAGE_FILES: u64 = 100;

/// The contract that names every file of the PNU change history, which its Silver load reads too.
const PNU_CHANGE_CONTRACT: &str = include_str!(
    "../../../../datasets/gold/lineage-stewardship/vworld-parcel-number-change-history.contract.json"
);

/// The files of the site at `spec.base_url`.
///
/// # Errors
/// What names the files of the PNU change history does not read.
pub fn of_source(spec: &Spec) -> anyhow::Result<Box<dyn Catalogue>> {
    Ok(Box::new(Site {
        base_url: spec.base_url.clone(),
        user_agent: spec.user_agent.clone(),
        names: BTreeMap::from([(
            "parcel_number_change_history",
            known_names(PNU_CHANGE_CONTRACT)?,
        )]),
        session: OnceCell::new(),
    }))
}

/// The patterns a contract's `files` gives.
fn known_names(contract: &str) -> anyhow::Result<Vec<Regex>> {
    let contract: JsonValue = serde_json::from_str(contract)?;
    ["provider_file_name_pattern", "reference_file_name_pattern"]
        .into_iter()
        .map(|name| {
            let pattern = contract["files"][name]
                .as_str()
                .with_context(|| format!("the contract names no files.{name}"))?;
            Regex::new(pattern).with_context(|| format!("files.{name} is not a pattern"))
        })
        .collect()
}

/// The site, a page a dataset.
struct Site {
    base_url: String,
    user_agent: String,
    /// What every file of a dataset is called, when not any name will do.
    names: BTreeMap<&'static str, Vec<Regex>>,
    /// The client that signed in.
    session: OnceCell<VWorldDatasetFileClient>,
}

impl Site {
    fn client(&self, cookie_header: Option<String>) -> anyhow::Result<VWorldDatasetFileClient> {
        Ok(VWorldDatasetFileClient::new(&VWorldDatasetFileConfig {
            base_uri: self.base_url.clone(),
            user_agent: self.user_agent.clone(),
            page_size: PAGE_FILES,
            cookie_header,
        })?)
    }
}

#[async_trait]
impl Catalogue for Site {
    async fn list(&self, dataset: &Dataset) -> anyhow::Result<Vec<Listed>> {
        let page = dataset.releases()?;
        let names = self.names.get(dataset.slug.as_str());
        let files = self
            .client(None)?
            .fetch_dataset_file_inventory(&VWorldDatasetFileInventorySelector {
                svc_cde: page.service.clone(),
                ds_id: page.pk.clone(),
                listed_from: page.listed_from.clone(),
            })
            .await
            .with_context(|| format!("failed to list {}/{}", page.service, page.pk))?;
        let past = page.past.as_ref().map(PastFiles::of).transpose()?;
        files
            .into_iter()
            .filter(|file| {
                let format = page.format.as_deref();
                format.is_none_or(|format| file.file_format.trim() == format)
                    && past.as_ref().is_none_or(|past| past.takes(file))
            })
            .map(|file| {
                ensure!(
                    names.is_none_or(|names| names
                        .iter()
                        .any(|name| name.is_match(&file.provider_file_name))),
                    "the list names {:?}, a file the contract does not know",
                    file.provider_file_name
                );
                listed(file)
            })
            .collect()
    }

    async fn sign_in(&self) -> anyhow::Result<()> {
        self.session
            .get_or_try_init(|| async {
                let login = settings::load::<VWorldLoginSettings>()?;
                let (username, password) = (vworld_username_name()?, vworld_password_name()?);
                let cookie = VWorldDatasetLoginClient::new(&VWorldDatasetLoginConfig {
                    base_uri: self.base_url.clone(),
                    user_agent: self.user_agent.clone(),
                    username: login
                        .username()?
                        .with_context(|| format!("{username} is not set"))?,
                    password: login
                        .password()?
                        .with_context(|| format!("{password} is not set"))?,
                })?
                .fetch_cookie_header()
                .await
                .context("failed to sign in to V-World")?;
                // What closes an open account alert for the provider.
                eprintln!("{}", provider_outcome::login_ok_line(ACCOUNT_PROVIDER));
                self.client(Some(cookie))
            })
            .await
            .map(drop)
    }

    async fn open(&self, file: &Listed) -> anyhow::Result<Body> {
        let (dataset, number) = file
            .id
            .split_once('-')
            .with_context(|| format!("{} is no file number of V-World", file.id))?;
        let given = self
            .session
            .get()
            .context("a file is asked before the sign-in")?
            .open_file_stream_with_provider_file_name_fallback(
                &VWorldDatasetFileDownloadRequest {
                    download_ds_id: dataset.to_owned(),
                    file_no: number.to_owned(),
                    download_kind: if file.by_agent {
                        VWorldDatasetFileKind::SelectionArchive
                    } else {
                        VWorldDatasetFileKind::SingleResourceFile
                    },
                },
                &file.name,
            )
            .await?;
        Ok(Body {
            name: given.provider_file_name.clone(),
            content_type: given.content_type.clone(),
            bytes: given
                .expected_size_bytes
                .context("the provider announced no Content-Length")?,
            stream: given.into_body_stream(),
        })
    }
}

/// Which past files a dataset receives ([`Past`]).
struct PastFiles {
    before: String,
    only: RegexSet,
}

impl PastFiles {
    fn of(past: &Past) -> anyhow::Result<Self> {
        Ok(Self {
            before: past.before.to_string(),
            only: RegexSet::new(&past.only).context("past.only is no pattern")?,
        })
    }

    /// Whether `file` is received. Its edition is a day (`YYYY-MM-DD`), so text orders as the days do; one without a day
    /// is not known to be past.
    fn takes(&self, file: &VWorldDatasetFileInventoryItem) -> bool {
        let edition = file.base_ym.trim();
        NaiveDate::parse_from_str(edition, "%Y-%m-%d").is_err()
            || edition >= self.before.as_str()
            || self.only.is_match(&format!(
                "{} {} {edition}",
                file.file_format.trim(),
                file.provider_file_kind.trim()
            ))
    }
}

/// The file a row of the page names. Both halves of its number are letters and digits, so the hyphen between them is
/// never in one and no two files share a number.
fn listed(row: VWorldDatasetFileInventoryItem) -> anyhow::Result<Listed> {
    for part in [&row.download_ds_id, &row.file_no] {
        ensure!(
            !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_alphanumeric()),
            "the list names an unexpected file number {part:?}"
        );
    }
    Ok(Listed {
        id: format!("{}-{}", row.download_ds_id, row.file_no),
        name: row.provider_file_name,
        uploaded: NaiveDate::parse_from_str(row.updated_at.trim(), "%Y-%m-%d").ok(),
        edition: row.base_ym,
        bytes: row.size_kib.saturating_mul(1024),
        by_agent: row.download_kind == VWorldDatasetFileKind::SelectionArchive,
        once: false,
    })
}

#[cfg(test)]
mod tests;
