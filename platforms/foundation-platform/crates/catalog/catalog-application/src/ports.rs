//! Catalog application outbound ports.
//!
//! Read-only queries are separated from mutation unit-of-work operations. Mutations that change
//! canonical Catalog state must happen in a single transaction.

use crate::complex_search::{ComplexSearchQuery, ComplexSearchResult, SidoFacetEntry};
use async_trait::async_trait;
use catalog_domain::{
    BuildEvidenceDigest, CanonicalIcebergSnapshotId, CatalogError, CatalogMutationKind,
    IndustrialComplex, IndustrialComplexDevelopmentStage, IndustrialComplexKind,
    IndustrialComplexLotSalesStatus, IndustrialComplexStatus, RequestFingerprint,
    RequestFingerprintBuilder, RuntimeTileLayer, ServingGeneration, ValidatedPmtilesArtifact,
    VectorTileBuildOutcome, VectorTileRuntimeManifest,
};
use chrono::NaiveDate;
use foundation_shared_kernel::ids::{
    ComplexId, StaffId, VectorTileBuildJobId, VectorTileReleaseId,
};
use uuid::Uuid;

/// Starts an address-only publication from the currently active validated static release.
/// Revision, snapshot and the original CAS generation are read from the locked ledger rows.
#[derive(Clone, Debug)]
pub struct StartStaticReleaseReaddressCommand {
    /// Publication unit whose address is being corrected.
    pub unit_key: String,
    /// Expected active static release; retained as immutable history.
    pub input_release_id: VectorTileReleaseId,
    /// New public base, bound into the idempotency claim before copying any bytes.
    pub public_tiles_base_url: String,
    /// Caller-chosen retry identity.
    pub idempotency_key: String,
    /// Staff operator requesting this publication.
    pub operator_staff_id: StaffId,
}

impl StartStaticReleaseReaddressCommand {
    /// Digests the original release, destination and actor independently of bake requests.
    #[must_use]
    pub fn request_fingerprint(&self) -> RequestFingerprint {
        RequestFingerprintBuilder::new(CatalogMutationKind::StartStaticReleaseReaddress)
            .text(&self.unit_key)
            .displayed(&self.input_release_id)
            .text(&self.public_tiles_base_url)
            .displayed(&self.operator_staff_id)
            .finish()
    }
}

/// Starts a lakehouse bake: a new archive baked from a lakehouse snapshot of source plus admin
/// edits, replacing the active validated static release.
///
/// The build takes a new data revision over `canonical_iceberg_snapshot_id`. Without
/// `silver_source` it is bound to the same collected source as the input's revision; with it, to
/// the Silver snapshot the served Gold was read from. Everything else is read
/// from the locked ledger rows.
#[derive(Clone, Debug)]
pub struct StartLakehouseBakeCommand {
    /// Publication unit being rebaked.
    pub unit_key: String,
    /// Expected active static release; the promotion replaces it.
    pub input_release_id: VectorTileReleaseId,
    /// The lakehouse snapshot the archive is baked from; must differ from the input's unless
    /// `bake_inputs_sha256` names a recipe the input was not baked with.
    pub canonical_iceberg_snapshot_id: CanonicalIcebergSnapshotId,
    /// Caller-chosen retry identity.
    pub idempotency_key: String,
    /// Staff operator requesting this publication.
    pub operator_staff_id: StaffId,
    /// The Silver snapshot the parcels served summary names. `None` for every other unit.
    pub silver_source: Option<LakehouseBakeSilverSource>,
    /// Lowercase hex SHA-256 of the recipe that bakes the archive (images, tippecanoe version,
    /// SRID, arguments). Recorded on the release it promotes, so a recipe change
    /// rebakes the snapshot the input already serves. `None`: the recipe is not recorded.
    pub bake_inputs_sha256: Option<String>,
    /// The maxzoom the archive is cut to when it differs from the input release's; the
    /// promoted release's layer carries it. `None`: the input's.
    pub tile_max_zoom: Option<u8>,
}

