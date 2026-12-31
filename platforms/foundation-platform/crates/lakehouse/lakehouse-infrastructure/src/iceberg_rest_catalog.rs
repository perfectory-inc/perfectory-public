//! Iceberg REST catalog adapter.
//!
//! This adapter uses the standard Iceberg REST catalog table-loading endpoint. Cloudflare R2 Data
//! Catalog support enters through configuration only; application code still sees the provider
//! neutral `LakehouseCatalog` port.

mod allowed_tables;
mod candidate;
mod commits;
mod rebuild;
mod table_source;

pub use allowed_tables::{AllowedTables, AllowedTablesSetting, ALLOWED_TABLES_ENV, NO_TABLES};
pub use candidate::{
    held_properties, Candidate, CandidateBranches, CandidateBranchesSetting, CandidateCommit,
    CandidatePublished, CurrentRowsAt, CANDIDATE_BRANCHES_ENV,
};
pub use commits::{Reshape, TableChange};
pub use rebuild::{
    onto_branch, rebuild_branch, stale_durable_copies, RebuildBranches, RebuildBranchesSetting,
    RebuildPublished, RebuildStart, REBUILD_BRANCHES_ENV, REBUILD_BRANCH_KEEPS, REBUILD_MARK,
};
pub use table_source::TableMetadataSource;

use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};

use async_trait::async_trait;
use lakehouse_application::ports::{
    LakehouseCatalog, LakehouseTableMetadata, LakehouseTableSnapshot,
};
use lakehouse_domain::{LakehouseError, LakehouseTableContract};
use reqwest::StatusCode;
use serde::Deserialize;

use crate::lakehouse_config::LakehouseCatalogConfig;
use outbound_http_infrastructure::RequestCircuitBreaker;
use outbound_http_infrastructure::{
    classify_response, execute_retryable, redact_transport_error, shared_http_client, AttemptError,
    ResilienceAudit, ResilienceCtx, RetryDecision, ICEBERG,
};

/// Provider label shared by the circuit breaker, audit events, and error messages.
const PROVIDER: &str = "Iceberg REST catalog";

pub(super) const ICEBERG_ACCESS_DELEGATION_HEADER: &str = "X-Iceberg-Access-Delegation";
pub(super) const VENDED_CREDENTIALS_DELEGATION: &str = "vended-credentials";

/// Where one Iceberg snapshot's manifest list lives, as the catalog reports it.
///
/// `LakehouseTableSnapshot` answers the control-plane question ("which snapshot is current").
/// Scanning the rows of that snapshot needs one more fact the catalog already returns: the
/// manifest list every data file is reachable from.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IcebergSnapshotManifestList {
    /// Fully qualified `namespace.table` that was loaded.
    pub table_name: String,
    /// Snapshot the manifest list belongs to.
    pub snapshot_id: i64,
    /// UTC update instant from the Iceberg snapshot's required `timestamp-ms` field.
    pub snapshot_timestamp_ms: i64,
    /// Storage location of the snapshot's manifest list Avro object.
    pub manifest_list_location: String,
    /// Storage location of the table metadata document the snapshot was read from.
    pub metadata_location: String,
}

/// One table's named references and the snapshots its metadata still holds.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IcebergSnapshotRefs {
    /// Fully qualified `namespace.table` that was loaded.
    pub table_name: String,
    /// Every snapshot the table metadata holds; an expired snapshot is not among them.
    pub snapshot_ids: Vec<i64>,
    /// Reference name to the snapshot it names (`main` included).
    pub refs: BTreeMap<String, IcebergSnapshotRef>,
}

/// One snapshot of a table's `main` lineage and what its writer recorded in its summary.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IcebergSnapshotSummary {
    /// The snapshot's id.
    pub snapshot_id: i64,
    /// When it was committed, from the snapshot's `timestamp-ms`.
    pub timestamp_ms: Option<i64>,
    /// The writer's summary, every value as text (Iceberg writes them as strings).
    pub summary: BTreeMap<String, String>,
}

/// The summary property a Gold build commits with the Silver snapshots it read, as a JSON object
/// of `namespace.table` to snapshot id (`gold_rebuild.py`: `SOURCE_SNAPSHOTS_PROPERTY`,
/// `pins_property_value`).
const SOURCE_SNAPSHOTS_KEY: &str = "foundation.source-iceberg-snapshots";
/// The current rows a commit of a table of appended row versions leaves; its
/// `total-records` counts every version.
pub const CURRENT_RECORDS_KEY: &str = "foundation.current-records";

impl IcebergSnapshotSummary {
    /// Rows the commit added (Iceberg's `added-records`).
    #[must_use]
    pub fn added_records(&self) -> Option<u64> {
        self.summary.get("added-records")?.parse().ok()
    }

