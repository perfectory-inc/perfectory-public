//! Industrial-complex Gold profile artifact export.
//!
//! Reads the current rows of `gold.industrial_complex_profile` from the Iceberg catalog (the catalog's
//! table since its takeover) and writes one immutable profile object per
//! industrial complex, create-only. Its summary is the input
//! `publish-industrial-complex-gold-pointer` needs: the object key, its checksum, its size, and the
//! snapshot it represents.
//!
//! The address template is optional here and required there: an object is a fact,
//! an address is a publication. Writing the artifact must not wait on a serving hostname, but
//! pointing consumers at it must not proceed without one.
//!
//! The artifacts are written to the lakehouse bucket under `gold/`, beside the other Gold
//! artifacts a client fetches. The bucket that run wrote to is recorded in the
//! summary, so a run that reached the wrong one says so in its own output.
//!
//! The command does not publish pointers. Producing the object and pointing at it are separate
//! failures, and were separated so a half-run cannot leave a pointer aimed at nothing.

mod complex_index;
mod complexes;
mod document_facts;
mod profile_document;
mod verify;

use std::{
    collections::{BTreeSet, HashMap},
    num::NonZeroU64,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use chrono::{SecondsFormat, Utc};
use foundation_publisher_core::code_change;
use foundation_shared_kernel::{ObjectKey, ObjectUrlTemplate};
use futures_util::{stream, StreamExt as _, TryStreamExt as _};
use lakehouse_domain::GOLD_COMPLEX_DOCUMENT_FACTS;
use lakehouse_infrastructure::IcebergSnapshotManifestList;
use serde::Serialize;
use serde_json::{Map as JsonMap, Value as JsonValue};
use uuid::Uuid;

use crate::complex_catalog_current::{self, CATALOG_VERSIONS};
use crate::industrial_complex_gold_profile_store::{
    local_root, ProfileObjectStore as ProfileOutput, ProfileStoreConfig as ProfileOutputConfig,
};
use complex_index::{IndexDocument, IndexEntry, IndexSource};
use document_facts::DocumentFacts;
use foundation_publisher_silver::duckdb_parquet_stage::rows_at;
use foundation_shared_kernel::settings;
use profile_document::{GoldSnapshotProvenance, ProfileArtifact};

const SUMMARY_SCHEMA_VERSION: &str =
    "foundation-platform.industrial_complex_gold_profile_export_summary.v1";
const CONFIRM_ENV: &str = "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_GOLD_PROFILE_CONFIRM_EXPORT";
const OUTPUT_STORAGE_DRIVER_ENV: &str =
    "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_GOLD_PROFILE_OUTPUT_STORAGE_DRIVER";
const OUTPUT_ROOT_ENV: &str = "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_GOLD_PROFILE_OUTPUT_ROOT";
const PROFILE_URL_TEMPLATE_ENV: &str =
    "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_GOLD_PROFILE_URL_TEMPLATE";
const EXPECTED_ROW_COUNT_ENV: &str =
    "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_GOLD_PROFILE_EXPECTED_ROW_COUNT";
const MAX_CONCURRENCY_ENV: &str =
    "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_GOLD_PROFILE_MAX_CONCURRENCY";
const SUMMARY_PATH_ENV: &str = "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_GOLD_PROFILE_SUMMARY_PATH";
/// The 시도 an attended run verifies (the launch's `verify_sido`, collect_lane.attended_environment).
const VERIFY_SIDO_ENV: &str = "FOUNDATION_PLATFORM_INDUSTRIAL_COMPLEX_GOLD_PROFILE_VERIFY_SIDO";
const DEFAULT_MAX_CONCURRENCY: usize = 8;
const MAX_CONCURRENCY: usize = 32;

/// Runs the industrial-complex Gold profile export.
pub async fn run() -> anyhow::Result<()> {
    let config = ProfileExportConfig::from_env()?;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env()
        .await
        .context("failed to configure the Iceberg catalog")?;
    let snapshot = catalog
        .load_current_snapshot_manifest_list(
            foundation_publisher_core::lakehouse_catalog::contract_table(CATALOG_VERSIONS)?,
        )
        .await
        .context("failed to resolve the Gold catalog snapshot")?
        .with_context(|| format!("{CATALOG_VERSIONS} has no current Iceberg snapshot to export"))?;

    // Absent until the fact job's first fold: then no profile carries document facts.
    let facts_snapshot = catalog
        .load_current_snapshot_manifest_list(GOLD_COMPLEX_DOCUMENT_FACTS.table_name)
        .await
        .context("failed to resolve the complex document facts snapshot")?;

    // Each table is read by `DuckDB` with the run's lakehouse read (`rows_at`).
    let facts = match &facts_snapshot {
        Some(facts_snapshot) => document_facts::current(facts_snapshot)?,
        None => HashMap::new(),
    };
    let output = ProfileOutput::open(&config.output)?;
    // An attended run that names a 시도 holds what is served of it to Gold, the launch check, and
    // writes nothing.
    if let Some(sido) = settings::one(VERIFY_SIDO_ENV)? {
        let scanned = rows_at(
            complex_catalog_current::versions_contract()?,
            lakehouse_infrastructure::SnapshotPin::head(snapshot.snapshot_id),
        )?;
        // The profile gateway's public host, where the web app reads the index and the profiles.
        let base_url = format!(
            "https://{}",
            foundation_publisher_core::profile_gateway_contract::profile_gateway_policy()?
                .public_hostname
        );
        let verified = verify::served_against_gold(
            &output,
            &complex_catalog_current::current_rows(&scanned)?,
            &snapshot.snapshot_id.to_string(),
            &facts,
            &sido,
            &base_url,
        )
        .await?;
        tracing::info!(report = ?verified, "industrial-complex documents served against Gold");
        foundation_publisher_core::pipes::outcome(
            "unchanged",
            Some(&serde_json::json!({ "findings": { "served_vs_gold": verified } })),
        );
        return Ok(());
    }
    let summary = export(&config, &output, &snapshot, &facts).await?;
    let told = complexes::give(&snapshot, facts_snapshot.as_ref(), &facts).await?;

    if let Some(summary_path) = &config.summary_path {
        write_summary(summary_path, &summary)?;
    }

    if summary.profile_url_template.is_none() {
        tracing::warn!(
            env = PROFILE_URL_TEMPLATE_ENV,
            "profile artifacts were written without an address template;              publish-industrial-complex-gold-pointer requires one before consumers can fetch them"
        );
    }

    tracing::info!(
        output_bucket = summary.output_bucket.as_deref().unwrap_or("(local)"),
        gold_table = %summary.gold_table,
        gold_iceberg_snapshot_id = %summary.gold_iceberg_snapshot_id,
        scanned_row_count = summary.scanned_row_count,
        artifact_count = summary.artifact_count,
        created_object_count = summary.created_object_count,
        reused_object_count = summary.reused_object_count,
        unchanged_profile_count = summary.unchanged_profile_count,
        index_generation = ?summary.index_generation,
        unnamed_excerpt_count = summary.unnamed_excerpt_count,
        output_storage_driver = summary.output_storage_driver,
        "industrial-complex Gold profile export succeeded"
    );
    // The run's outcome (the host script read it from the summary): a new index generation changed
    // what the edge serves. Under a Dagster Pipes session, the lane's report.
    let word = if summary.index_generation.is_some() || told != serde_json::json!({}) {
        "changed"
    } else {
        "unchanged"
    };
    let left_out = (summary.unnamed_excerpt_count > 0).then(|| {
        format!(
            "{} excerpts were left out: the front's documents.json does not name them",
            summary.unnamed_excerpt_count
        )
    });
    let mut said = serde_json::to_value(&summary)?;
    said["edition"] = told;
    foundation_publisher_core::pipes::outcome_warned(word, Some(&said), left_out.as_deref());
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct ProfileExportConfig {
    output: ProfileOutputConfig,
    profile_url_template: Option<ObjectUrlTemplate>,
    expected_row_count: Option<u64>,
    max_concurrency: usize,
    summary_path: Option<PathBuf>,
    /// The code version the run rebuilds under (`code_change::rebuild`).
    rebuild: Option<String>,
}

#[derive(Debug, Serialize)]
struct ProfileExportSummary {
    schema_version: &'static str,
    profile_schema_version: String,
    generated_at_utc: String,
    export_run_id: Uuid,
    gold_table: String,
    gold_iceberg_snapshot_id: String,
    gold_metadata_location: String,
    gold_manifest_list_location: String,
    scanned_row_count: u64,
    output_storage_driver: &'static str,
    output_bucket: Option<String>,
    profile_url_template: Option<String>,
    artifact_count: u64,
    created_object_count: u64,
    reused_object_count: u64,
    placeholder_parcel_count_row_count: u64,
    null_calculated_area_row_count: u64,
    /// Complexes whose Gold content is the one the index already served: their profiles were not
    /// written again, and their pointers stay where they were.
    unchanged_profile_count: u64,
    /// The index generation this run published, or `None` when every entry was unchanged.
    index_generation: Option<u64>,
    /// Complexes whose profile carries admitted document facts.
    document_facts_complex_count: u64,
    /// Excerpts left out of the profiles, for the front does not name their files (`documents.json`).
    unnamed_excerpt_count: u64,
    /// Profiles this run wrote (created, or found byte-identical), not the unchanged ones.
    artifacts: Vec<ProfileExportEntry>,
}

/// One published profile, named the way `publish-industrial-complex-gold-pointer` reads it.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
struct ProfileExportEntry {
    complex_id: String,
    official_complex_code: Option<String>,
    current_version: String,
    profile_object_key: String,
    profile_url: Option<String>,
    profile_size_bytes: u64,
    profile_row_count: u64,
    profile_checksum_sha256: String,
    source_snapshot_id: String,
    iceberg_snapshot_id: String,
    published_at_utc: String,
    created: bool,
}

impl ProfileExportConfig {
    fn from_env() -> anyhow::Result<Self> {
        let confirm = settings::one(CONFIRM_ENV)?.unwrap_or_default();
        ensure!(
            confirm.eq_ignore_ascii_case("true"),
            "{CONFIRM_ENV} must be true"
        );

        let profile_url_template = settings::one(PROFILE_URL_TEMPLATE_ENV)?
            .map(|raw| {
                ObjectUrlTemplate::parse(raw.as_str())
                    .map_err(|error| anyhow::anyhow!("{PROFILE_URL_TEMPLATE_ENV} {error}"))
            })
            .transpose()?;

        Ok(Self {
            output: ProfileOutputConfig::parse(
                settings::one(OUTPUT_STORAGE_DRIVER_ENV)?
                    .unwrap_or_else(|| "local".to_owned())
                    .as_str(),
                local_root(settings::one(OUTPUT_ROOT_ENV)?),
            )
            .with_context(|| format!("{OUTPUT_STORAGE_DRIVER_ENV}/{OUTPUT_ROOT_ENV}"))?,
            profile_url_template,
            expected_row_count: settings::one_parsed::<NonZeroU64>(EXPECTED_ROW_COUNT_ENV)?
                .map(NonZeroU64::get),
            max_concurrency: settings::one(MAX_CONCURRENCY_ENV)?
                .map(|value| parse_max_concurrency(value.as_str()))
                .transpose()?
                .unwrap_or(DEFAULT_MAX_CONCURRENCY),
            summary_path: settings::one(SUMMARY_PATH_ENV)?.map(PathBuf::from),
            rebuild: code_change::rebuild()?,
        })
    }
}

/// Writes one built artifact to the profile store.
///
/// The store owns create-only semantics and the canonical-key refusal; this is only the seam
/// between the document the export built and the bytes the store writes.
async fn write_artifact_create_only(
    output: &ProfileOutput,
    artifact: &ProfileArtifact,
) -> anyhow::Result<bool> {
    output
        .write_create_only(
            artifact.object_key.as_str(),
            &artifact.body,
            artifact.checksum_sha256.as_str(),
        )
        .await
}

async fn export(
    config: &ProfileExportConfig,
    output: &ProfileOutput,
    snapshot: &IcebergSnapshotManifestList,
    facts: &HashMap<String, DocumentFacts>,
) -> anyhow::Result<ProfileExportSummary> {
    let provenance = GoldSnapshotProvenance {
        table: snapshot.table_name.clone(),
        iceberg_snapshot_id: snapshot.snapshot_id.to_string(),
        metadata_location: snapshot.metadata_location.clone(),
        manifest_list_location: snapshot.manifest_list_location.clone(),
    };

    let scanned = rows_at(
        complex_catalog_current::versions_contract()?,
        lakehouse_infrastructure::SnapshotPin::head(snapshot.snapshot_id),
    )?;
    let scanned_row_count = u64::try_from(scanned.len()).context("scanned row count overflow")?;
    let rows = complex_catalog_current::current_rows(&scanned)?;
    if let Some(expected_row_count) = config.expected_row_count {
        let current = u64::try_from(rows.len()).context("current row count overflow")?;
        ensure!(
            expected_row_count == current,
            "{} snapshot {} holds {current} current rows but {expected_row_count} were expected",
            snapshot.table_name,
            snapshot.snapshot_id
        );
    }

    let mut complex_ids = BTreeSet::new();
    for row in &rows {
        let complex_id = required_row_string(row, "complex_id")?;
        ensure!(
            complex_ids.insert(complex_id.clone()),
            "Gold snapshot carries more than one row for complex {complex_id}"
        );
    }

    // Partial: a complex whose content hash is the one the current index holds
    // keeps its profile; only the others are built and written.
    let previous = match output.read_index().await? {
        Some(bytes) => Some(
            serde_json::from_slice::<IndexDocument>(&bytes)
                .context("the current industrial-complex index is not an index document")?,
        ),
        None => None,
    };
    // The index records no code version: a run told to rebuild writes every profile and the index
    // again, for the served ones were built by the old code (`code_change::whole`).
    let whole = code_change::whole(config.rebuild.as_deref());
    let served: HashMap<&str, &IndexEntry> = previous
        .iter()
        .filter(|_| !whole)
        .flat_map(|index| index.complexes.iter())
        .map(|entry| (entry.complex_id.as_str(), entry))
        .collect();
    let mut index_entries = Vec::with_capacity(rows.len());
    let mut changed = Vec::new();
    let mut document_facts_complex_count = 0_u64;
    let mut unnamed_excerpt_count = 0_u64;
    for row in &rows {
        let complex_facts = facts_of(facts, row);
        document_facts_complex_count += u64::from(complex_facts.is_some());
        unnamed_excerpt_count += complex_facts
            .as_ref()
            .map_or(0, |facts| facts.unnamed_excerpt_count);
        let content = complex_index::content_sha256(&document_facts::content_row(
            row,
            complex_facts.as_ref(),
        ))?;
        let complex_id = required_row_string(row, "complex_id")?;
        match served.get(complex_id.as_str()) {
            Some(entry) if entry.content_sha256 == content => {
                index_entries.push(complex_index::entry(
                    row,
                    entry.profile_object_key.clone(),
                    content,
                )?);
            }
            _ => changed.push((row, content)),
        }
    }
    let unchanged_profile_count =
        u64::try_from(index_entries.len()).context("unchanged count overflow")?;
    let changed_rows = changed
        .iter()
        .map(|(row, _)| (*row).clone())
        .collect::<Vec<_>>();
    let entries = write_artifacts(config, output, &provenance, &changed_rows, facts).await?;
    for ((row, content), written) in changed.into_iter().zip(&entries) {
        index_entries.push(complex_index::entry(
            row,
            written.profile_object_key.clone(),
            content,
        )?);
    }
    let source = IndexSource {
        table: provenance.table.clone(),
        iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
    };
    let index_generation =
        match IndexDocument::next(previous.as_ref(), source, index_entries, whole)? {
            Some(mut index) => Some(
                output
                    .publish_index(index.generation, |generation| {
                        index.generation = generation;
                        index.body()
                    })
                    .await?,
            ),
            None => None,
        };

    let created_object_count = entries.iter().filter(|entry| entry.created).count();
    Ok(ProfileExportSummary {
        schema_version: SUMMARY_SCHEMA_VERSION,
        profile_schema_version: profile_document::profile_schema()?.0,
        generated_at_utc: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        export_run_id: Uuid::now_v7(),
        gold_table: provenance.table.clone(),
        gold_iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
        gold_metadata_location: provenance.metadata_location.clone(),
        gold_manifest_list_location: provenance.manifest_list_location.clone(),
        scanned_row_count,
        output_storage_driver: output.storage_driver(),
        output_bucket: output.bucket().map(ToOwned::to_owned),
        profile_url_template: config
            .profile_url_template
            .as_ref()
            .map(|template| template.as_str().to_owned()),
        artifact_count: u64::try_from(entries.len()).context("artifact count overflow")?,
        created_object_count: u64::try_from(created_object_count)
            .context("created object count overflow")?,
        reused_object_count: u64::try_from(entries.len() - created_object_count)
            .context("reused object count overflow")?,
        placeholder_parcel_count_row_count: count_rows(&rows, |row| {
            row.get("parcel_count").and_then(JsonValue::as_i64) == Some(0)
        })?,
        null_calculated_area_row_count: count_rows(&rows, |row| {
            row.get("calculated_area_sqm")
                .is_none_or(JsonValue::is_null)
        })?,
        unchanged_profile_count,
        index_generation,
        document_facts_complex_count,
        unnamed_excerpt_count,
        artifacts: entries,
    })
}

async fn write_artifacts(
    config: &ProfileExportConfig,
    output: &ProfileOutput,
    provenance: &GoldSnapshotProvenance,
    rows: &[JsonMap<String, JsonValue>],
    facts: &HashMap<String, DocumentFacts>,
) -> anyhow::Result<Vec<ProfileExportEntry>> {
    // Built eagerly rather than through a closure: a closure returning a future that borrows its
    // argument needs a higher-ranked bound the compiler cannot infer here.
    let mut writes = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        writes.push(write_artifact(
            config,
            output,
            provenance,
            row,
            facts_of(facts, row),
            index,
        ));
    }
    let mut indexed = stream::iter(writes)
        .buffer_unordered(config.max_concurrency)
        .try_collect::<Vec<_>>()
        .await?;

    indexed.sort_by_key(|(index, _)| *index);
    Ok(indexed.into_iter().map(|(_, entry)| entry).collect())
}

async fn write_artifact(
    config: &ProfileExportConfig,
    output: &ProfileOutput,
    provenance: &GoldSnapshotProvenance,
    row: &JsonMap<String, JsonValue>,
    facts: Option<DocumentFacts>,
    index: usize,
) -> anyhow::Result<(usize, ProfileExportEntry)> {
    let artifact = profile_document::build_with_facts(provenance, row, facts.as_ref())?;
    let created = write_artifact_create_only(output, &artifact).await?;
    let entry = export_entry(config, provenance, row, &artifact, created)?;
    Ok((index, entry))
}

fn export_entry(
    config: &ProfileExportConfig,
    provenance: &GoldSnapshotProvenance,
    row: &JsonMap<String, JsonValue>,
    artifact: &ProfileArtifact,
    created: bool,
) -> anyhow::Result<ProfileExportEntry> {
    let object_key = ObjectKey::parse(artifact.object_key.as_str())
        .map_err(|error| anyhow::anyhow!("profile object key is not publishable: {error}"))?;
    Ok(ProfileExportEntry {
        complex_id: artifact.complex_id.clone(),
        official_complex_code: row
            .get("official_complex_code")
            .and_then(JsonValue::as_str)
            .map(ToOwned::to_owned),
        current_version: artifact.artifact_id.to_string(),
        profile_object_key: artifact.object_key.clone(),
        profile_url: config
            .profile_url_template
            .as_ref()
            .map(|template| template.materialize(&object_key)),
        profile_size_bytes: u64::try_from(artifact.body.len())
            .context("profile artifact size overflow")?,
        // One document describes one complex, which is what the per-complex pointer counts.
        profile_row_count: 1,
        profile_checksum_sha256: artifact.checksum_sha256.clone(),
        source_snapshot_id: required_row_string(row, "source_snapshot_id")?,
        // The snapshot actually scanned, not the Gold table's `iceberg_snapshot_id` column: that
        // column records the job argument the projection was built from and is carried verbatim
        // inside the artifact.
        iceberg_snapshot_id: provenance.iceberg_snapshot_id.clone(),
        published_at_utc: required_row_string(row, "published_at_utc")?,
        created,
    })
}

/// The admitted document facts of the complex a catalog row describes, by its official code, as
/// they stand against that row.
fn facts_of(
    facts: &HashMap<String, DocumentFacts>,
    row: &JsonMap<String, JsonValue>,
) -> Option<DocumentFacts> {
    row.get("official_complex_code")
        .and_then(JsonValue::as_str)
        .and_then(|code| facts.get(code))
        .map(|facts| document_facts::for_readers(facts.clone(), row))
}

fn required_row_string(row: &JsonMap<String, JsonValue>, name: &str) -> anyhow::Result<String> {
    row.get(name)
        .and_then(JsonValue::as_str)
        .map(ToOwned::to_owned)
        .with_context(|| format!("Gold catalog row is missing {name}"))
}

fn count_rows(
    rows: &[JsonMap<String, JsonValue>],
    predicate: impl Fn(&JsonMap<String, JsonValue>) -> bool,
) -> anyhow::Result<u64> {
    u64::try_from(rows.iter().filter(|row| predicate(row)).count())
        .context("Gold row tally overflow")
}

fn write_summary(path: &Path, summary: &ProfileExportSummary) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("failed to create summary directory {}", parent.display()))?;
    }
    let payload = serde_json::to_vec_pretty(summary)
        .context("failed to serialize the Gold profile export summary")?;
    std::fs::write(path, payload)
        .with_context(|| format!("failed to write the summary {}", path.display()))
}

fn parse_max_concurrency(value: &str) -> anyhow::Result<usize> {
    let parsed = value
        .parse::<usize>()
        .with_context(|| format!("{MAX_CONCURRENCY_ENV} must be a positive integer"))?;
    ensure!(
        (1..=MAX_CONCURRENCY).contains(&parsed),
        "{MAX_CONCURRENCY_ENV} must be between 1 and {MAX_CONCURRENCY}"
    );
    Ok(parsed)
}

#[cfg(test)]
mod tests;