/// The Silver snapshot a lakehouse bake read. The matching verdict that
/// had to pass it is shelved; build rows from before keep theirs.
#[derive(Clone, Debug)]
pub struct LakehouseBakeSilverSource {
    /// `silver.parcel_boundary` `source_snapshot_id` the served Gold was built from.
    pub source_snapshot_id: String,
}

impl StartLakehouseBakeCommand {
    /// Digests the replaced release, the baked snapshot, the Silver source and the actor,
    /// independently of other builds.
    #[must_use]
    pub fn request_fingerprint(&self) -> RequestFingerprint {
        let builder = RequestFingerprintBuilder::new(CatalogMutationKind::StartLakehouseBake)
            .text(&self.unit_key)
            .displayed(&self.input_release_id)
            .text(self.canonical_iceberg_snapshot_id.as_str())
            .displayed(&self.operator_staff_id);
        // Appended only when present, so a bake that binds no Silver snapshot keeps its fingerprint.
        let builder = match &self.silver_source {
            Some(source) => builder.text(&source.source_snapshot_id),
            None => builder,
        };
        let builder = match &self.bake_inputs_sha256 {
            Some(recipe) => builder.text(recipe),
            None => builder,
        };
        match self.tile_max_zoom {
            Some(zoom) => builder.integer(u64::from(zoom)).finish(),
            None => builder.finish(),
        }
    }
}

/// Command for recording what one static build attempt produced.
#[derive(Clone, Debug)]
pub struct RecordVectorTileBuildResultCommand {
    /// Build being reported.
    pub build_job_id: VectorTileBuildJobId,
    /// What the attempt produced. Only `validated` and `failed` are expressible; see
    /// [`VectorTileBuildOutcome`].
    pub outcome: VectorTileBuildOutcome,
    /// Staff operator that reported the result.
    pub operator_staff_id: StaffId,
}

/// Command for promoting a validated static build to the active serving source for one unit.
///
/// The layer set is absent on purpose. A static release preserves its input's data revision, both
/// for a bake from dynamic and a readdress from static; the transaction copies layers from the input
/// release, which makes "static serves different layers than dynamic" unrepresentable rather than
/// merely checked.
///
/// Release identity, object address, checksum, size, Martin URL, validation evidence, input release,
/// snapshot and layers are absent on purpose. They are facts already sealed on the validated build
/// row (or copied from its input release); accepting any of them again would let promotion disagree
/// with the bytes the publisher actually read back.
#[derive(Clone, Debug)]
pub struct PromoteTileLayerStaticCommand {
    /// Publication unit being switched to its static release.
    pub unit_key: String,
    /// Validated build whose artifacts are being promoted.
    pub build_job_id: VectorTileBuildJobId,
    /// Release the caller observed as active.
    ///
    /// Not optional. The first publication of a unit is always dynamic, so a static promotion
    /// against a unit that has never published describes a state that cannot exist.
    pub expected_active_release_id: VectorTileReleaseId,
    /// Serving generation the caller observed. Not optional, for the same reason.
    pub expected_serving_generation: ServingGeneration,
    /// Caller-chosen key that makes a retried promotion return the first outcome.
    pub idempotency_key: String,
    /// Staff operator that requested the promotion.
    pub operator_staff_id: StaffId,
}

impl PromoteTileLayerStaticCommand {
    /// Digests only the promotion decision; artifact facts belong to the build ledger.
    #[must_use]
    pub fn request_fingerprint(&self) -> RequestFingerprint {
        RequestFingerprintBuilder::new(CatalogMutationKind::PromoteTileLayerStatic)
            .text(&self.unit_key)
            .displayed(&self.build_job_id)
            .displayed(&self.expected_active_release_id)
            .integer(self.expected_serving_generation.value())
            .displayed(&self.operator_staff_id)
            .finish()
    }
}

