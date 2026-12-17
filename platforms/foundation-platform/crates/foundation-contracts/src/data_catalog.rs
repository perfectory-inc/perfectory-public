//! Wire contract of the staff data catalog (root ADR-0117, ADR-0119).
//!
//! Staff read the data catalog through Foundation; the catalog's own store (`DataHub`) is behind
//! this API and never reached by a browser. The staff console (Dawneer) uses these types by path.

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// What kind of thing a catalog entity is.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DataCatalogEntityKind {
    /// A table, file set or other body of data.
    Dataset,
    /// A job that reads datasets and writes others.
    Job,
}

/// One entity as a list, a search result or a graph node shows it.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct DataCatalogEntity {
    /// The catalog's identifier; pass it back unchanged to read the entity or its neighbours.
    pub urn: String,
    /// Dataset or job.
    pub kind: DataCatalogEntityKind,
    /// The name people know it by.
    pub name: String,
    /// The system it lives in, when the catalog records one.
    pub platform: Option<String>,
    /// What it is, in the words its owner wrote.
    pub description: Option<String>,
}

/// One page of search results.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct DataCatalogSearchPage {
    /// Entities the query matches in total, not just on this page.
    pub total: u32,
    /// Zero-based offset of the first result on this page.
    pub start: u32,
    /// Results on this page, best match first.
    pub results: Vec<DataCatalogEntity>,
}

/// One column of a dataset.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct DataCatalogField {
    /// Column path.
    pub path: String,
    /// Type as the catalog records it.
    pub native_type: Option<String>,
    /// What the column holds.
    pub description: Option<String>,
}

/// An entity and the entities one step before and after it.
///
/// A dataset's neighbours are the jobs that write and read it; a job's neighbours are the datasets
/// it reads and writes. A screen walks the graph by asking for a neighbour's neighbours.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct DataCatalogNeighbourhood {
    /// The entity asked about.
    pub entity: DataCatalogEntity,
    /// Its columns, for a dataset whose schema the catalog holds.
    pub fields: Vec<DataCatalogField>,
    /// What it comes from.
    pub upstream: Vec<DataCatalogEntity>,
    /// What comes from it.
    pub downstream: Vec<DataCatalogEntity>,
}

/// One lane of the AWS code location (root ADR-0623), as `orchestration/jobs.v1.json` `aws_jobs` declares it.
///
/// Its runs and their state are Dagster's (its own screen), never a list of this API's.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct AwsLane {
    /// The lane's id; its Dagster job is `<lane_id>_job`.
    pub lane_id: String,
    /// What it does.
    pub description: String,
    /// The pipeline-graph edges it carries out.
    pub pipeline_graph_edges: Vec<String>,
}

/// Every declared lane, in the list's order.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct AwsLanes {
    /// The lanes.
    pub lanes: Vec<AwsLane>,
}

/// A request to run one lane once now (root ADR-0282 2026-12-11 addendum).
///
/// The ledger row is the request, which the AWS code location's sensor `operator_run_now` starts once, if it is not
/// past its expiry.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct RunNowRequest {
    /// Why, in one line of 1 to 300 characters; kept in the append-only ledger.
    pub reason: String,
}

/// The ledger's record of a run-now request.
#[derive(Clone, Debug, Serialize, Deserialize, ToSchema)]
pub struct RunNowRecorded {
    /// The request's id: the run's `foundation/operator_request` tag.
    pub id: String,
    /// The lane asked to run.
    pub lane_id: String,
    /// The staff member who asked.
    pub actor: String,
    /// When it was asked.
    pub requested_at: DateTime<Utc>,
    /// When the request stops being started.
    pub expires_at: DateTime<Utc>,
}

