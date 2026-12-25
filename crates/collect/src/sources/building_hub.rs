//! 건축HUB 대용량 파일: one public list holds the files of every dataset, each under the two codes of its task. Every
//! file has a number the site never uses again.

use std::collections::BTreeSet;

use anyhow::{ensure, Context as _};
use async_trait::async_trait;
use collection_infrastructure::{
    BuildingHubBulkClient, BuildingHubBulkConfig, BuildingHubBulkDownloadRequest,
    BuildingHubBulkInventoryItem,
};
use tokio::sync::OnceCell;

use crate::{
    mode::releases::{Body, Catalogue, Listed},
    spec::{Dataset, Spec},
};

/// This source's description.
pub const SOURCE: &str = include_str!("../../../../datasets/sources/building-hub/source.yaml");

/// The files of the site at `spec.base_url`.
///
/// # Errors
/// A dataset is not one of releases, or the address is none.
pub fn of_source(spec: &Spec) -> anyhow::Result<Box<dyn Catalogue>> {
    Ok(Box::new(Site::of(spec)?))
}

struct Site {
    client: BuildingHubBulkClient,
    /// The tasks `source.yaml` knows: a group's code and the task's own.
    known: BTreeSet<(String, String)>,
    /// The whole list, asked once.
    list: OnceCell<Vec<BuildingHubBulkInventoryItem>>,
}

impl Site {
    fn of(spec: &Spec) -> anyhow::Result<Self> {
        Ok(Self {
            client: BuildingHubBulkClient::new(&BuildingHubBulkConfig {
                base_uri: spec.base_url.clone(),
                user_agent: spec.user_agent.clone(),
            })?,
            known: spec
                .datasets
                .values()
                .map(|dataset| {
                    let task = dataset.releases()?;
                    Ok((task.service.clone(), task.pk.clone()))
                })
                .collect::<anyhow::Result<_>>()?,
            list: OnceCell::new(),
        })
    }

    /// The whole list. A file of a task no dataset takes stops it: that file would never be received, and nobody told.
    async fn whole(&self) -> anyhow::Result<&[BuildingHubBulkInventoryItem]> {
        let list = self
            .list
            .get_or_try_init(|| async {
                let list = self
                    .client
                    .fetch_inventory()
                    .await
                    .context("failed to list the files of hub.go.kr")?;
                for file in &list {
                    let task = (file.task_group_code.clone(), file.task_code.clone());
                    ensure!(
                        self.known.contains(&task),
                        "the list has a file of the task {}-{}, which source.yaml does not name",
                        task.0,
                        task.1
                    );
                }
                anyhow::Ok(list)
            })
            .await?;
        Ok(list)
    }
}

#[async_trait]
impl Catalogue for Site {
    async fn list(&self, dataset: &Dataset) -> anyhow::Result<Vec<Listed>> {
        let task = dataset.releases()?;
        let files: Vec<Listed> = self
            .whole()
            .await?
            .iter()
            .filter(|file| file.task_group_code == task.service && file.task_code == task.pk)
            .map(|file| Listed {
                id: file.file_id.clone(),
                name: file.service_name.clone(),
                uploaded: None,
                edition: file.provider_file_period.clone(),
                // The list gives no size.
                bytes: 0,
                by_agent: false,
                once: true,
            })
            .collect();
        ensure!(
            !files.is_empty(),
            "the list has no file of {}, the task {}-{}",
            dataset.slug,
            task.service,
            task.pk
        );
        Ok(files)
    }

    async fn open(&self, file: &Listed) -> anyhow::Result<Body> {
        let given = self
            .client
            .open_file_stream(&BuildingHubBulkDownloadRequest {
                file_id: file.id.clone(),
            })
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

#[cfg(test)]
mod tests;