/// Registers a publication unit whose first release is a lakehouse bake.
///
/// A unit created this way never had a dynamic `PostGIS` release: the unit row, its first data
/// revision, the validated static release and its layer, and a complete runtime manifest selecting
/// it are written in one transaction, so no committed moment holds a unit without a release (the
/// promotion gate refuses a manifest that does not select every unit). Every later release of the
/// unit is an ordinary lakehouse bake that replaces this one.
#[derive(Clone, Debug)]
pub struct RegisterLakehouseTileUnitCommand {
    /// The new publication unit; refused when a unit already has this key.
    pub unit_key: String,
    /// The release's one layer, keyed by its layer id.
    pub layer_id: String,
    /// What the archive's single layer is and how clients render it.
    pub layer: RuntimeTileLayer,
    /// The lakehouse snapshot the archive was baked from.
    pub canonical_iceberg_snapshot_id: CanonicalIcebergSnapshotId,
    /// `catalog.source_record.source` naming the table the snapshot belongs to
    /// (`lakehouse:<namespace>.<table>`); the snapshot id is its external id.
    pub source_record_source: String,
    /// Bucket-relative key of the object the archive was baked from (the Iceberg metadata file
    /// of that snapshot): the release's source file asset, its lineage.
    pub source_object_key: String,
    /// The uploaded archive, rehashed after its create-only write.
    pub artifact: ValidatedPmtilesArtifact,
    /// SHA-256 of the bake's gate evidence.
    pub evidence: BuildEvidenceDigest,
    /// Caller-chosen key that makes a retried registration return the first outcome.
    pub idempotency_key: String,
    /// Staff operator that requested the registration.
    pub operator_staff_id: StaffId,
    /// Lowercase hex SHA-256 of the recipe that baked the archive, recorded on the release.
    pub bake_inputs_sha256: Option<String>,
}

impl RegisterLakehouseTileUnitCommand {
    /// Digests the unit, the baked snapshot, the archive's bytes and the actor.
    #[must_use]
    pub fn request_fingerprint(&self) -> RequestFingerprint {
        RequestFingerprintBuilder::new(CatalogMutationKind::RegisterLakehouseTileUnit)
            .text(&self.unit_key)
            .text(self.canonical_iceberg_snapshot_id.as_str())
            .text(&self.source_object_key)
            .displayed(&self.artifact.release_id)
            .text(self.artifact.checksum.as_str())
            .displayed(&self.operator_staff_id)
            .finish()
    }
}

/// Command for creating or updating a Catalog industrial complex by official source code.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UpsertIndustrialComplexCommand {
    /// Source-side official industrial-complex code.
    pub official_complex_code: String,
    /// Human-readable industrial complex name.
    pub name: String,
    /// Domain-level industrial complex kind.
    pub kind: IndustrialComplexKind,
    /// primary legal-dong code shared by parcels that belong to the complex.
    ///
    /// This is the value to write, so `None` clears an existing code rather than leaving it in
    /// place. A caller whose source does not carry the column is saying the canonical row must not
    /// claim one either.
    pub primary_bjdong_code: Option<String>,
    /// Official complex area in square meters.
    pub area_m2: u64,
    /// Lifecycle status to write, or `None` to record that the source stated none.
    ///
    /// The same rule as `primary_bjdong_code` governs every sourced field below: the command
    /// carries the value to store, so `None` clears whatever the row held. A loader whose snapshot
    /// dropped a value is saying the canonical row must stop claiming it.
    pub status: Option<IndustrialComplexStatus>,
    /// Province-level administrative code to write.
    pub sido_code: Option<String>,
    /// City/county/district administrative code to write.
    pub sigungu_code: Option<String>,
    /// Current name of `sido_code` in the 법정동 code table to write.
    pub sido_name: Option<String>,
    /// Address text to write.
    pub address_text: Option<String>,
    /// Managing organization to write.
    pub management_agency_name: Option<String>,
    /// Developing organization to write.
    pub developer_name: Option<String>,
    /// Official designation date to write.
    pub designated_date: Option<NaiveDate>,
    /// Site-works start date to write.
    pub construction_start_date: Option<NaiveDate>,
    /// Site-formation completion date to write.
    pub completion_date: Option<NaiveDate>,
    /// Site-formation progress percentage to write, as exact decimal text.
    pub development_progress_percent: Option<String>,
    /// Lot-sales status to write.
    pub lot_sales_status: Option<IndustrialComplexLotSalesStatus>,
    /// Business period to write, exactly as the source wrote it.
    pub business_period_raw: Option<String>,
    /// First month of the business period to write, as `yyyy-MM`.
    pub business_period_start_month: Option<String>,
    /// Last month of the business period to write, as `yyyy-MM`.
    pub business_period_end_month: Option<String>,
    /// Designation basis statute to write, verbatim.
    pub designation_basis_law_raw: Option<String>,
    /// Development method to write, verbatim.
    pub development_method_raw: Option<String>,
    /// Development purpose to write, verbatim.
    pub development_purpose_raw: Option<String>,
    /// Invited industry types to write, verbatim.
    pub invited_industries_raw: Option<String>,
    /// Development stage to write.
    pub development_stage: Option<IndustrialComplexDevelopmentStage>,
    /// The source's words for the kind to write.
    pub kind_raw: Option<String>,
    /// The source's words for the status to write.
    pub status_raw: Option<String>,
    /// The source's words for the lot-sales status to write.
    pub lot_sales_status_raw: Option<String>,
    /// ILIS's level of the complex in its tree to write: a count of complexes counts 0 or none.
    pub hierarchy_level: Option<i16>,
}

