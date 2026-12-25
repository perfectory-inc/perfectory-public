//! A Bronze ledger that keeps what a landing records, for the collectors' tests.

use std::sync::{Mutex, MutexGuard};

use anyhow::{ensure, Context as _};
use async_trait::async_trait;
use collection_application::ports::{BronzeIngestUnitOfWork, CompleteIngestionRunCommand};
use collection_domain::{
    BronzeObject, CollectionError, IngestionRun, SchemaProfile, SourceCatalogEntry,
};
use foundation_shared_kernel::ids::SourceCatalogId;
use serde::Serialize;
use serde_json::{json, Value as JsonValue};
use uuid::Uuid;

/// Keeps every row in the order it was recorded: a run as it was created, not as it ended.
#[derive(Debug, Default)]
pub struct RecordingLedger {
    sources: Mutex<Vec<SourceCatalogEntry>>,
    runs: Mutex<Vec<IngestionRun>>,
    completions: Mutex<Vec<CompleteIngestionRunCommand>>,
    objects: Mutex<Vec<BronzeObject>>,
    refuses_to_end_runs: bool,
}

impl RecordingLedger {
    /// A ledger that keeps every row but refuses to end a run.
    #[must_use]
    pub fn refusing_to_end_runs() -> Self {
        Self {
            refuses_to_end_runs: true,
            ..Self::default()
        }
    }

    /// The sources registered, with the id the ledger gave each.
    ///
    /// # Errors
    /// Fails when a test poisoned the lock.
    pub fn sources(&self) -> Result<Vec<SourceCatalogEntry>, CollectionError> {
        Ok(lock(&self.sources)?.clone())
    }

    /// The runs as they were created.
    ///
    /// # Errors
    /// Fails when a test poisoned the lock.
    pub fn runs(&self) -> Result<Vec<IngestionRun>, CollectionError> {
        Ok(lock(&self.runs)?.clone())
    }

    /// How the runs ended.
    ///
    /// # Errors
    /// Fails when a test poisoned the lock.
    pub fn completions(&self) -> Result<Vec<CompleteIngestionRunCommand>, CollectionError> {
        Ok(lock(&self.completions)?.clone())
    }

    /// The `bronze_object` rows.
    ///
    /// # Errors
    /// Fails when a test poisoned the lock.
    pub fn objects(&self) -> Result<Vec<BronzeObject>, CollectionError> {
        Ok(lock(&self.objects)?.clone())
    }

    /// Everything one landing recorded, for a comparison with the values written out in full. The
    /// random ids are checked against each other and left out, and so are the wall-clock end of the
    /// run and the fields that hold nothing.
    ///
    /// # Errors
    /// Fails when the ledger holds anything but one landing whose rows name each other.
    pub fn one_landing(&self) -> anyhow::Result<JsonValue> {
        let (sources, runs) = (self.sources()?, self.runs()?);
        let (completions, objects) = (self.completions()?, self.objects()?);
        let ([source], [run], [end], [object]) = (
            sources.as_slice(),
            runs.as_slice(),
            completions.as_slice(),
            objects.as_slice(),
        ) else {
            anyhow::bail!(
                "the ledger holds {} sources, {} runs, {} ended runs and {} objects, not one landing",
                sources.len(),
                runs.len(),
                completions.len(),
                objects.len()
            );
        };
        ensure!(
            run.source_catalog_id == source.id
                && object.source_catalog_id == source.id
                && object.ingestion_run_id == run.id
                && end.id == run.id,
            "the rows of the landing do not name each other"
        );
        Ok(json!({
            "source": held(source, &["id"])?,
            "run": held(run, &["id", "source_catalog_id"])?,
            "object": held(object, &["id", "source_catalog_id", "ingestion_run_id"])?,
            "end": {
                "status": end.status.wire_name(),
                "logical_records_seen": end.logical_records_seen,
                "objects_written": end.objects_written,
                "error_message": end.error_message,
            },
        }))
    }
}

/// `row` as JSON without `ids` and without the fields that hold nothing.
fn held(row: &impl Serialize, ids: &[&str]) -> anyhow::Result<JsonValue> {
    let mut row = serde_json::to_value(row)?;
    row.as_object_mut()
        .context("a ledger row is a JSON object")?
        .retain(|name, value| !ids.contains(&name.as_str()) && !value.is_null());
    Ok(row)
}

fn lock<T>(rows: &Mutex<T>) -> Result<MutexGuard<'_, T>, CollectionError> {
    rows.lock()
        .map_err(|_| CollectionError::Infrastructure("lock poisoned".to_owned()))
}

#[async_trait]
impl BronzeIngestUnitOfWork for RecordingLedger {
    async fn upsert_source_catalog_entry(
        &self,
        entry: &SourceCatalogEntry,
    ) -> Result<SourceCatalogEntry, CollectionError> {
        // One id per slug, as the ledger's upsert on `slug` returns.
        let mut source = entry.clone();
        source.id = SourceCatalogId::new(Uuid::new_v5(&Uuid::NAMESPACE_OID, entry.slug.as_bytes()));
        let mut sources = lock(&self.sources)?;
        if !sources.iter().any(|held| held.id == source.id) {
            sources.push(source.clone());
        }
        drop(sources);
        Ok(source)
    }

    async fn create_ingestion_run(
        &self,
        run: &IngestionRun,
    ) -> Result<IngestionRun, CollectionError> {
        lock(&self.runs)?.push(run.clone());
        Ok(run.clone())
    }

    async fn complete_ingestion_run(
        &self,
        command: CompleteIngestionRunCommand,
    ) -> Result<IngestionRun, CollectionError> {
        if self.refuses_to_end_runs {
            return Err(CollectionError::Infrastructure(
                "synthetic ledger outage".to_owned(),
            ));
        }
        let mut run = self
            .runs()?
            .into_iter()
            .find(|run| run.id == command.id)
            .ok_or_else(|| CollectionError::IngestionRunNotFound(command.id.to_string()))?;
        lock(&self.completions)?.push(command.clone());
        run.status = command.status;
        run.finished_at = Some(command.finished_at);
        run.logical_records_seen = command.logical_records_seen;
        run.objects_written = command.objects_written;
        run.error_message = command.error_message;
        Ok(run)
    }

    async fn find_bronze_object_by_object_key(
        &self,
        source_catalog_id: SourceCatalogId,
        object_key: &str,
    ) -> Result<Option<BronzeObject>, CollectionError> {
        Ok(self.objects()?.into_iter().find(|object| {
            object.source_catalog_id == source_catalog_id
                && object.object_key.as_str() == object_key
        }))
    }

    async fn record_bronze_object(
        &self,
        object: &BronzeObject,
    ) -> Result<BronzeObject, CollectionError> {
        lock(&self.objects)?.push(object.clone());
        Ok(object.clone())
    }

    async fn upsert_schema_profile(
        &self,
        profile: &SchemaProfile,
    ) -> Result<SchemaProfile, CollectionError> {
        Ok(profile.clone())
    }
}
