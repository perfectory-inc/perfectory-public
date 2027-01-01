//! Wire contract of the staff data catalog.
//!
//! Staff read the data catalog through Foundation, which answers from the pipeline graph and the
//! table contracts; a browser reaches neither. The staff console (Dawneer) uses these types by path.

use std::collections::BTreeMap;

use chrono::{DateTime, NaiveDate, Utc};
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
    /// The column's type, as the table's contract names it.
    pub native_type: String,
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

/// One lane of the AWS code location, as `orchestration/jobs.v1.json` `aws_jobs` declares it.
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

/// Every dataset of the pipeline graph and what feeds it: what a screen draws, none of the registry's own notes.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct PipelineGraph {
    /// The datasets, the services and what they are kept in.
    pub nodes: Vec<PipelineGraphNode>,
    /// Which feeds which.
    pub edges: Vec<PipelineGraphEdge>,
}

/// A dataset, a service or a source.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct PipelineGraphNode {
    /// Its id, which the edges name.
    pub id: String,
    /// `source_group`, `silver_table`, `reference_table`, `gold_table`, `serving_surface` or `serving_group`.
    #[serde(rename = "type")]
    pub node_type: String,
    /// The name people know it by.
    pub title: String,
    /// What it is.
    pub description: String,
    /// `implemented`, `planned`, `waiting` or another of the registry's words.
    pub status: String,
    /// A table's own name in the lakehouse.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub table_name: Option<String>,
    /// What kind of service it is (`tiles`, `r2_baked_documents`, …).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_kind: Option<String>,
}

/// One dataset made from another.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct PipelineGraphEdge {
    /// Its id, which the lanes name.
    pub id: String,
    /// The node it is made from.
    pub from: String,
    /// The node that is made.
    pub to: String,
}

/// What a source's data is like now, worst first.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DataState {
    /// Its collection or load failed past its retries, or a check of it did.
    Failed,
    /// Nothing new for longer than its release allows, or a daily check or a load of it did not run.
    Late,
    /// Stopped on purpose.
    Paused,
    /// Not judged yet, by a judge that started over.
    Unjudged,
    /// As it should be.
    Ok,
    /// Nothing collects it.
    NotCollected,
}

/// One source: what Dagster judged of it, and what the Bronze ledger holds.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct DataStatusSource {
    /// Its name; two sources may share one.
    pub name: String,
    /// How it is.
    pub state: DataState,
    /// Why, in one sentence; empty when it is as it should be.
    pub why: String,
    /// The lane the state is of; its Dagster job is `<lane>_job`.
    pub lane: Option<String>,
    /// How often its provider gives a new one.
    pub cadence: Option<String>,
    /// The screens its data reaches.
    pub screens: Vec<String>,
    /// When something new of it last came.
    pub newest_at: Option<DateTime<Utc>>,
    /// The newest day its provider says the data is of.
    pub as_of: Option<NaiveDate>,
}

/// A step past the sources' own collection and load that failed, is late or that a rollback holds.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct DataStatusStep {
    /// What it makes.
    pub name: String,
    /// How it is.
    pub state: DataState,
    /// Why, in one sentence.
    pub why: String,
    /// Its lane.
    pub lane: String,
}

/// Every source's state as Dagster's incident sensor last judged it.
#[derive(Clone, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
pub struct DataStatus {
    /// When it last judged everything; none before the first time.
    pub judged_at: Option<DateTime<Utc>>,
    /// Whether that is recent enough to say how things are now. When false, nothing here is.
    pub current: bool,
    /// Since when the automation is stopped on purpose, and until when.
    pub paused: Option<String>,
    /// The sources, by slug.
    pub sources: BTreeMap<String, DataStatusSource>,
    /// The later steps that failed, are late or that a rollback holds.
    pub steps: Vec<DataStatusStep>,
    /// The state of each pipeline-graph dataset a lane makes, by node id.
    pub datasets: BTreeMap<String, DataState>,
}

/// A request to run one lane once now.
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
    /// Who asked, by the number they sign in as.
    pub actor: String,
    /// When it was asked.
    pub requested_at: DateTime<Utc>,
    /// When the request stops being started.
    pub expires_at: DateTime<Utc>,
}

/// One change in the audit chain. Names and mail are not here: the console adds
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
    /// Where it came from: a source config/audit-events.contract.json `writers` names.
    pub source: String,
    /// The one action's id inside its source.
    pub source_event_id: String,
    /// `area.verb`, e.g. `operator_action.run_now`.
    pub action: String,
    /// One of config/audit-events.contract.json `operations`.
    pub operation: String,
    /// One of config/audit-events.contract.json `actor_kinds`.
    pub actor_kind: String,
    /// The staff account an event of before names; one of now names the person by `actor_subject`.
    pub actor_staff_id: Option<String>,
    /// Who acted: the number a staff member signs in as, or `member:<id>`.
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
    /// How it was applied: one of config/audit-events.contract.json `applied_via_kinds`.
    pub applied_via_kind: Option<String>,
    /// That way's number or id.
    pub applied_via_ref: Option<String>,
    /// One of config/audit-events.contract.json `results`.
    pub result: String,
    /// Why it failed or was refused.
    pub error: Option<String>,
    /// The id every event of one change shares.
    pub change_id: Option<String>,
    /// The request it was done in (`x-request-id`), when one asked for it.
    pub request_id: Option<String>,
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

/// Where one importer has read its source to.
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

/// One digest of the record and its public witness: it covers the rows written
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