/// What one upsert command did to the canonical table.
///
/// Reported by the write path rather than inferred afterwards from `version` or timestamps: a
/// loader that counts inserts and updates by guessing would keep reporting whatever its guess was.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpsertIndustrialComplexEffect {
    /// No row carried this official code, so one was created.
    Inserted,
    /// A row carried this official code and at least one canonical field changed.
    Updated,
    /// A row carried this official code and every canonical field already matched.
    Unchanged,
}

/// One command's result: the stored complex and what the write actually did.
#[derive(Clone, Debug)]
pub struct UpsertIndustrialComplexOutcome {
    /// Canonical complex as stored after the command.
    pub complex: IndustrialComplex,
    /// Effect the command had on the canonical table.
    pub effect: UpsertIndustrialComplexEffect,
}

/// Read-only Catalog queries.
#[async_trait]
pub trait CatalogRepository: Send + Sync {
    /// Lists canonical industrial complexes in stable Catalog order.
    ///
    /// Unbounded. The batch consumers that read the whole canonical table — the lakehouse
    /// materialization job — need every row, so the bound belongs on the request-facing
    /// [`Self::search_complexes`] rather than here.
    ///
    /// # Errors
    /// Returns `CatalogError` when repository access fails.
    async fn list_complexes(&self) -> Result<Vec<IndustrialComplex>, CatalogError>;

    /// Serves one filtered, ordered page of canonical industrial complexes with its total.
    ///
    /// Separate from [`Self::list_complexes`] rather than a parameterized variant of it: the two
    /// have different callers with different needs. A batch job that took a page would silently
    /// process the first 20 rows, and a request handler that took the unbounded list would answer
    /// with the whole table.
    ///
    /// # Errors
    /// Returns `CatalogError` when repository access fails.
    async fn search_complexes(
        &self,
        query: &ComplexSearchQuery,
    ) -> Result<ComplexSearchResult<IndustrialComplex>, CatalogError>;

    /// Every 시도 at least one live complex is in, ascending by code.
    ///
    /// # Errors
    /// Returns `CatalogError` when repository access fails.
    async fn complex_sido_facet(&self) -> Result<Vec<SidoFacetEntry>, CatalogError>;

    /// Finds an industrial complex by id.
    ///
    /// # Errors
    /// Returns `CatalogError` when repository access fails.
    async fn find_complex(&self, id: ComplexId) -> Result<Option<IndustrialComplex>, CatalogError>;