/// One change in the audit chain (root ADR-0569 §2). Names and mail are not here: the console adds
/// them from the identity API when it shows a row.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AuditEventView {
    /// Its place in the record's order; a rolled-back write leaves a gap.
    pub seq: i64,
    /// The event's id.
    pub event_id: String,
    /// When it happened.
    pub occurred_at: DateTime<Utc>,
    /// When the chain took it; later than `occurred_at` for an imported event.
    pub recorded_at: DateTime<Utc>,
    /// Where it came from: `dawneer`, `audit`, `github`, `merge_queue`, `deploy`, `host_command`,
    /// `repo_settings` or `identity`.
    pub source: String,
    /// The one action's id inside its source.
    pub source_event_id: String,
    /// `area.verb`, e.g. `operator_action.run_now`.
    pub action: String,
    /// `create`, `modify`, `remove`, `execute` or `access`.
    pub operation: String,
    /// `staff`, `service`, `system` or `unlinked`.
    pub actor_kind: String,
    /// The staff account that acted, for a staff actor.
    pub actor_staff_id: Option<String>,
    /// The staff account's Zitadel subject, when the source knew it.
    pub actor_subject: Option<String>,
    /// The source's own immutable id of the actor: `github:<id>` or `unix:<uid>@<host>`.
    pub actor_external: Option<String>,
    /// Whether the source verified the actor.
    pub actor_verified: bool,
    /// Who ran it on the actor's behalf, e.g. `github-app:<id>`.
    pub on_behalf_of: Option<String>,
    /// What it changed: its kind, e.g. `job`, `lane`, `pull_request`, `commit`.
    pub object_type: String,
    /// What it changed: its id.
    pub object_id: String,
    /// The changed keys before.
    #[schema(value_type = Option<Object>)]
    pub before: Option<serde_json::Value>,
    /// The changed keys after, or an execution's arguments.
    #[schema(value_type = Option<Object>)]
    pub after: Option<serde_json::Value>,
    /// Why, as the person wrote it.
    pub reason: Option<String>,
    /// How it was applied: `pull_request`, `approval`, `host_command`, `deploy` or `api`.
    pub applied_via_kind: Option<String>,
    /// That way's number or id.
    pub applied_via_ref: Option<String>,
    /// `requested`, `succeeded`, `failed`, `refused` or `expired`.
    pub result: String,
    /// Why it failed or was refused.
    pub error: Option<String>,
    /// The id every event of one change shares.
    pub change_id: Option<String>,
    /// The transaction that wrote it (`xid8`): the digest whose snapshot first sees it covers it.
    pub txid: String,
}

/// One page of the audit chain, newest first.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct AuditEventPage {
    /// Newest first, by `seq`.
    pub events: Vec<AuditEventView>,
    /// The `before_seq` of the next page; absent on the last.
    pub next_before_seq: Option<i64>,
}

/// Where one importer has read its source to (root ADR-0569 §6).
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AuditImportSource {
    /// The source.
    pub source: String,
    /// The cursor, as the importer wrote it.
    pub cursor: String,
    /// `running`, `waiting_for_credential` or `gap`.
    pub state: String,
    /// When it last moved.
    pub advanced_at: DateTime<Utc>,
}

/// One digest of the record and its public witness (root ADR-0584 §2): it covers the rows written
/// by transactions its `to_snapshot` sees and its `from_snapshot` did not.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AuditDigestView {
    /// Its number; one more than the digest before.
    pub digest_no: i64,
    /// The digest before's snapshot (`pg_snapshot`); absent for the first.
    pub from_snapshot: Option<String>,
    /// The snapshot it was made in.
    pub to_snapshot: String,
    /// How many rows it covers.
    pub row_count: i64,
    /// The SHA-256 of those rows in `seq` order, lowercase hex.
    pub rows_sha256: String,
    /// The digest before's `digest_sha256`; absent for the first.
    pub previous_digest_sha256: Option<String>,
    /// The digest's SHA-256, lowercase hex: what the public log holds.
    pub digest_sha256: String,
    /// Its entry in the public Rekor log, once witnessed.
    pub rekor_log_index: Option<i64>,
    /// When it was made.
    pub made_at: DateTime<Utc>,
}

/// Each importer's cursor and the newest digest.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, ToSchema)]
pub struct AuditImportStatusPage {
    /// One per source an importer has written, by source.
    pub sources: Vec<AuditImportSource>,
    /// The newest digest; absent before the first.
    pub latest_digest: Option<AuditDigestView>,
}
