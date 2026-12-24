//! The one way into Bronze: a source hands over what it received whole, and the object, its ledger row and its
//! [`Seen`] row follow.

use anyhow::{bail, Context as _};
use chrono::{DateTime, Utc};
use collection_application::{
    plan_public_data_bulk_file, ports::BronzeIngestUnitOfWork, PublicDataBulkFileIdentity,
    PublicDataBulkFilePlanInput,
};
use collection_domain::{build_bronze_content_object_key, IngestionTrigger};
use foundation_outbox::ObjectStorageService;
use foundation_shared_kernel::ids::IngestionRunId;
use serde_json::json;

use crate::{
    bronze_file_landing::{land_file, Landing, ProviderFile},
    bronze_line_objects::{JsonLinesWriter, LineObjects, Target},
    seen::Seen,
    source::Whole,
    spec::{Dataset, FileFormat, Spec},
};

/// The Bronze source of one dataset in one run.
pub struct Bronze<'a> {
    /// What the dataset gave before, and what this run adds.
    pub seen: Seen,
    /// When the run started: every object's `collected_at`.
    pub at: DateTime<Utc>,
    spec: &'a Spec,
    dataset: &'a Dataset,
    ledger: &'a dyn BronzeIngestUnitOfWork,
    storage: &'a dyn ObjectStorageService,
    landed: usize,
}

impl<'a> Bronze<'a> {
    #[must_use]
    pub fn new(
        spec: &'a Spec,
        dataset: &'a Dataset,
        seen: Seen,
        ledger: &'a dyn BronzeIngestUnitOfWork,
        storage: &'a dyn ObjectStorageService,
        at: DateTime<Utc>,
    ) -> Self {
        Self {
            seen,
            at,
            spec,
            dataset,
            ledger,
            storage,
            landed: 0,
        }
    }

    /// How many objects this run added: bytes Bronze already held are none.
    #[must_use]
    pub const fn landed(&self) -> usize {
        self.landed
    }

    /// Whether the edition the provider calls `id` was received before.
    #[must_use]
    pub fn holds(&self, id: &str) -> bool {
        self.seen.get(&self.dataset.edition_id(id)).is_some()
    }

    /// Whether the edition `id` is the one that landed last.
    #[must_use]
    pub fn landed_last(&self, id: &str) -> bool {
        self.seen.last_landed() == Some(self.dataset.edition_id(id).as_str())
    }

    /// Lands one file, which the provider calls `id`. Its key names the dataset and the bytes
    /// (`<dataset>--sha256-<hex>.<extension>`), so a file the provider files again under a new id is the same object;
    /// the id stays in the ledger row.
    ///
    /// # Errors
    /// The ledger or the store refuses.
    pub async fn file(&mut self, id: &str, bytes: Vec<u8>, _whole: Whole) -> anyhow::Result<()> {
        let format = FileFormat::of(&bytes);
        let item = self.dataset.edition_id(id);
        let (leaf, operation, at) = (self.dataset.leaf(), self.dataset.operation(), self.at);
        let source = self.spec.catalog_entry(self.dataset, at)?;
        let landing = Landing {
            source: &source,
            trigger: IngestionTrigger::Scheduled,
            run_params: json!({"operation": operation, "objects": 1}),
            records: None,
            provider_file: Some(ProviderFile {
                name: format!("{item}.{}", format.extension()),
                id: item.clone(),
            }),
            at,
        };
        let plan = |run: IngestionRunId| {
            let mut plan = plan_public_data_bulk_file(PublicDataBulkFilePlanInput {
                source_slug: &source.slug,
                ingest_date: at.date_naive(),
                ingestion_run_id: run,
                identity: PublicDataBulkFileIdentity {
                    operation,
                    provider_file_period: None,
                    provider_snapshot_date: Some(at.date_naive()),
                    provider_file_name: format!("{leaf}.{}", format.extension()),
                    provider_file_id: leaf,
                    provider_updated_at: None,
                },
                raw_payload: bytes,
                content_type: format.content_type().to_owned(),
            })
            .with_context(|| format!("failed to plan the Bronze object of {item}"))?;
            plan.object_key =
                build_bronze_content_object_key(&plan.object_key, &plan.checksum_sha256)
                    .with_context(|| {
                        format!("failed to content-qualify {}", plan.object_key.as_str())
                    })?;
            Ok(plan)
        };
        let landed = land_file(self.ledger, self.storage, landing, plan).await?;
        self.saw(&item, &landed.checksum_sha256, landed.run_id, landed.new)
            .await
    }

    /// Lands one pass, which its rows call `id`: every answer's line in one gzip JSON Lines object.
    ///
    /// # Errors
    /// A line holds a newline, or the ledger or the store refuses.
    pub async fn pass(&mut self, id: &str, lines: &[String], _whole: Whole) -> anyhow::Result<()> {
        let item = self.dataset.edition_id(id);
        let (leaf, operation) = (self.dataset.leaf(), self.dataset.operation());
        let mut objects = JsonLinesWriter::new(
            LineObjects {
                source: self.spec.catalog_entry(self.dataset, self.at)?,
                operation: &operation,
                collected_at: self.at,
                file_id: Box::new(|_| leaf.clone()),
                content_qualified: true,
                params: Box::new(|| json!({ "pass": item })),
            },
            Target::Live {
                uow: self.ledger,
                storage: self.storage,
            },
        )?;
        objects.push_group(lines).await?;
        let landed = objects.finish().await?;
        let [object] = landed.as_slice() else {
            bail!("{item} landed as {} objects: a pass is one", landed.len());
        };
        let run = object.run_id.context("a live object names its run")?;
        self.saw(&item, &object.checksum_sha256, run, object.new)
            .await
    }

    async fn saw(
        &mut self,
        item: &str,
        checksum: &str,
        run: IngestionRunId,
        new: bool,
    ) -> anyhow::Result<()> {
        if new {
            self.landed += 1;
            tracing::info!(item, "landed");
            self.seen.landed(item, checksum, run, self.at).await
        } else {
            self.seen.note(item, checksum, self.at).await
        }
    }
}