    /// Loads the active strict v2 single-source runtime manifest, if enabled and published.
    ///
    /// # Errors
    /// Returns `CatalogError` when the normalized publication ledger is inconsistent or unreadable.
    async fn get_active_vector_tile_runtime_manifest(
        &self,
    ) -> Result<Option<VectorTileRuntimeManifest>, CatalogError>;
}

/// Mutation boundary that writes Catalog state atomically.
#[async_trait]
pub trait CatalogUnitOfWork: Send + Sync {
    /// Creates or updates industrial complexes by source-side official code in one transaction.
    ///
    /// # Errors
    /// Returns `CatalogError` when uniqueness checks or persistence fail.
    async fn upsert_complexes_by_official_code(
        &self,
        commands: &[UpsertIndustrialComplexCommand],
    ) -> Result<Vec<UpsertIndustrialComplexOutcome>, CatalogError>;

    /// Compare-and-swap the normalized v2 runtime manifest pointer.
    ///
    /// The SQL function enforces completeness and monotonic generation in the same transaction
    /// that changes the singleton pointer. Implementations that do not own the v2 ledger keep the
    /// default error so existing test doubles cannot accidentally pretend to publish it.
    async fn promote_vector_tile_runtime_manifest(
        &self,
        expected_manifest_id: Option<Uuid>,
        next_manifest_id: Uuid,
    ) -> Result<u64, CatalogError> {
        let _ = (expected_manifest_id, next_manifest_id);
        Err(CatalogError::InvalidVectorTileRuntimeManifest(
            "runtime manifest promotion is not implemented by this Catalog unit of work".to_owned(),
        ))
    }

    /// Starts or replays an address-only static publication.
    ///
    /// # Errors
    /// Returns an error for an input that is not active or a conflicting idempotency claim.
    async fn start_static_release_readdress(
        &self,
        command: StartStaticReleaseReaddressCommand,
    ) -> Result<VectorTileBuildJobId, CatalogError> {
        let _ = command;
        Err(CatalogError::InvalidVectorTileRuntimeManifest(
            "static readdress is not implemented by this Catalog unit of work".to_owned(),
        ))
    }

    /// Starts a lakehouse bake that replaces the active validated static release.
    ///
    /// # Errors
    /// Returns an error for an input that is not active, a snapshot equal to the input's, or a
    /// conflicting idempotency claim.
    async fn start_lakehouse_bake(
        &self,
        command: StartLakehouseBakeCommand,
    ) -> Result<VectorTileBuildJobId, CatalogError> {
        let _ = command;
        Err(CatalogError::InvalidVectorTileRuntimeManifest(
            "lakehouse bake is not implemented by this Catalog unit of work".to_owned(),
        ))
    }

    /// Records what a static build attempt produced.
    ///
    /// # Errors
    ///
    /// Returns `CatalogError` when the build is absent, when it has already reached a terminal
    /// status, or when the write fails.
    async fn record_vector_tile_build_result(
        &self,
        command: RecordVectorTileBuildResultCommand,
    ) -> Result<(), CatalogError> {
        let _ = command;
        Err(CatalogError::InvalidVectorTileRuntimeManifest(
            "static build result recording is not implemented by this Catalog unit of work"
                .to_owned(),
        ))
    }

    /// Promotes a validated static build to the active serving source for one publication unit.
    ///
    /// One transaction writes the immutable static release and its layers copied from the input
    /// release, moves the unit's active pointer, and advances the serving and manifest generations.
    ///
    /// A build whose input release stopped being active is recorded `superseded` rather than
    /// promoted — see `catalog_domain::validate_build_promotion`. The distinction matters because a
    /// conflict invites a retry and a supersession does not.
    ///
    /// # Errors
    ///
    /// Returns `CatalogError` when the observed release or generation is stale, when the build is not
    /// validated, when its frozen snapshot does not match its input release, or when the writes fail.
    async fn promote_tile_layer_static(
        &self,
        command: PromoteTileLayerStaticCommand,
    ) -> Result<VectorTileRuntimeManifest, CatalogError> {
        let _ = command;
        Err(CatalogError::InvalidVectorTileRuntimeManifest(
            "static tile layer promotion is not implemented by this Catalog unit of work"
                .to_owned(),
        ))
    }
}

