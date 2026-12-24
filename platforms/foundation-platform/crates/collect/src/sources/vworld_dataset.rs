//! V-World 데이터셋 파일: a dataset's page lists its files, and a signed-in session downloads them. The files over about
//! 500 MB come only through the site's own download agent.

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
use regex::Regex;
use serde_json::Value as JsonValue;
use tokio::sync::OnceCell;

use crate::{
    mode::releases::{Body, Catalogue, Listed},
    spec::{Dataset, Releases, Spec},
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

/// The files of `dataset`, listed and given at `spec.base_url`.
///
/// # Errors
/// The dataset is not one of releases, or what names its files does not read.
pub fn of_dataset(spec: &Spec, dataset: &Dataset) -> anyhow::Result<Box<dyn Catalogue>> {
    let names = if dataset.slug == "parcel_number_change_history" {
        known_names(PNU_CHANGE_CONTRACT)?
    } else {
        Vec::new()
    };
    Ok(Box::new(Page {
        base_url: spec.base_url.clone(),
        user_agent: spec.user_agent.clone(),
        listed: dataset.releases()?.clone(),
        names,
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

/// One dataset's page.
struct Page {
    base_url: String,
    user_agent: String,
    listed: Releases,
    /// What every file is called; none when any name will do.
    names: Vec<Regex>,
    /// The client that signed in.
    session: OnceCell<VWorldDatasetFileClient>,
}

impl Page {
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
impl Catalogue for Page {
    async fn list(&self) -> anyhow::Result<Vec<Listed>> {
        let files = self
            .client(None)?
            .fetch_dataset_file_inventory(&VWorldDatasetFileInventorySelector {
                svc_cde: self.listed.service.clone(),
                ds_id: self.listed.pk.clone(),
                listed_from: self.listed.listed_from.clone(),
            })
            .await
            .with_context(|| {
                format!("failed to list {}/{}", self.listed.service, self.listed.pk)
            })?;
        files
            .into_iter()
            .map(|file| {
                ensure!(
                    self.names.is_empty()
                        || self
                            .names
                            .iter()
                            .any(|name| name.is_match(&file.provider_file_name)),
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
    })
}

#[cfg(test)]
mod tests;