    /// The source objects the commit recorded as loaded (`foundation.ingest-batch-objects`).
    #[must_use]
    pub fn ingested_objects(&self) -> Vec<String> {
        self.summary
            .get(INGEST_BATCH_OBJECTS_KEY)
            .map(|recorded| {
                recorded
                    .split(INGEST_OBJECT_SEPARATOR)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The input snapshots the commit was built from, `namespace.table` to snapshot id; empty
    /// when it records none (or records them malformed).
    #[must_use]
    pub fn source_snapshots(&self) -> BTreeMap<String, i64> {
        self.summary
            .get(SOURCE_SNAPSHOTS_KEY)
            .and_then(|value| serde_json::from_str::<BTreeMap<String, String>>(value).ok())
            .map(|pins| {
                pins.into_iter()
                    .filter_map(|(table, id)| Some((table, id.parse().ok()?)))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Whether the commit changed rows a reader reads: every operation but a compaction
    /// ([`COMPACTION_OPERATION`]) and an edition set under the ones held
    /// ([`lakehouse_domain::PAST_EDITION_PROPERTY`]).
    #[must_use]
    pub fn changes_rows(&self) -> bool {
        self.summary.get("operation").map(String::as_str) != Some(COMPACTION_OPERATION)
            && !self
                .summary
                .contains_key(lakehouse_domain::PAST_EDITION_PROPERTY)
    }

    /// Whether the table is known to hold no row at the commit. One whose summary counts nothing is
    /// taken to hold some.
    #[must_use]
    pub fn holds_no_row(&self) -> bool {
        self.summary.get("total-records").map(String::as_str) == Some("0")
    }

    /// Whether a reader pinned before the commit reads something else after it: neither one that
    /// changed no row it reads ([`Self::changes_rows`]) nor an append that added and removed nothing. A load that read a batch again and found every row held records the
    /// batch so, and one such commit on `silver.legal_dong_code` built every parcel's document again
    /// (5 hours, no key changed, 2026-12-16). One that records an edition counts: the day the rows
    /// hold moved. A commit whose summary counts nothing is taken to have changed rows.
    #[must_use]
    pub fn moves_pin(&self) -> bool {
        // Iceberg records the totals on every commit and leaves out a change of zero, so no change
        // recorded beside the totals is none made: no row, file or delete, added or removed.
        let counted = ["total-records", "total-data-files", "total-delete-files"]
            .iter()
            .all(|total| self.summary.contains_key(*total));
        let changed = self.summary.iter().any(|(key, value)| {
            ["added-", "deleted-", "removed-"]
                .iter()
                .any(|change| key.starts_with(change))
                && value != "0"
        });
        let adds_nothing = self.summary.get("operation").map(String::as_str) == Some("append")
            && counted
            && !changed
            && !self.summary.contains_key(EDITION_KEY);
        self.changes_rows() && !adds_nothing
    }
}

/// `main`'s head and its ancestors, newest first; when none of them moves a pin, then the snapshot
/// [`ROWS_TAG`] keeps and its ancestors.
fn main_history(metadata: &IcebergTableMetadata) -> Vec<IcebergSnapshotSummary> {
    let mut history = summaries(metadata, main_head(metadata));
    if !history.is_empty() && !history.iter().any(IcebergSnapshotSummary::moves_pin) {
        let kept = metadata.refs.get(ROWS_TAG).map(|tag| tag.snapshot_id);
        if !history.iter().any(|held| Some(held.snapshot_id) == kept) {
            history.extend(summaries(metadata, kept));
        }
    }
    history
}

/// The tag the maintenance job keeps on the newest snapshot that moved a pin, before it expires
/// anything (`spark_maintenance.py` `rows_tag`): the head's rows are still found under it once every
/// commit since the last change is older than the retention window.
const ROWS_TAG: &str = "foundation-rows";

/// Iceberg's operation of a commit that rewrites data files and changes no row: a compaction (the
/// maintenance job's `rewrite_data_files`, R2's own).
pub const COMPACTION_OPERATION: &str = "replace";

/// The snapshot a reader pins an input to: the newest that changed what it reads
/// ([`IcebergSnapshotSummary::moves_pin`]).
///
/// `history` is `main`'s lineage, newest first
/// ([`IcebergRestCatalog::load_main_snapshot_history`]). The snapshot holds the head's rows, and a
/// compaction after it moves no pin, so maintenance
/// starts no rebuild (W129 2026-12-15: compacting `silver.parcel_lineage` moved the real
/// transaction build's pin, and its retry built 시도 11 again for 70 minutes with no row changed).
/// When the metadata holds no commit that moves a pin (it expired), the oldest held, which a later
/// compaction does not move either. `None` for an empty history, and for a head that holds no row
/// ([`IcebergSnapshotSummary::holds_no_row`]): a reader waits for that table's load, as for one never
/// loaded, rather than build what it writes without it.
#[must_use]
pub fn data_head(history: &[IcebergSnapshotSummary]) -> Option<&IcebergSnapshotSummary> {
    history
        .iter()
        .find(|snapshot| snapshot.moves_pin())
        .or_else(|| history.last())
        .filter(|head| !head.holds_no_row())
}

/// Whether snapshots `a` and `b` of `history` (a `main` lineage, newest first) hold the same rows.
///
/// They do when they are the same snapshot, or one an ancestor of the other with only commits that
/// move no pin ([`IcebergSnapshotSummary::moves_pin`]) after it up to the other. A snapshot outside `history` holds
/// no rows it can vouch for.
#[must_use]
pub fn same_rows(history: &[IcebergSnapshotSummary], a: i64, b: i64) -> bool {
    if a == b {
        return true;
    }
    let at = |id: i64| {
        history
            .iter()
            .position(|snapshot| snapshot.snapshot_id == id)
    };
    let (Some(a), Some(b)) = (at(a), at(b)) else {
        return false;
    };
    let (newer, older) = (a.min(b), a.max(b));
    history[newer..older]
        .iter()
        .all(|snapshot| !snapshot.moves_pin())
}

/// Every snapshot a table's metadata holds, with what a writer recorded of each: the register a
/// gate that authenticates retained history walks (the FLOOR history gate).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IcebergSnapshotRegistry {
    /// The table's UUID; a replaced table has another.
    pub table_uuid: uuid::Uuid,
    /// The snapshot `main` names, `None` for a table never written.
    pub head: Option<i64>,
    /// Every snapshot the metadata still holds, in the metadata's order.
    pub snapshots: Vec<IcebergRegisteredSnapshot>,
}

/// What [`IcebergRestCatalog::load_ingest_commit_log`] reads.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct IngestCommitLog {
    /// The snapshot `main` names, `None` for a table never written.
    pub head: Option<i64>,
    /// Every snapshot the metadata holds: its parent and its commit instant in ms.
    pub snapshots: BTreeMap<i64, (Option<i64>, i64)>,
    /// Every load identity `main` records, with the snapshot that appended it.
    pub ingested: BTreeMap<String, i64>,
}

/// One snapshot of an [`IcebergSnapshotRegistry`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IcebergRegisteredSnapshot {
    /// The snapshot's id.
    pub snapshot_id: i64,
    /// The snapshot it was committed on; `None` for a table's first.
    pub parent_snapshot_id: Option<i64>,
    /// The writer's summary, every value as text; Iceberg's `operation` is one of its keys.
    pub summary: BTreeMap<String, String>,
}

impl IcebergRegisteredSnapshot {
    /// The commit's operation (`append`, `overwrite`, …), from the summary.
    #[must_use]
    pub fn operation(&self) -> Option<&str> {
        self.summary.get("operation").map(String::as_str)
    }
}

/// One named reference of an Iceberg table.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IcebergSnapshotRef {
    /// Snapshot the reference names.
    pub snapshot_id: i64,
    /// `branch` or `tag`.
    pub kind: String,
}

/// Provider-neutral Iceberg REST catalog client.
#[derive(Clone, Debug)]
pub struct IcebergRestCatalog {
    config: LakehouseCatalogConfig,
    client: reqwest::Client,
    catalog_prefix: Arc<OnceLock<String>>,
    circuit_breaker: RequestCircuitBreaker,
    audit: ResilienceAudit,
    source: Option<Arc<dyn TableMetadataSource>>,
    allowed: AllowedTables,
    /// The declared rebuilds this run writes, each table's branch seen as its `main` (`rebuild.rs`).
    rebuilds: RebuildBranches,
    /// The candidates this run writes, each table's branch seen as its `main` (`candidate.rs`).
    candidates: CandidateBranches,
}

impl IcebergRestCatalog {
    /// Creates a new Iceberg REST catalog client over `config` alone: the current catalog's token, or
    /// no identity at all. A run opens its catalog from its settings instead
    /// (`foundation_publisher_core::lakehouse_catalog::CatalogSettings::rest_catalog`, the one caller of
    /// every command; the API's metadata reader holds its own read-only token): in Lakekeeper mode the
    /// lane's client is its identity, and this
    /// constructor over the token configuration asks Lakekeeper with none. The
    /// workspace's `clippy.toml` refuses every other call (`disallowed_methods`).
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the resilience-configured HTTP client cannot be built.
    pub fn new(config: LakehouseCatalogConfig) -> Result<Self, LakehouseError> {
        Self::build(config)
    }

    /// [`Self::new`]'s body, which [`Self::with_table_source`] shares.
    fn build(config: LakehouseCatalogConfig) -> Result<Self, LakehouseError> {
        let client = shared_http_client(PROVIDER, &ICEBERG)
            .map_err(crate::outbound_http_error::into_lakehouse_error)?;
        Ok(Self {
            config,
            client,
            catalog_prefix: Arc::new(OnceLock::new()),
            circuit_breaker: RequestCircuitBreaker::new(PROVIDER, ICEBERG.circuit_breaker),
            audit: ResilienceAudit::new(PROVIDER),
            source: None,
            allowed: AllowedTables::from_env()?,
            rebuilds: RebuildBranches::from_env()?,
            candidates: CandidateBranches::from_env()?,
        })
    }

    /// This client with `allowed` as the run's list of tables in place of its environment's (`AllowedTables`).
    #[must_use]
    pub fn with_allowed_tables(mut self, allowed: AllowedTables) -> Self {
        self.allowed = allowed;
        self
    }

    const fn resilience_ctx(&self) -> ResilienceCtx<'_> {
        ResilienceCtx {
            breaker: Some(&self.circuit_breaker),
            policy: &ICEBERG,
            audit: &self.audit,
        }
    }

    fn config_url(&self) -> Result<reqwest::Url, LakehouseError> {
        let mut url = self.base_v1_url()?;

        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|()| LakehouseError::Upstream("catalog URI cannot be a base".into()))?;
            segments.push("config");
        }
        url.query_pairs_mut()
            .append_pair("warehouse", &self.config.warehouse);