/// One administrator edit, already checked, on its way to the edit store.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MapEditRecord {
    /// The publication unit the edit belongs to, e.g. `complex`.
    pub unit: String,
    /// The feature id the unit's tiles carry, e.g. a `complex_id`.
    pub feature_id: String,
    /// Replace/add or remove.
    pub operation: catalog_domain::MapEditOperation,
    /// The checked polygon for an upsert; `None` for a delete.
    pub geometry: Option<catalog_domain::MapEditGeometry>,
    /// The unit's public properties for an upsert; `None` for a delete. The store checks them
    /// against its contract.
    pub properties: Option<serde_json::Value>,
    /// The staff member who made the edit.
    pub editor: foundation_shared_kernel::ids::StaffId,
    /// The caller's retry identity; the same key with the same edit is answered, not repeated.
    pub idempotency_key: String,
    /// The release the unit served when the edit was saved: the Gold build resolves it to the
    /// source state the edit is pinned to.
    pub base_release_id: VectorTileReleaseId,
}

/// What the edit store answered for an appended edit.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct MapEditAppended {
    /// The store's order for the edit; folds are expressed in this sequence.
    pub change_seq: u64,
    /// Whether the store answered an earlier request with the same idempotency key.
    pub replayed: bool,
}

/// Why the edit store did not take an edit.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum MapEditStoreError {
    /// The store's contract refused the edit (unknown unit, id grammar, bounds, properties).
    #[error("the edit store refused the edit: {0}")]
    Refused(String),
    /// The edit conflicts with the store's state (reused idempotency key, fold required).
    #[error("the edit conflicts with the edit store: {0}")]
    Conflict(String),
    /// The store is not configured or could not be reached; the edit was not recorded.
    #[error("the edit store is unavailable: {0}")]
    Unavailable(String),
}

/// The small store of edits not yet folded into the base tiles.
#[async_trait]
pub trait MapEditStore: Send + Sync {
    /// Appends one edit.
    ///
    /// # Errors
    ///
    /// Returns [`MapEditStoreError`] when the store refuses the edit or cannot be reached.
    async fn append(&self, record: &MapEditRecord) -> Result<MapEditAppended, MapEditStoreError>;
}

/// The release each publication unit serves now, which an edit is made over.
#[async_trait]
pub trait ServedReleases: Send + Sync {
    /// The release `unit` serves now; `None` when it serves none.
    ///
    /// # Errors
    ///
    /// Returns [`CatalogError`] when the catalog cannot be read.
    async fn active_release(&self, unit: &str)
        -> Result<Option<VectorTileReleaseId>, CatalogError>;
}

/// One `run_now` request as the ledger records it.
///
/// The AWS Dagster's `operator_run_now` sensor reads the new rows and starts the lane's job once each.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OperatorActionRecord {
    /// The request's id; the sensor's run is keyed by it.
    pub id: uuid::Uuid,
    /// The lane's id in the AWS lanes of `orchestration/jobs.v1.json`.
    pub lane_id: String,
    /// The authorized staff member.
    pub actor: StaffId,
    /// Why, in one line.
    pub reason: String,
    /// When it was asked.
    pub requested_at: chrono::DateTime<chrono::Utc>,
    /// When it stops being consumable.
    pub expires_at: chrono::DateTime<chrono::Utc>,
}

/// Why the operator action ledger did not record a request.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum OperatorActionLedgerError {
    /// The ledger could not be written; nothing was recorded.
    #[error("the operator action ledger is unavailable: {0}")]
    Unavailable(String),
}

/// The append-only ledger of operator requests.
#[async_trait]
pub trait OperatorActionLedger: Send + Sync {
    /// Appends one request.
    ///
    /// # Errors
    ///
    /// Returns [`OperatorActionLedgerError`] when the ledger cannot be written.
    async fn record(&self, record: &OperatorActionRecord) -> Result<(), OperatorActionLedgerError>;
}

/// One row of the audit record `audit.event` as the console reads it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditEvent {
    /// Its place in the record's order; a rolled-back write leaves a gap.
    pub seq: i64,
    /// The event's id.
    pub event_id: Uuid,
    /// When it happened.
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    /// When the chain took it; later than `occurred_at` for an imported event.
    pub recorded_at: chrono::DateTime<chrono::Utc>,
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
    /// The staff account, for a staff actor.
    pub actor_staff_id: Option<Uuid>,
    /// The staff account's Zitadel subject, when the source knew it.
    pub actor_subject: Option<String>,
    /// The source's own immutable id of the actor: `github:<id>`, `unix:<uid>@<host>`.
    pub actor_external: Option<String>,
    /// Whether the source verified the actor.
    pub actor_verified: bool,
    /// Who ran it on the actor's behalf (`github-app:<id>`).
    pub on_behalf_of: Option<String>,
    /// What it changed: its kind.
    pub object_type: String,
    /// What it changed: its id.
    pub object_id: String,
    /// The changed keys before.
    pub before: Option<serde_json::Value>,
    /// The changed keys after, or an execution's arguments.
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
    pub change_id: Option<Uuid>,
    /// The transaction that wrote it (`xid8` as text): which digest covers it.
    pub txid: String,
}

/// Which events to read: every filter given must hold. Newest first, by `seq`.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct AuditEventFilter {
    /// The staff account that acted.
    pub actor_staff_id: Option<Uuid>,
    /// The source's id of the actor, exactly.
    pub actor_external: Option<String>,
    /// The kind of what was changed, exactly.
    pub object_type: Option<String>,
    /// The start of the id of what was changed.
    pub object_id_prefix: Option<String>,
    /// The source, exactly.
    pub source: Option<String>,
    /// The action, exactly.
    pub action: Option<String>,
    /// The result, exactly.
    pub result: Option<String>,
    /// The change, exactly.
    pub change_id: Option<Uuid>,
    /// Happened at or after.
    pub occurred_from: Option<chrono::DateTime<chrono::Utc>>,
    /// Happened before.
    pub occurred_to: Option<chrono::DateTime<chrono::Utc>>,
    /// Only rows before this `seq` (the next page's cursor).
    pub before_seq: Option<i64>,
    /// Only rows this snapshot (`pg_snapshot` as text) did not see: an export's cursor, so that
    /// a row committed late is never skipped.
    pub after_snapshot: Option<String>,
    /// At most this many rows.
    pub limit: u32,
}

/// One event to append through `audit.append`. The record fills
/// `seq`, `txid` and `recorded_at`; the database checks the caller's role may write `source`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditAppend {
    /// The event's id.
    pub event_id: Uuid,
    /// When it happened.
    pub occurred_at: chrono::DateTime<chrono::Utc>,
    /// The source.
    pub source: String,
    /// The one action's id inside its source; a second append of it writes nothing.
    pub source_event_id: String,
    /// `area.verb`.
    pub action: String,
    /// One of config/audit-events.contract.json `operations`.
    pub operation: String,
    /// One of config/audit-events.contract.json `actor_kinds`.
    pub actor_kind: String,
    /// The staff account, for a staff actor.
    pub actor_staff_id: Option<Uuid>,
    /// The actor's number at the login server, where the source knows it.
    pub actor_subject: Option<String>,
    /// What it changed: its kind.
    pub object_type: String,
    /// What it changed: its id.
    pub object_id: String,
    /// The changed keys before.
    pub before: Option<serde_json::Value>,
    /// The changed keys after, or an execution's arguments.
    pub after: Option<serde_json::Value>,
    /// Why.
    pub reason: Option<String>,
    /// How it was applied, and that way's id.
    pub applied_via: Option<(String, String)>,
    /// The result.
    pub result: String,
    /// Why it failed.
    pub error: Option<String>,
    /// The change it belongs to.
    pub change_id: Option<Uuid>,
}