        Ok(url)
    }

    fn load_table_url(
        &self,
        catalog_prefix: &str,
        table_name: lakehouse_domain::TableName,
    ) -> Result<reqwest::Url, LakehouseError> {
        let (namespace, table) = parse_table_name(table_name.as_str())?;
        let namespace_segment = namespace.join("\u{001f}");
        let mut url = self.base_v1_url()?;

        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|()| LakehouseError::Upstream("catalog URI cannot be a base".into()))?;
            segments.extend(prefix_segments(catalog_prefix));
            segments.push("namespaces");
            segments.push(&namespace_segment);
            segments.push("tables");
            segments.push(table);
        }

        Ok(url)
    }

    fn base_v1_url(&self) -> Result<reqwest::Url, LakehouseError> {
        let mut url = reqwest::Url::parse(&self.config.catalog_uri)
            .map_err(|error| LakehouseError::Upstream(error.to_string()))?;
        let already_has_v1 = url.path_segments().is_some_and(|mut segments| {
            segments.rfind(|segment| !segment.is_empty()) == Some("v1")
        });

        {
            let mut segments = url
                .path_segments_mut()
                .map_err(|()| LakehouseError::Upstream("catalog URI cannot be a base".into()))?;
            segments.pop_if_empty();
            if !already_has_v1 {
                segments.push("v1");
            }
        }

        Ok(url)
    }

    async fn catalog_prefix(&self) -> Result<String, LakehouseError> {
        if let Some(prefix) = self.catalog_prefix.get() {
            return Ok(prefix.clone());
        }

        let prefix = self.fetch_catalog_prefix().await?;
        let _ = self.catalog_prefix.set(prefix.clone());

        Ok(self.catalog_prefix.get().cloned().unwrap_or(prefix))
    }

    async fn fetch_catalog_prefix(&self) -> Result<String, LakehouseError> {
        let url = self.config_url()?;
        execute_retryable(&self.resilience_ctx(), || {
            self.fetch_catalog_prefix_once(&url)
        })
        .await
        .map_err(crate::outbound_http_error::into_lakehouse_error)
    }

    async fn fetch_catalog_prefix_once(&self, url: &reqwest::Url) -> Result<String, AttemptError> {
        let request = self.attempt_headers(self.client.get(url.clone())).await?;
        let response = request
            .send()
            .await
            .map_err(|error| AttemptError::Retryable {
                message: redact_transport_error(&error),
                retry_after: None,
            })?;

        let status = response.status();
        if !status.is_success() {
            return Err(match classify_response(status, response.headers()) {
                RetryDecision::Retryable { retry_after } => AttemptError::Retryable {
                    message: format!("HTTP {status}"),
                    retry_after,
                },
                RetryDecision::NotRetryable => {
                    AttemptError::Fatal(outbound_http_infrastructure::OutboundHttpError::new(
                        format!("Iceberg REST catalog config failed with status {status}"),
                    ))
                }
            });
        }

        // Body transport reads are transient-class (retryable); only the decode is fatal —
        // same attempt semantics as the other migrated JSON clients.
        let raw_payload = response
            .bytes()
            .await
            .map_err(|error| AttemptError::Retryable {
                message: format!(
                    "response body read failed: {}",
                    redact_transport_error(&error)
                ),
                retry_after: None,
            })?;
        let payload: CatalogConfigResponse =
            serde_json::from_slice(&raw_payload).map_err(|error| {
                outbound_http_infrastructure::OutboundHttpError::new(error.to_string())
            })?;

        Ok(payload
            .prefix()
            .unwrap_or(&self.config.warehouse)
            .to_owned())
    }

    async fn load_table(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<LakehouseTableSnapshot>, LakehouseError> {
        let payload = self.load_table_response(table_name).await?;
        payload
            .map(|payload| {
                let snapshot_id = payload.current_snapshot_id().ok_or_else(|| {
                    LakehouseError::Upstream(
                        "Iceberg REST load table response omitted current snapshot id".into(),
                    )
                })?;
                Ok(LakehouseTableSnapshot {
                    table_name: table_name.to_string(),
                    snapshot_id,
                    metadata_location: payload.metadata_location,
                })
            })
            .transpose()
    }

    async fn load_table_metadata(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<LakehouseTableMetadata>, LakehouseError> {
        let payload = self.load_table_response(table_name).await?;
        payload
            .map(|payload| {
                let table_uuid = payload.metadata.table_uuid.ok_or_else(|| {
                    LakehouseError::Upstream(
                        "Iceberg REST load table response omitted table UUID".into(),
                    )
                })?;
                Ok(LakehouseTableMetadata {
                    table_name: table_name.to_string(),
                    table_uuid,
                    current_snapshot_id: payload.current_snapshot_id_i64(),
                    snapshot_ids: payload
                        .metadata
                        .snapshots
                        .into_iter()
                        .map(|snapshot| snapshot.snapshot_id)
                        .collect(),
                    metadata_location: payload.metadata_location,
                })
            })
            .transpose()
    }

    /// Resolves the manifest list of the table's current snapshot.
    ///
    /// Returns `Ok(None)` when the table does not exist or carries no current snapshot.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached, or when the current snapshot
    /// is present but the catalog omitted its manifest list.
    pub async fn load_current_snapshot_manifest_list(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<IcebergSnapshotManifestList>, LakehouseError> {
        let Some(payload) = self.load_table_response(table_name).await? else {
            return Ok(None);
        };
        let Some(snapshot_id) = payload.current_snapshot_id_i64() else {
            return Ok(None);
        };
        manifest_list_of(table_name, payload, snapshot_id, false).map(Some)
    }

    /// Resolves the manifest list of `snapshot`, wherever `main` stands now: a bake pinned to
    /// the snapshot it started from reads that snapshot to the end. The pin says
    /// what keeps it.
    ///
    /// Returns `Ok(None)` when the table does not exist.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached, or when the metadata no longer
    /// holds the snapshot (expired) or omits its manifest list.
    pub async fn load_snapshot_manifest_list(
        &self,
        table_name: lakehouse_domain::TableName,
        snapshot: crate::SnapshotPin,
    ) -> Result<Option<IcebergSnapshotManifestList>, LakehouseError> {
        let Some(payload) = self.load_table_response(table_name).await? else {
            return Ok(None);
        };
        manifest_list_of(table_name, payload, snapshot.id(), true).map(Some)
    }

    /// The number of live rows of `snapshot_id`, as the table metadata records it: the snapshot
    /// summary's `total-records` less its `total-position-deletes`, plus the dangling deletes among
    /// them, as `by_pnu_panel_delta.live_rows` reads it. `total-records` counts a
    /// row a merge-on-read MERGE replaced until compaction folds the delete in: on 2026-11-08 the
    /// parcel panel's merge of 69,211 changed PNUs recorded 39,930,722 for a table of 39,861,511
    /// rows, and the by-PNU bake refused its patch. A compaction (`replace`) that rewrites a data
    /// file drops its deleted rows but may keep the delete file, whose deletes then point at no live
    /// file and are still counted in `total-position-deletes` ([`dangling_position_deletes`]): on
    /// 2026-11-13 the parcel panel's compaction left 17, and the bake read 39,861,494 rows for a
    /// table of 39,861,511 and refused every run after.
    /// Equality deletes are refused: no Gold writer makes them, and their count is not one of rows.
    /// A table of appended row versions answers its current rows, `foundation.current-records` of
    /// the snapshot or of the commit a compaction followed.
    ///
    /// Returns `Ok(None)` when the table does not exist.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached, the metadata no longer holds
    /// the snapshot (expired), its summary records no row count, or it carries equality deletes.
    pub async fn load_snapshot_record_count(
        &self,
        table_name: lakehouse_domain::TableName,
        snapshot_id: i64,
    ) -> Result<Option<u64>, LakehouseError> {
        let Some(payload) = self.load_table_response(table_name).await? else {
            return Ok(None);
        };
        Self::record_count_at(table_name, &payload.metadata, snapshot_id).map(Some)
    }

    /// [`Self::load_snapshot_record_count`] of `snapshot_id` in loaded `metadata`.
    fn record_count_at(
        table_name: lakehouse_domain::TableName,
        metadata: &IcebergTableMetadata,
        snapshot_id: i64,
    ) -> Result<u64, LakehouseError> {
        let snapshot = metadata
            .snapshots
            .iter()
            .find(|snapshot| snapshot.snapshot_id == snapshot_id)
            .ok_or_else(|| {
                LakehouseError::Upstream(format!(
                    "{table_name} metadata no longer holds snapshot {snapshot_id}"
                ))
            })?;
        let read = |key: &str| match snapshot.summary.get(key) {
            Some(serde_json::Value::String(value)) => value.parse::<u64>().ok(),
            Some(serde_json::Value::Number(value)) => value.as_u64(),
            _ => None,
        };
        // A table of appended row versions holds every version of a key; its rows are the current
        // ones, which its producer records on each commit. A compaction after it
        // (`replace`) records none and changes no row, so the commit it follows is read.
        for commit in lineage(metadata, Some(snapshot_id)) {
            if let Some(current) = commit.summary.get(CURRENT_RECORDS_KEY) {
                let text = match current {
                    serde_json::Value::String(value) => value.clone(),
                    other => other.to_string(),
                };
                return text.parse::<u64>().map_err(|_| {
                    LakehouseError::Upstream(format!(
                        "{table_name} snapshot {} records {CURRENT_RECORDS_KEY} {text:?}, not a count",
                        commit.snapshot_id
                    ))
                });
            }
            if commit
                .summary
                .get("operation")
                .and_then(serde_json::Value::as_str)
                != Some(COMPACTION_OPERATION)
            {
                break;
            }
        }
        if read("total-equality-deletes").unwrap_or(0) > 0 {
            return Err(LakehouseError::Upstream(format!(
                "{table_name} snapshot {snapshot_id} carries equality deletes; only position deletes are read"
            )));
        }
        let dangling = dangling_position_deletes(metadata, snapshot_id)
            .map_err(|reason| LakehouseError::Upstream(format!("{table_name}: {reason}")))?;
        let count = read("total-records").and_then(|records| {
            records
                .checked_sub(read("total-position-deletes").unwrap_or(0))?
                .checked_add(dangling)
        });
        count.ok_or_else(|| {
            LakehouseError::Upstream(format!(
                "{table_name} snapshot {snapshot_id} records no total-records in its summary"
            ))
        })
    }

    /// The snapshots readers of `main` have seen, newest first: `main`'s head and its ancestors
    /// the metadata still holds, each with its commit time and its writer's summary (Iceberg's
    /// `added-records`, `total-records`, `operation` and the properties our jobs commit, such as
    /// `foundation.source-iceberg-snapshots`). A snapshot staged on another branch is not among
    /// them until it is published. When none of them moves a pin, the snapshot [`ROWS_TAG`] keeps and
    /// its ancestors follow: only commits that move none expired between.
    ///
    /// Returns `Ok(None)` when the table does not exist.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached.
    pub async fn load_main_snapshot_history(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<Vec<IcebergSnapshotSummary>>, LakehouseError> {
        Ok(self
            .load_table_response(table_name)
            .await?
            .map(|payload| main_history(&payload.metadata)))
    }

    /// `snapshot` and its ancestors the metadata still holds, newest first, wherever `main` stands now: what was built
    /// from a snapshot asks this, as a rebuild of the table gives `main` a past of its own ([`REBUILD_MARK`]). Empty when
    /// the metadata no longer holds the snapshot.
    ///
    /// Returns `Ok(None)` when the table does not exist.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached.
    pub async fn load_snapshot_history(
        &self,
        table_name: lakehouse_domain::TableName,
        snapshot: i64,
    ) -> Result<Option<Vec<IcebergSnapshotSummary>>, LakehouseError> {
        Ok(self
            .load_table_response(table_name)
            .await?
            .map(|payload| summaries(&payload.metadata, Some(snapshot))))
    }

    /// The snapshot a reader pins `table_name` to as an input.
    ///
    /// [`data_head`] of its `main` lineage. `Ok(None)` when the table does not exist,
    /// `Ok(Some(None))` when it holds no snapshot or no row.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached, and
    /// [`LakehouseError::InputRebuilding`] while a rebuild of the table another run writes is not
    /// published: `main` still holds the rows the rebuild replaces.
    pub async fn load_input_pin(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<Option<i64>>, LakehouseError> {
        let Some(payload) = self.load_table_response(table_name).await? else {
            return Ok(None);
        };
        let metadata = &payload.metadata;
        if self.rebuilds.branch_of(table_name.as_str()).is_none() {
            if let Some(branch) = rebuild::started(metadata) {
                return Err(LakehouseError::InputRebuilding {
                    table: table_name.to_string(),
                    branch: branch.to_owned(),
                });
            }
        }
        Ok(Some(
            data_head(&main_history(metadata)).map(|snapshot| snapshot.snapshot_id),
        ))
    }

    /// The snapshot of `parent`'s current table that holds `parent`'s current rows at
    /// its snapshot `pin`: the one the current table's last follow left
    /// ([`lakehouse_domain::CURRENT_SNAPSHOT_PROPERTY`]), when the parent snapshot that follow stood
    /// at ([`lakehouse_domain::CURRENT_OF_PROPERTY`]) holds `pin`'s rows ([`same_rows`]).
    ///
    /// `Ok(None)` when `parent` keeps no current table, or it was never built, stands at other rows
    /// or does not exist: the reader reads `parent`'s rule over its history at `pin`.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached.
    pub async fn load_current_pin(
        &self,
        parent: &LakehouseTableContract,
        pin: i64,
    ) -> Result<Option<i64>, LakehouseError> {
        let Some(current) = parent.current_table() else {
            return Ok(None);
        };
        let Some(payload) = self.load_table_response(current.table_name).await? else {
            return Ok(None);
        };
        let property = |key: &str| {
            payload
                .metadata
                .properties
                .get(key)
                .and_then(|value| value.parse::<i64>().ok())
        };
        let (Some(stands_at), Some(snapshot)) = (
            property(lakehouse_domain::CURRENT_OF_PROPERTY),
            property(lakehouse_domain::CURRENT_SNAPSHOT_PROPERTY),
        ) else {
            return Ok(None);
        };
        if !payload
            .metadata
            .snapshots
            .iter()
            .any(|held| held.snapshot_id == snapshot)
        {
            return Ok(None);
        }
        let Some(history) = self.load_main_snapshot_history(parent.table_name).await? else {
            return Ok(None);
        };
        Ok(same_rows(&history, pin, stands_at).then_some(snapshot))
    }

    /// The table's UUID, its `main` head and every snapshot its metadata holds with its parent and
    /// summary.
    ///
    /// Returns `Ok(None)` when the table does not exist.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached or the response omits the
    /// table UUID.
    pub async fn load_snapshot_registry(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<IcebergSnapshotRegistry>, LakehouseError> {
        self.load_table_response(table_name)
            .await?
            .map(|payload| {
                let table_uuid = payload.metadata.table_uuid.ok_or_else(|| {
                    LakehouseError::Upstream(
                        "Iceberg REST load table response omitted table UUID".into(),
                    )
                })?;
                let head = main_head(&payload.metadata);
                let snapshots = payload
                    .metadata
                    .snapshots
                    .iter()
                    .map(|snapshot| IcebergRegisteredSnapshot {
                        snapshot_id: snapshot.snapshot_id,
                        parent_snapshot_id: snapshot.parent_snapshot_id,
                        summary: snapshot
                            .summary
                            .iter()
                            .map(|(key, value)| {
                                let text = match value {
                                    serde_json::Value::String(text) => text.clone(),
                                    other => other.to_string(),
                                };
                                (key.clone(), text)
                            })
                            .collect(),
                    })
                    .collect();
                Ok(IcebergSnapshotRegistry {
                    table_uuid,
                    head,
                    snapshots,
                })
            })
            .transpose()
    }

    /// The table's named references (`main` and every branch and tag) and the snapshots its
    /// metadata still holds.
    ///
    /// Returns `Ok(None)` when the table does not exist.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached.
    pub async fn load_snapshot_refs(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<IcebergSnapshotRefs>, LakehouseError> {
        Ok(self
            .load_table_response(table_name)
            .await?
            .map(|payload| IcebergSnapshotRefs {
                table_name: table_name.to_string(),
                snapshot_ids: payload
                    .metadata
                    .snapshots
                    .iter()
                    .map(|snapshot| snapshot.snapshot_id)
                    .collect(),
                refs: payload
                    .metadata
                    .refs
                    .into_iter()
                    .map(|(name, reference)| {
                        (
                            name,
                            IcebergSnapshotRef {
                                snapshot_id: reference.snapshot_id,
                                kind: reference.kind,
                            },
                        )
                    })
                    .collect(),
            }))
    }

    /// Every load identity the `main` branch records as appended: the
    /// `foundation.ingest-batch-objects` summary property `append_batch_once`
    /// (`scripts/lakehouse/jobs/lakehouse_ingest.py`) commits with the rows, read from the
    /// snapshots in `main`'s lineage exactly as that function reads them, so a caller can ask
    /// "is this load in the table readers see?" without starting Spark.
    ///
    /// A load staged on another branch is not in it until that branch is published. Returns
    /// `Ok(None)` when the table does not exist. An expired snapshot's identities are read from
    /// the table's durable copy (`foundation.ingest-batch-objects.<id>` properties the
    /// maintenance job writes before it expires anything), as the Spark reader reads them.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached.
    pub async fn load_ingested_batch_objects(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<std::collections::BTreeSet<String>>, LakehouseError> {
        Ok(self.load_table_response(table_name).await?.map(|payload| {
            let metadata = &payload.metadata;
            ingested_batch_objects(
                lineage(metadata, main_head(metadata)).map(|snapshot| &snapshot.summary),
                &metadata.properties,
            )
        }))
    }

    /// What orders a table's loads (`lakehouse_ingest.read_ingested_objects` and the snapshots
    /// `unit_official_price.batch_commit_order` reads): every load identity `main` records with the
    /// snapshot that appended it (its lineage's summaries, oldest first, then the durable copy), `main`'s
    /// head, and every snapshot the metadata holds with its parent and commit instant.
    ///
    /// Returns `Ok(None)` when the table does not exist.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached or a durable copy's property does
    /// not name a snapshot.
    pub async fn load_ingest_commit_log(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<IngestCommitLog>, LakehouseError> {
        let Some(payload) = self.load_table_response(table_name).await? else {
            return Ok(None);
        };
        let metadata = &payload.metadata;
        let head = main_head(metadata);
        let on_main: std::collections::BTreeSet<i64> = lineage(metadata, head)
            .map(|snapshot| snapshot.snapshot_id)
            .collect();
        let mut ingested = BTreeMap::new();
        for snapshot in metadata
            .snapshots
            .iter()
            .filter(|snapshot| on_main.contains(&snapshot.snapshot_id))
        {
            let recorded = snapshot
                .summary
                .get(INGEST_BATCH_OBJECTS_KEY)
                .and_then(serde_json::Value::as_str)
                .unwrap_or_default();
            for name in recorded
                .split(INGEST_OBJECT_SEPARATOR)
                .filter(|name| !name.is_empty())
            {
                ingested
                    .entry(name.to_owned())
                    .or_insert(snapshot.snapshot_id);
            }
        }
        for (key, recorded) in &metadata.properties {
            let Some(snapshot) = key.strip_prefix(INGEST_OBJECTS_PROPERTY_PREFIX) else {
                continue;
            };
            // A copy named by its batch token: a live one is read from the summaries.
            if snapshot.len() == 64 && snapshot.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                continue;
            }
            let snapshot: i64 = snapshot.parse().map_err(|_| {
                LakehouseError::Upstream(format!(
                    "{table_name} property {key} does not name a snapshot"
                ))
            })?;
            for name in recorded
                .split(INGEST_OBJECT_SEPARATOR)
                .filter(|name| !name.is_empty())
            {
                ingested.entry(name.to_owned()).or_insert(snapshot);
            }
        }
        let snapshots = metadata
            .snapshots
            .iter()
            .map(|snapshot| {
                (
                    snapshot.snapshot_id,
                    (
                        snapshot.parent_snapshot_id,
                        snapshot.timestamp_ms.unwrap_or_default(),
                    ),
                )
            })
            .collect();
        Ok(Some(IngestCommitLog {
            head,
            snapshots,
            ingested,
        }))
    }

    /// Every edition `main` records as loaded: the `foundation.edition` of the commits in its
    /// lineage and the table's durable copy of them (`foundation.edition.<edition>` properties),
    /// as `lakehouse_ingest.read_editions` reads them. A release older than one of these is
    /// refused. Returns `Ok(None)` when the table does not exist.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached.
    pub async fn load_recorded_editions(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<std::collections::BTreeSet<String>>, LakehouseError> {
        Ok(self.load_table_response(table_name).await?.map(|payload| {
            let metadata = &payload.metadata;
            lineage(metadata, main_head(metadata))
                .filter_map(|snapshot| snapshot.summary.get(EDITION_KEY)?.as_str())
                .chain(
                    metadata
                        .properties
                        .keys()
                        .filter_map(|key| key.strip_prefix(EDITION_PROPERTY_PREFIX)),
                )
                .filter(|edition| !edition.is_empty())
                .map(str::to_owned)
                .collect()
        }))
    }

    /// The table as this run sees it: as stored, but for a table whose declared rebuild or candidate
    /// this run writes, whose branch is its `main` (`rebuild.rs`, `candidate.rs`).
    async fn load_table_response(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<LoadTableResponse>, LakehouseError> {
        let mut loaded = self.load_table_as_stored(table_name).await?;
        if let Some(payload) = &mut loaded {
            let metadata = &mut payload.metadata;
            let candidate = self.candidate_of(table_name.as_str(), |branch| {
                branch_head(metadata, branch).is_some()
            });
            if let Some(branch) = candidate {
                candidate::view_candidate(metadata, branch);
            } else if let Some(branch) = self.rebuilds.branch_of(table_name.as_str()) {
                rebuild::view_branch(metadata, branch);
            }
        }
        Ok(loaded)
    }

    /// The table as the catalog holds it.
    async fn load_table_as_stored(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<LoadTableResponse>, LakehouseError> {
        self.allowed.check(table_name.as_str())?;
        if let Some(source) = &self.source {
            return table_source::load_from(source.as_ref(), table_name).await;
        }
        self.ask_for_table(table_name).await
    }

    /// Where the catalog says `table_name`'s metadata file is; `None` when it holds no such table.
    ///
    /// For a catalog whose answer holds other metadata than that file does (AWS Glue's): its reader opens the file.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the run may not read the table or the catalog cannot be reached.
    pub async fn load_metadata_location(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<String>, LakehouseError> {
        self.allowed.check(table_name.as_str())?;
        let answer = self.ask_for_table::<TableAt>(table_name).await?;
        Ok(answer.map(|table| table.metadata_location))
    }

    /// The catalog's own answer to a load of `table_name`, as much of it as `T` reads.
    async fn ask_for_table<T: serde::de::DeserializeOwned>(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<T>, LakehouseError> {
        let catalog_prefix = self.catalog_prefix().await?;
        let url = self.load_table_url(&catalog_prefix, table_name)?;
        execute_retryable(&self.resilience_ctx(), || self.ask_for_table_once(&url))
            .await
            .map_err(crate::outbound_http_error::into_lakehouse_error)
    }

    async fn ask_for_table_once<T: serde::de::DeserializeOwned>(
        &self,
        url: &reqwest::Url,
    ) -> Result<Option<T>, AttemptError> {
        let request = self.attempt_headers(self.client.get(url.clone())).await?;
        let response = request
            .send()
            .await
            .map_err(|error| AttemptError::Retryable {
                message: redact_transport_error(&error),
                retry_after: None,
            })?;

        let status = response.status();
        // A missing table is a successful outcome, never a retryable failure.
        if status == StatusCode::NOT_FOUND {
            return Ok(None);
        }

        if !status.is_success() {
            return Err(match classify_response(status, response.headers()) {
                RetryDecision::Retryable { retry_after } => AttemptError::Retryable {
                    message: format!("HTTP {status}"),
                    retry_after,
                },
                // Lakekeeper's answer when R2 did not give the table's short-lived credential.
                RetryDecision::NotRetryable if status == StatusCode::PRECONDITION_FAILED => {
                    AttemptError::Retryable {
                        message: format!("HTTP {status}"),
                        retry_after: None,
                    }
                }
                RetryDecision::NotRetryable => {
                    AttemptError::Fatal(outbound_http_infrastructure::OutboundHttpError::new(
                        format!("Iceberg REST load table failed with status {status}"),
                    ))
                }
            });
        }

        // Body transport reads are transient-class (retryable); only the decode is fatal.
        let raw_payload = response
            .bytes()
            .await
            .map_err(|error| AttemptError::Retryable {
                message: format!(
                    "response body read failed: {}",
                    redact_transport_error(&error)
                ),
                retry_after: None,
            })?;
        let payload = serde_json::from_slice(&raw_payload).map_err(|error| {
            outbound_http_infrastructure::OutboundHttpError::new(error.to_string())
        })?;
        Ok(Some(payload))
    }
}

#[async_trait]
impl LakehouseCatalog for IcebergRestCatalog {
    async fn ensure_table(
        &self,
        contract: &'static LakehouseTableContract,
    ) -> Result<LakehouseTableSnapshot, LakehouseError> {
        self.load_table(contract.table_name).await?.ok_or_else(|| {
            LakehouseError::Upstream(format!(
                "lakehouse table not found: {}",
                contract.table_name
            ))
        })
    }

    async fn get_current_snapshot(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<LakehouseTableSnapshot>, LakehouseError> {
        self.load_table(table_name).await
    }

    async fn get_table_metadata(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<LakehouseTableMetadata>, LakehouseError> {
        self.load_table_metadata(table_name).await
    }
}

#[derive(Debug, Deserialize)]
struct CatalogConfigResponse {
    #[serde(default)]
    overrides: BTreeMap<String, String>,
    #[serde(default)]
    defaults: BTreeMap<String, String>,
}

impl CatalogConfigResponse {
    fn prefix(&self) -> Option<&str> {
        self.overrides
            .get("prefix")
            .or_else(|| self.defaults.get("prefix"))
            .map(String::as_str)
            .map(str::trim)
            .filter(|value| !value.is_empty())
    }
}

/// A table as an answer to its load or its commit names it: the file its metadata is in.
#[derive(Debug, Deserialize)]
struct TableAt {
    #[serde(rename = "metadata-location")]
    metadata_location: String,
}

#[derive(Debug, Deserialize)]
struct LoadTableResponse {
    #[serde(rename = "metadata-location")]
    metadata_location: String,
    metadata: IcebergTableMetadata,
}

impl LoadTableResponse {
    fn current_snapshot_id(&self) -> Option<String> {
        match &self.metadata.current_snapshot_id {
            serde_json::Value::Number(value) => Some(value.to_string()),
            serde_json::Value::String(value) if !value.is_empty() => Some(value.clone()),
            _ => None,
        }
    }

    fn current_snapshot_id_i64(&self) -> Option<i64> {
        match &self.metadata.current_snapshot_id {
            serde_json::Value::Number(value) => value.as_i64(),
            serde_json::Value::String(value) => value.parse().ok(),
            _ => None,
        }
    }
}

#[derive(Debug, Deserialize)]
struct IcebergTableMetadata {
    #[serde(rename = "table-uuid")]
    table_uuid: Option<uuid::Uuid>,
    /// Absent on a table created and never written, as the R2 catalog serves it.
    #[serde(rename = "current-snapshot-id", default)]
    current_snapshot_id: serde_json::Value,
    #[serde(default)]
    snapshots: Vec<IcebergSnapshotMetadata>,
    #[serde(default)]
    refs: BTreeMap<String, IcebergRefMetadata>,
    #[serde(default)]
    properties: BTreeMap<String, String>,
}

#[derive(Debug, Deserialize)]
struct IcebergRefMetadata {
    #[serde(rename = "snapshot-id")]
    snapshot_id: i64,
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Debug, Deserialize)]
struct IcebergSnapshotMetadata {
    #[serde(rename = "snapshot-id")]
    snapshot_id: i64,
    /// The snapshot this one was committed on; absent for a table's first snapshot.
    #[serde(rename = "parent-snapshot-id", default)]
    parent_snapshot_id: Option<i64>,
    #[serde(rename = "timestamp-ms", default)]
    timestamp_ms: Option<i64>,
    #[serde(rename = "manifest-list", default)]
    manifest_list: Option<String>,
    /// The writer's snapshot summary; Iceberg writers record `total-records` in it.
    #[serde(default)]
    summary: BTreeMap<String, serde_json::Value>,
}

/// The summary property `append_batch_once` commits with each append, and the separator between
/// the identities it names (`lakehouse_ingest.py`: `INGEST_BATCH_OBJECTS_KEY`,
/// `OBJECT_NAME_SEPARATOR`).
const INGEST_BATCH_OBJECTS_KEY: &str = "foundation.ingest-batch-objects";
const INGEST_OBJECT_SEPARATOR: char = ',';
/// The table-property prefix of the record's durable copy, one property per ingest commit
/// (`lakehouse_ingest.py`: `INGEST_OBJECTS_PROPERTY_PREFIX`).
const INGEST_OBJECTS_PROPERTY_PREFIX: &str = "foundation.ingest-batch-objects.";

fn ingested_batch_objects<'a>(
    summaries: impl Iterator<Item = &'a BTreeMap<String, serde_json::Value>>,
    properties: &'a BTreeMap<String, String>,
) -> std::collections::BTreeSet<String> {
    let durable = properties
        .iter()
        .filter(|(key, _)| key.starts_with(INGEST_OBJECTS_PROPERTY_PREFIX))
        .map(|(_, recorded)| recorded.as_str());
    summaries
        .filter_map(|summary| summary.get(INGEST_BATCH_OBJECTS_KEY)?.as_str())
        .chain(durable)
        .flat_map(|recorded| recorded.split(INGEST_OBJECT_SEPARATOR))
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
        .collect()
}

/// The summary key a versioned table's commit records its edition under, and the table-property
/// prefix of its durable copy (`lakehouse_ingest.py`: `EDITION_KEY`, `EDITION_PROPERTY_PREFIX`).
pub const EDITION_KEY: &str = "foundation.edition";
const EDITION_PROPERTY_PREFIX: &str = "foundation.edition.";

/// The editions `head`'s lineage records that the table's properties do not hold yet, each as its
/// property and the snapshot that recorded it (the newest, when several did).
fn unrecorded_editions(metadata: &IcebergTableMetadata, head: i64) -> BTreeMap<String, String> {
    let mut editions = BTreeMap::new();
    for snapshot in lineage(metadata, Some(head)) {
        let Some(edition) = snapshot
            .summary
            .get(EDITION_KEY)
            .and_then(serde_json::Value::as_str)
        else {
            continue;
        };
        let property = format!("{EDITION_PROPERTY_PREFIX}{edition}");
        if !edition.is_empty() && !metadata.properties.contains_key(&property) {
            editions
                .entry(property)
                .or_insert_with(|| snapshot.snapshot_id.to_string());
        }
    }
    editions
}

/// The manifest list of `snapshot_id` in a loaded table. `pinned`: the caller named the snapshot,
/// so its absence means it expired (the words `by-pnu-serving-bake.sh` reads).
fn manifest_list_of(
    table_name: lakehouse_domain::TableName,
    payload: LoadTableResponse,
    snapshot_id: i64,
    pinned: bool,
) -> Result<IcebergSnapshotManifestList, LakehouseError> {
    let snapshot = payload
        .metadata
        .snapshots
        .iter()
        .find(|snapshot| snapshot.snapshot_id == snapshot_id)
        .ok_or_else(|| {
            LakehouseError::Upstream(if pinned {
                format!("{table_name} metadata no longer holds snapshot {snapshot_id}")
            } else {
                format!(
                    "Iceberg REST load table response omitted metadata for current snapshot {snapshot_id}"
                )
            })
        })?;
    let manifest_list_location = snapshot
        .manifest_list
        .as_deref()
        .filter(|location| !location.is_empty())
        .ok_or_else(|| {
            LakehouseError::Upstream(format!(
                "Iceberg REST load table response omitted the manifest list of snapshot {snapshot_id}"
            ))
        })?
        .to_owned();
    let snapshot_timestamp_ms = snapshot.timestamp_ms.ok_or_else(|| {
        LakehouseError::Upstream(format!(
            "Iceberg REST load table response omitted timestamp-ms for snapshot {snapshot_id}"
        ))
    })?;
    Ok(IcebergSnapshotManifestList {
        table_name: table_name.to_string(),
        snapshot_id,
        snapshot_timestamp_ms,
        manifest_list_location,
        metadata_location: payload.metadata_location,
    })
}

/// The snapshot `main` names: its reference, or the current snapshot of metadata that carries no
/// references (a table written before references existed). `None` for a table with no snapshot.
fn main_head(metadata: &IcebergTableMetadata) -> Option<i64> {
    metadata
        .refs
        .get("main")
        .map(|main| main.snapshot_id)
        .or_else(|| match &metadata.current_snapshot_id {
            serde_json::Value::Number(value) => value.as_i64(),
            serde_json::Value::String(value) => value.parse().ok(),
            _ => None,
        })
        // How a catalog may write that a table has none.
        .filter(|head| *head != -1)
}

/// The snapshot branch `branch` names, if `branch` is a branch.
fn branch_head(metadata: &IcebergTableMetadata, branch: &str) -> Option<i64> {
    metadata
        .refs
        .get(branch)
        .filter(|reference| reference.kind == "branch")
        .map(|reference| reference.snapshot_id)
}

fn summary_number(snapshot: &IcebergSnapshotMetadata, key: &str) -> u64 {
    match snapshot.summary.get(key) {
        Some(serde_json::Value::String(value)) => value.parse::<u64>().unwrap_or(0),
        Some(serde_json::Value::Number(value)) => value.as_u64().unwrap_or(0),
        _ => 0,
    }
}

/// How many of `snapshot_id`'s `total-position-deletes` point at no live data file.
///
/// A `replace` commit (a compaction: `rewrite_data_files`, `rewrite_position_delete_files`) keeps
/// the table's live rows by Iceberg's definition. The data records it drops are rows a position
/// delete had deleted; when the delete file stays, that delete is dangling, and the deletes it
/// removes were dangling. So each `replace` adds `deleted-records - added-records` and takes away
/// `removed-position-deletes - added-position-deletes`. Counted forward from the newest ancestor
/// whose `total-position-deletes` is 0 (none dangle there), or from the oldest the metadata holds.
///
/// # Errors
/// A commit other than `replace` that removes deletes while some dangle: it cannot tell which.
fn dangling_position_deletes(
    metadata: &IcebergTableMetadata,
    snapshot_id: i64,
) -> Result<u64, String> {
    let mut chain: Vec<&IcebergSnapshotMetadata> = Vec::new();
    for snapshot in lineage(metadata, Some(snapshot_id)) {
        if summary_number(snapshot, "total-position-deletes") == 0 {
            break;
        }
        chain.push(snapshot);
    }
    let mut dangling = 0_u64;
    for snapshot in chain.into_iter().rev() {
        let operation = snapshot
            .summary
            .get("operation")
            .and_then(serde_json::Value::as_str);
        let removed = summary_number(snapshot, "removed-position-deletes");
        if operation == Some(COMPACTION_OPERATION) {
            let dropped = summary_number(snapshot, "deleted-records")
                .saturating_sub(summary_number(snapshot, "added-records"));
            let folded = removed.saturating_sub(summary_number(snapshot, "added-position-deletes"));
            dangling = (dangling + dropped).checked_sub(folded).ok_or_else(|| {
                format!(
                    "snapshot {} removes {folded} position deletes, more than the {} dangling ones",
                    snapshot.snapshot_id,
                    dangling + dropped
                )
            })?;
        } else if dangling > 0 && removed > 0 {
            return Err(format!(
                "snapshot {} removes {removed} position deletes while {dangling} dangle; its row count                  cannot be read from the metadata until a compaction folds the deletes",
                snapshot.snapshot_id
            ));
        }
    }
    Ok(dangling)
}

/// The snapshots from `head` back through each snapshot's parent, as far as the metadata still
/// holds them (expiry removes the oldest), and no further than a rebuild's first commit
/// ([`REBUILD_MARK`]): the rebuilt table's past starts there. Bounded by the snapshot count, so a
/// cycle in damaged metadata cannot loop.
fn lineage(
    metadata: &IcebergTableMetadata,
    head: Option<i64>,
) -> impl Iterator<Item = &IcebergSnapshotMetadata> {
    let by_id: BTreeMap<i64, &IcebergSnapshotMetadata> = metadata
        .snapshots
        .iter()
        .map(|snapshot| (snapshot.snapshot_id, snapshot))
        .collect();
    let mut next = head;
    std::iter::from_fn(move || {
        let snapshot = by_id.get(&next?).copied()?;
        next = if snapshot.summary.contains_key(REBUILD_MARK) {
            None
        } else {
            snapshot.parent_snapshot_id
        };
        Some(snapshot)
    })
    .take(metadata.snapshots.len())
}

/// [`lineage`] as readers take it: each snapshot with its summary's values as text.
fn summaries(metadata: &IcebergTableMetadata, head: Option<i64>) -> Vec<IcebergSnapshotSummary> {
    lineage(metadata, head)
        .map(|snapshot| IcebergSnapshotSummary {
            snapshot_id: snapshot.snapshot_id,
            timestamp_ms: snapshot.timestamp_ms,
            summary: snapshot
                .summary
                .iter()
                .map(|(key, value)| {
                    let text = match value {
                        serde_json::Value::String(text) => text.clone(),
                        other => other.to_string(),
                    };
                    (key.clone(), text)
                })
                .collect(),
        })
        .collect()
}

/// The path segments of a catalog's prefix. AWS Glue's is two of them (`catalogs/<account>`): pushed whole, its
/// slash would be escaped and name no catalog.
fn prefix_segments(prefix: &str) -> impl Iterator<Item = &str> {
    prefix.split('/').filter(|segment| !segment.is_empty())
}

fn parse_table_name(table_name: &str) -> Result<(Vec<&str>, &str), LakehouseError> {
    let mut parts = table_name.split('.').collect::<Vec<_>>();
    let table = parts
        .pop()
        .ok_or_else(|| LakehouseError::Upstream("lakehouse table name is empty".into()))?;

    if table.is_empty() || parts.is_empty() || parts.iter().any(|part| part.is_empty()) {
        return Err(LakehouseError::Upstream(format!(
            "invalid lakehouse table name: {table_name}"
        )));
    }

    Ok((parts, table))
}