/// Where an importer has read its source to.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuditImportStatus {
    /// The source.
    pub source: String,
    /// The cursor, as the importer wrote it.
    pub cursor: String,
    /// `running`, `waiting_for_credential` or `gap`.
    pub state: String,
    /// When it last moved.
    pub advanced_at: chrono::DateTime<chrono::Utc>,
}

/// One digest of the record and its public witness: it covers the rows its
/// `to_snapshot` sees and its `from_snapshot` did not.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuditDigest {
    /// Its number; one more than the digest before.
    pub digest_no: i64,
    /// The digest before's snapshot (`pg_snapshot` as text); none for the first.
    pub from_snapshot: Option<String>,
    /// The snapshot it was made in.
    pub to_snapshot: String,
    /// How many rows it covers.
    pub row_count: i64,
    /// The SHA-256 of those rows, lowercase hex.
    pub rows_sha256: String,
    /// The digest before's `digest_sha256`; none for the first.
    pub previous_digest_sha256: Option<String>,
    /// The digest's SHA-256, lowercase hex: what the public log holds.
    pub digest_sha256: String,
    /// Its entry in the public Rekor log, once witnessed.
    pub rekor_log_index: Option<i64>,
    /// When it was made.
    pub made_at: chrono::DateTime<chrono::Utc>,
}

/// Every row an export selects, read in one snapshot.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AuditExport {
    /// The rows, oldest first; at most one more than asked, so the caller can tell it was cut.
    pub events: Vec<AuditEvent>,
    /// The snapshot they were read in: the next export's `after_snapshot`.
    pub cursor: String,
    /// The digests whose ranges reach the rows' transactions, oldest first.
    pub digests: Vec<AuditDigest>,
    /// How many of the rows no digest covers yet.
    pub uncovered: i64,
}

/// Why the audit chain could not be read or written.
#[derive(Clone, Debug, Eq, PartialEq, thiserror::Error)]
pub enum AuditStoreError {
    /// The database refused or could not be reached.
    #[error("the audit chain is unavailable: {0}")]
    Unavailable(String),
}

/// The audit chain: read by the console, appended through `audit.append`.
#[async_trait]
pub trait AuditEventStore: Send + Sync {
    /// Reads one page of events, newest first.
    ///
    /// # Errors
    ///
    /// Returns [`AuditStoreError`] when the chain cannot be read.
    async fn page(&self, filter: &AuditEventFilter) -> Result<Vec<AuditEvent>, AuditStoreError>;

    /// Appends one event; answers its `seq`, or none when it was in the chain already.
    ///
    /// # Errors
    ///
    /// Returns [`AuditStoreError`] when the database refuses it.
    async fn append(&self, event: &AuditAppend) -> Result<Option<i64>, AuditStoreError>;

    /// Each source's newest cursor.
    ///
    /// # Errors
    ///
    /// Returns [`AuditStoreError`] when the chain cannot be read.
    async fn import_status(&self) -> Result<Vec<AuditImportStatus>, AuditStoreError>;

    /// Every row the filter selects, oldest first, at most `max + 1`, with the snapshot they
    /// were read in and the digests that reach them, all read in one snapshot.
    ///
    /// # Errors
    ///
    /// Returns [`AuditStoreError`] when the chain cannot be read.
    async fn export(
        &self,
        filter: &AuditEventFilter,
        max: u32,
    ) -> Result<AuditExport, AuditStoreError>;

    /// The newest digest, if any.
    ///
    /// # Errors
    ///
    /// Returns [`AuditStoreError`] when the chain cannot be read.
    async fn latest_digest(&self) -> Result<Option<AuditDigest>, AuditStoreError>;
}
