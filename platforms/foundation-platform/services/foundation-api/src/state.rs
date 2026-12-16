//! Shared application state injected into HTTP routes.

use std::sync::Arc;
use std::time::Duration;

use catalog_application::verify_real_estate_broker::{BrokerRegister, VerifyRealEstateBroker};
use catalog_application::{
    ports::{JobSwitchBoard, MapEditStore, RuntimeManifestPublicationCapability},
    AppendMapEdit, ArchiveIndustrialComplex, RecordOperatorAction, RegisterIndustrialComplex,
    RuntimeManifestReleases, UpdateIndustrialComplex,
};
use catalog_infrastructure::{
    FileJobSwitchBoard, PgAuditEventStore, PgCatalogRepository, PgCatalogUnitOfWork,
    PgOperatorActionLedger, PgRealEstateBrokerRoster, UnconfiguredJobSwitchBoard,
};

use crate::ledger_switch_board::LedgerJobSwitchBoard;

/// Where the host's operator switches live inside the container (root ADR-0282 §3).
const JOB_SWITCHES_DIR_ENV: &str = foundation_shared_kernel::settings::names::JOB_SWITCHES_DIR;
/// `true` on AWS: the ledger's run-now rows are the requests the AWS Dagster's sensor starts.
const RUN_NOW_BY_LEDGER_ENV: &str = foundation_shared_kernel::settings::names::RUN_NOW_BY_LEDGER;
use foundation_normalization_application::{
    ApplyNormalizationProposal, NormalizationUnitOfWork, ReviewNormalizationProposal,
    RollbackNormalizationApplication, SubmitNormalizationProposal,
};
use foundation_normalization_infrastructure::PgNormalizationUnitOfWork;
use lakehouse_application::ports::{
    IndustrialComplexGoldPointerReader, LakehouseRegistryUnitOfWork,
};
use lakehouse_application::{RecordLakehouseBatchRun, RegisterLakehouseObjectArtifact};
use lakehouse_infrastructure::{
    PgIndustrialComplexGoldPointerReader, PgLakehouseBatchRunAudit, PgLakehouseRegistryUnitOfWork,
};
use metrics_exporter_prometheus::{
    Matcher, PrometheusBuilder, PrometheusHandle, PrometheusRecorder,
};
use sqlx::migrate::Migrate;
use sqlx::postgres::PgPoolOptions;
use stewardship_application::LineageStewardshipStore;
use stewardship_infrastructure::PgLineageStewardshipStore;

use crate::identity_authorization::{HttpIdentityAuthorization, IdentityAuthorization};
use crate::identity_http_client::HttpIdentityClient;
use crate::identity_token_verifier::IdentityTokenVerifier;
use crate::map_edit_http_store::{HttpMapEditStore, MapEditStoreConfig, UnconfiguredMapEditStore};
use crate::traffic::TrafficConfig;
use crate::vworld_broker_register::VworldBrokerRegister;

/// What the schema probe found, in the three states a probe can honestly report.
///
/// `Unknown` is deliberately not `Ready`: a probe that cannot look must say so, not pass.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchemaReadiness {
    /// The database holds every migration this binary shipped with.
    Ready {
        /// How many migrations the binary was built with.
        shipped: usize,
    },
    /// The database is missing some of the shipped migrations.
    Behind {
        /// How many migrations the binary was built with.
        shipped: usize,
        /// How many of them the database does not account for.
        missing: usize,
    },
    /// The question went unanswered — connection or query failure.
    Unknown,
}

impl SchemaReadiness {
    /// `true` only for `Ready`. `Unknown` is not ready: a probe that could not look must not pass.
    #[must_use]
    pub const fn is_ready(self) -> bool {
        matches!(self, Self::Ready { .. })
    }
}

/// Compares the running database against the migrations this binary was built with.
///
/// A free function over a pool rather than a method, so the proof tests can point it at a
/// database they deliberately broke without assembling the whole application state.
///
/// Asked through `sqlx`'s own `Migrate` machinery rather than by querying its ledger table, so
/// this cannot drift from how the migrator itself records an application.
pub async fn probe_schema(pool: &sqlx::PgPool) -> SchemaReadiness {
    let shipped = crate::MIGRATOR.iter().count();
    let applied = tokio::time::timeout(Duration::from_millis(500), async {
        let mut connection = pool.acquire().await?;
        // A database the migrator has never touched has no ledger at all, and asking it for
        // applied migrations errors. That is not "unknown" — a reachable database with no
        // ledger has verifiably applied nothing, and the operator's next step is to run the
        // migrator, not to debug connectivity. Proven by the empty-database case in
        // `tests/schema_readiness_probe.rs`, which is the six-week incident in miniature.
        let ledger_exists: bool =
            sqlx::query_scalar("SELECT to_regclass('public._sqlx_migrations') IS NOT NULL")
                .fetch_one(&mut *connection)
                .await?;
        if !ledger_exists {
            return Ok(Vec::new());
        }
        connection.list_applied_migrations().await
    })
    .await;

    match applied {
        Ok(Ok(rows)) => {
            let missing = shipped.saturating_sub(rows.len());
            if missing == 0 {
                SchemaReadiness::Ready { shipped }
            } else {
                SchemaReadiness::Behind { shipped, missing }
            }
        }
        // Cannot look. Reported as its own state rather than as ready or behind: an
        // unanswered question recorded as a pass is the exact defect this probe replaces.
        Ok(Err(_)) | Err(_) => SchemaReadiness::Unknown,
    }
}

const IDENTITY_CONNECT_TIMEOUT: Duration = Duration::from_millis(500);
/// Deployment switch for v2 runtime manifest publication. Named here because this file is the
/// only place permitted to read the process environment.
const RUNTIME_MANIFEST_PUBLICATION_ENV: &str = "FOUNDATION_TILE_RUNTIME_MANIFEST_V2_ENABLED";

const DEFAULT_IDENTITY_AUTHORIZATION_TIMEOUT_MS: u64 = 2_000;
const IDENTITY_NETWORK_BUDGET_SLICES: u32 = 5;

fn identity_network_request_timeout(authorization_timeout: Duration) -> anyhow::Result<Duration> {
    let request_timeout = authorization_timeout / IDENTITY_NETWORK_BUDGET_SLICES;
    if request_timeout.is_zero() {
        return Err(anyhow::anyhow!(
            "Identity authorization timeout is too small to allocate bounded network attempts"
        ));
    }
    Ok(request_timeout)
}

/// The Identity authorization the API runs with. Token metadata fetches get one budget slice each;
/// the policy decision gets the whole authorization budget, because a staff decision does
/// database work in Identity, and cutting it at a slice turned a slow answer into a 503
/// (2026-10-17: every lineage-review 503 took 0.5-1 s, two 400 ms slices).
pub fn http_identity_authorization(
    zitadel_issuer_url: String,
    zitadel_audience: String,
    identity_api_base_url: String,
    authorization_timeout: Duration,
) -> anyhow::Result<HttpIdentityAuthorization> {
    let network_request_timeout = identity_network_request_timeout(authorization_timeout)?;
    let connect_timeout = IDENTITY_CONNECT_TIMEOUT.min(network_request_timeout);
    let verifier = IdentityTokenVerifier::new(
        zitadel_issuer_url,
        zitadel_audience,
        connect_timeout,
        network_request_timeout,
    )?;
    let identity_client = HttpIdentityClient::new(
        identity_api_base_url,
        connect_timeout,
        authorization_timeout,
    )?;
    Ok(HttpIdentityAuthorization::new(
        verifier,
        identity_client,
        authorization_timeout,
    ))
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppConfig {
    pub database_url: String,
    pub database: DatabaseBudgetConfig,
    pub identity_api_base_url: String,
    pub zitadel_issuer_url: String,
    pub zitadel_audience: String,
    pub identity_authorization_timeout_ms: u64,
    /// Whether this deployment may publish the v2 runtime manifest.
    pub runtime_manifest_publication: RuntimeManifestPublicationCapability,
    /// The edit store for admin polygon edits (ADR-0112); `None` answers every edit with 503.
    pub map_edit_store: Option<MapEditStoreConfig>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DatabaseBudgetConfig {
    pub max_connections: u32,
    pub min_connections: u32,
    pub acquire_timeout_ms: u64,
    /// How long the process waits for its first connection before it gives up (root ADR-0597).
    /// `acquire_timeout_ms` is a request's budget; a start is not a request.
    pub startup_timeout_ms: u64,
    pub statement_timeout_ms: u64,
    pub idle_timeout_seconds: u64,
}

impl Default for DatabaseBudgetConfig {
    fn default() -> Self {
        Self {
            max_connections: 8,
            min_connections: 1,
            acquire_timeout_ms: 500,
            // Root ADR-0597, from ai-server 2026-11-20 10:28Z: the API's first connection did not
            // reach Postgres within the request budget (500 ms) while the host's disk was saturated
            // (I/O pressure full 45-48%), the process exited and `up --wait foundation-api` failed
            // the deploy. Its first connection arrived 36 s after the container's first start. The
            // container's health check allows 100 s (interval 10 s x 10 retries) before compose
            // calls it unhealthy: 90 s waits out the measured 36 s with room and ends inside it.
            startup_timeout_ms: 90_000,
            statement_timeout_ms: 2500,
            idle_timeout_seconds: 300,
        }
    }
}

impl AppConfig {
    pub fn from_env() -> anyhow::Result<Self> {
        Self::from_vars(crate::environment::lookup)
    }

    fn from_vars(lookup: impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let database = DatabaseBudgetConfig::from_vars(&lookup)?;
        Ok(Self {
            database_url: required_var(&lookup, "DATABASE_URL")?,
            database,
            identity_api_base_url: required_var(&lookup, "IDENTITY_API_BASE_URL")?,
            zitadel_issuer_url: required_var(&lookup, "ZITADEL_ISSUER_URL")?,
            zitadel_audience: required_var(
                &lookup,
                foundation_shared_kernel::settings::names::ZITADEL_AUDIENCE,
            )?,
            identity_authorization_timeout_ms: optional_positive_u64_var(
                &lookup,
                foundation_shared_kernel::settings::names::IDENTITY_AUTHORIZATION_TIMEOUT_MS,
                DEFAULT_IDENTITY_AUTHORIZATION_TIMEOUT_MS,
            )?,
            // Read once here, at the only boundary that is allowed to see the process
            // environment. The handler used to consult `std::env::var` per request, which put a
            // deployment decision inside a hot path and made it untestable without mutating
            // global state.
            runtime_manifest_publication: RuntimeManifestPublicationCapability::from_env_value(
                lookup(RUNTIME_MANIFEST_PUBLICATION_ENV).as_deref(),
            ),
            map_edit_store: MapEditStoreConfig::from_vars(&lookup)?,
        })
    }

    pub fn validate_identity_authorization_budget(
        &self,
        traffic: TrafficConfig,
    ) -> anyhow::Result<()> {
        identity_network_request_timeout(Duration::from_millis(
            self.identity_authorization_timeout_ms,
        ))?;
        if self.identity_authorization_timeout_ms >= traffic.request_timeout_ms {
            return Err(anyhow::anyhow!(
                "FOUNDATION_PLATFORM_IDENTITY_AUTHORIZATION_TIMEOUT_MS must be strictly smaller than FOUNDATION_PLATFORM_HTTP_REQUEST_TIMEOUT_MS"
            ));
        }
        Ok(())
    }
}

impl DatabaseBudgetConfig {
    fn from_vars(lookup: &impl Fn(&str) -> Option<String>) -> anyhow::Result<Self> {
        let config = Self {
            max_connections: optional_positive_u32_var(
                lookup,
                foundation_shared_kernel::settings::names::DB_MAX_CONNECTIONS,
                Self::default().max_connections,
            )?,
            min_connections: optional_positive_u32_var(
                lookup,
                foundation_shared_kernel::settings::names::DB_MIN_CONNECTIONS,
                Self::default().min_connections,
            )?,
            acquire_timeout_ms: optional_positive_u64_var(
                lookup,
                foundation_shared_kernel::settings::names::DB_ACQUIRE_TIMEOUT_MS,
                Self::default().acquire_timeout_ms,
            )?,
            startup_timeout_ms: optional_positive_u64_var(
                lookup,
                foundation_shared_kernel::settings::names::DB_STARTUP_TIMEOUT_MS,
                Self::default().startup_timeout_ms,
            )?,
            statement_timeout_ms: optional_positive_u64_var(
                lookup,
                foundation_shared_kernel::settings::names::DB_STATEMENT_TIMEOUT_MS,
                Self::default().statement_timeout_ms,
            )?,
            idle_timeout_seconds: optional_positive_u64_var(
                lookup,
                foundation_shared_kernel::settings::names::DB_IDLE_TIMEOUT_SECONDS,
                Self::default().idle_timeout_seconds,
            )?,
        };

        if config.min_connections > config.max_connections {
            return Err(anyhow::anyhow!(
                "FOUNDATION_PLATFORM_DB_MIN_CONNECTIONS must be less than or equal to FOUNDATION_PLATFORM_DB_MAX_CONNECTIONS"
            ));
        }

        Ok(config)
    }
}

/// The first connection, within the start's own budget (root ADR-0597): a connection that times
/// out or cannot be opened is asked again until `budget` is spent, anything else (a refused
/// password, an unknown database) ends the start at once.
async fn wait_for_first_connection(pool: &sqlx::PgPool, budget: Duration) -> anyhow::Result<()> {
    let deadline = tokio::time::Instant::now() + budget;
    let mut attempts = 0_u32;
    loop {
        attempts += 1;
        match pool.acquire().await {
            Ok(_) => {
                if attempts > 1 {
                    tracing::info!(attempts, "the first database connection is open");
                }
                return Ok(());
            }
            Err(error @ (sqlx::Error::PoolTimedOut | sqlx::Error::Io(_))) => {
                if tokio::time::Instant::now() >= deadline {
                    return Err(anyhow::Error::new(error).context(format!(
                        "no database connection within the start's {} ms (FOUNDATION_PLATFORM_DB_STARTUP_TIMEOUT_MS)",
                        budget.as_millis()
                    )));
                }
                tracing::warn!(attempts, %error, "the first database connection is not open yet; asking again");
                tokio::time::sleep(Duration::from_millis(250)).await;
            }
            Err(error) => return Err(error.into()),
        }
    }
}

pub struct AppState {
    database_pool: sqlx::PgPool,
    database_max_connections: u32,
    http_metrics: ApiHttpMetrics,
    pub catalog_repo: Arc<PgCatalogRepository>,
    pub industrial_complex_gold_pointer_reader: Arc<dyn IndustrialComplexGoldPointerReader>,
    pub register_complex: RegisterIndustrialComplex,
    pub update_complex: UpdateIndustrialComplex,
    pub archive_complex: ArchiveIndustrialComplex,
    pub append_map_edit: AppendMapEdit,
    pub record_lakehouse_batch_run: RecordLakehouseBatchRun,
    pub register_lakehouse_object_artifact: RegisterLakehouseObjectArtifact,
    pub submit_normalization_proposal: SubmitNormalizationProposal,
    pub review_normalization_proposal: ReviewNormalizationProposal,
    pub apply_normalization_proposal: ApplyNormalizationProposal,
    pub rollback_normalization_application: RollbackNormalizationApplication,
    /// Review items, claims, decisions and approvals of parcel lineage (root ADR-0115).
    pub lineage_stewardship: Arc<dyn LineageStewardshipStore>,
    /// Operator switches of scheduled jobs, into the append-only ledger (root ADR-0282).
    pub record_operator_action: RecordOperatorAction,
    /// The audit chain of every change to the platform (root ADR-0569).
    pub audit_events: Arc<dyn catalog_application::ports::AuditEventStore>,
    /// One person against the 부동산중개업 roster, then the live register (root ADR-0550).
    pub verify_real_estate_broker: VerifyRealEstateBroker,
    pub identity_authorization: Arc<dyn IdentityAuthorization>,
    runtime_manifest_publication: RuntimeManifestPublicationCapability,
}

/// The audit record route tests write to: appends are kept, reads answer nothing (root ADR-0569).
#[cfg(test)]
#[derive(Default)]
pub struct MemoryAuditStore {
    pub appended: std::sync::Mutex<Vec<catalog_application::ports::AuditAppend>>,
}

#[cfg(test)]
#[async_trait::async_trait]
impl catalog_application::ports::AuditEventStore for MemoryAuditStore {
    async fn page(
        &self,
        _filter: &catalog_application::ports::AuditEventFilter,
    ) -> Result<
        Vec<catalog_application::ports::AuditEvent>,
        catalog_application::ports::AuditStoreError,
    > {
        Ok(Vec::new())
    }

    async fn append(
        &self,
        event: &catalog_application::ports::AuditAppend,
    ) -> Result<Option<i64>, catalog_application::ports::AuditStoreError> {
        let mut appended = self.appended.lock().map_err(|_| {
            catalog_application::ports::AuditStoreError::Unavailable("poisoned".to_owned())
        })?;
        appended.push(event.clone());
        Ok(i64::try_from(appended.len()).ok())
    }

    async fn import_status(
        &self,
    ) -> Result<
        Vec<catalog_application::ports::AuditImportStatus>,
        catalog_application::ports::AuditStoreError,
    > {
        Ok(Vec::new())
    }

    async fn export(
        &self,
        _filter: &catalog_application::ports::AuditEventFilter,
        _max: u32,
    ) -> Result<catalog_application::ports::AuditExport, catalog_application::ports::AuditStoreError>
    {
        Ok(catalog_application::ports::AuditExport {
            events: Vec::new(),
            cursor: "1:1:".to_owned(),
            digests: Vec::new(),
            uncovered: 0,
        })
    }

    async fn latest_digest(
        &self,
    ) -> Result<
        Option<catalog_application::ports::AuditDigest>,
        catalog_application::ports::AuditStoreError,
    > {
        Ok(None)
    }
}

#[cfg(test)]
struct RejectingIdentityAuthorization;

#[cfg(test)]
#[async_trait::async_trait]
impl IdentityAuthorization for RejectingIdentityAuthorization {
    async fn authorize(
        &self,
        _bearer: &str,
        _required_principal_kind: crate::identity_authorization::RequiredPrincipalKind,
        _resource: &str,
        _action: &str,
        _resource_id: Option<&str>,
        _trace_id: &str,
    ) -> Result<
        crate::identity_authorization::AuthorizedPrincipal,
        crate::identity_authorization::IdentityAuthorizationError,
    > {
        Err(crate::identity_authorization::IdentityAuthorizationError::Unauthorized)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ApiDatabasePoolMetric {
    pub pool_size: u32,
    pub idle_connections: usize,
    pub max_connections: u32,
}

/// The API's own HTTP metrics, kept by `metrics-exporter-prometheus` 0.18 (the pattern of
/// intelligence-platform's `observability.rs`): it writes a histogram's `_bucket`, `_sum` and `_count`,
/// and escapes label values. The hand-written exposition before it wrote only `_bucket`, so
/// `histogram_quantile` worked and no mean or rate of seconds could be read. Each `AppState` keeps its
/// own recorder (`build_recorder`, recorded through `metrics::with_local_recorder`): no process-wide
/// recorder, so one state's requests are never another's (the router tests each build one).
#[derive(Debug)]
struct ApiHttpMetrics {
    recorder: PrometheusRecorder,
    handle: PrometheusHandle,
}

const HTTP_REQUESTS: &str = "foundation_api_http_requests_total";
const HTTP_DURATION: &str = "foundation_api_http_request_duration_seconds";
const HTTP_TIMEOUTS: &str = "foundation_api_http_request_timeout_total";
const HTTP_OVERLOAD: &str = "foundation_api_http_overload_rejected_total";
/// The buckets the alert rules read (`infra/observability/prometheus/foundation-api.rules.yml`); the
/// exporter adds `+Inf`.
const HTTP_DURATION_BUCKETS: [f64; 8] = [0.05, 0.1, 0.25, 0.5, 1.0, 2.5, 5.0, 10.0];

impl Default for ApiHttpMetrics {
    fn default() -> Self {
        // `set_buckets_for_metric` refuses only an empty bucket list.
        let recorder = PrometheusBuilder::new()
            .set_buckets_for_metric(
                Matcher::Full(HTTP_DURATION.to_owned()),
                &HTTP_DURATION_BUCKETS,
            )
            .unwrap_or_else(|_| PrometheusBuilder::new())
            .build_recorder();
        let handle = recorder.handle();
        metrics::with_local_recorder(&recorder, || {
            metrics::describe_counter!(
                HTTP_REQUESTS,
                "HTTP requests handled by method, canonical route, and status."
            );
            metrics::describe_histogram!(
                HTTP_DURATION,
                "HTTP request duration by method, canonical route, status, and latency bucket."
            );
            metrics::describe_counter!(
                HTTP_TIMEOUTS,
                "HTTP requests timed out by canonical route."
            );
            metrics::describe_counter!(
                HTTP_OVERLOAD,
                "HTTP requests rejected before route handling by reason."
            );
        });
        Self { recorder, handle }
    }
}

impl ApiHttpMetrics {
    fn record_http_request(&self, method: &str, route: &str, status: u16, duration_seconds: f64) {
        let safe_duration = if duration_seconds.is_finite() && duration_seconds >= 0.0 {
            duration_seconds
        } else {
            0.0
        };
        metrics::with_local_recorder(&self.recorder, || {
            let labels = [
                ("method", method.to_owned()),
                ("route", route.to_owned()),
                ("status", status.to_string()),
            ];
            metrics::counter!(HTTP_REQUESTS, &labels).increment(1);
            metrics::histogram!(HTTP_DURATION, &labels).record(safe_duration);
            if status == 408 {
                metrics::counter!(HTTP_TIMEOUTS, "route" => route.to_owned()).increment(1);
            }
        });
    }

    fn record_overload_rejection(&self, reason: &str) {
        metrics::with_local_recorder(&self.recorder, || {
            metrics::counter!(HTTP_OVERLOAD, "reason" => reason.to_owned()).increment(1);
        });
    }

    /// The exposition text, after the upkeep `build_recorder` leaves to its caller (it drains the
    /// histogram samples recorded since the last scrape).
    fn render(&self) -> String {
        self.handle.run_upkeep();
        self.handle.render()
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LakehouseBatchRunMetric {
    pub contract: String,
    pub created_at_unix_seconds: i64,
    pub recorded_at_unix_seconds: i64,
    pub row_count: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IngestionRunMetric {
    pub source_slug: String,
    pub status: String,
    pub finished_at_unix_seconds: i64,
    pub duration_seconds: i64,
    pub logical_records_seen: i64,
    pub objects_written: i64,
    pub raw_response_size_bytes: i64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OutboxQueueMetric {
    pub scope: String,
    pub pending_event_count: i64,
    pub retry_event_count: i64,
    pub oldest_pending_age_seconds: i64,
}

#[derive(sqlx::FromRow)]
struct LakehouseBatchRunMetricRow {
    contract: String,
    created_at_unix_seconds: i64,
    recorded_at_unix_seconds: i64,
    row_count: i64,
}

#[derive(sqlx::FromRow)]
struct IngestionRunMetricRow {
    source_slug: String,
    status: String,
    finished_at_unix_seconds: i64,
    duration_seconds: i64,
    logical_records_seen: i64,
    objects_written: i64,
    raw_response_size_bytes: i64,
}

#[derive(sqlx::FromRow)]
struct OutboxQueueMetricRow {
    scope: String,
    pending_event_count: i64,
    retry_event_count: i64,
    oldest_pending_age_seconds: i64,
}

impl From<LakehouseBatchRunMetricRow> for LakehouseBatchRunMetric {
    fn from(row: LakehouseBatchRunMetricRow) -> Self {
        Self {
            contract: row.contract,
            created_at_unix_seconds: row.created_at_unix_seconds,
            recorded_at_unix_seconds: row.recorded_at_unix_seconds,
            row_count: row.row_count,
        }
    }
}

impl From<IngestionRunMetricRow> for IngestionRunMetric {
    fn from(row: IngestionRunMetricRow) -> Self {
        Self {
            source_slug: row.source_slug,
            status: row.status,
            finished_at_unix_seconds: row.finished_at_unix_seconds,
            duration_seconds: row.duration_seconds,
            logical_records_seen: row.logical_records_seen,
            objects_written: row.objects_written,
            raw_response_size_bytes: row.raw_response_size_bytes,
        }
    }
}

impl From<OutboxQueueMetricRow> for OutboxQueueMetric {
    fn from(row: OutboxQueueMetricRow) -> Self {
        Self {
            scope: row.scope,
            pending_event_count: row.pending_event_count,
            retry_event_count: row.retry_event_count,
            oldest_pending_age_seconds: row.oldest_pending_age_seconds,
        }
    }
}

impl AppState {
    pub async fn bootstrap(traffic: TrafficConfig) -> anyhow::Result<Self> {
        let config = AppConfig::from_env()?;
        config.validate_identity_authorization_budget(traffic)?;
        Self::bootstrap_with_config(config).await
    }

    #[cfg(test)]
    pub fn bootstrap_for_test() -> anyhow::Result<Self> {
        let pool = sqlx::PgPool::connect_lazy(&test_database_url())?;
        Ok(Self::from_pool(
            pool,
            DatabaseBudgetConfig::default().max_connections,
            Arc::new(RejectingIdentityAuthorization),
        )
        .with_audit_event_store(Arc::new(MemoryAuditStore::default())))
    }

    #[cfg(test)]
    pub fn bootstrap_for_test_with_identity_authorization(
        identity_authorization: Arc<dyn IdentityAuthorization>,
    ) -> anyhow::Result<Self> {
        let pool = sqlx::PgPool::connect_lazy(&test_database_url())?;
        Ok(Self::from_pool(
            pool,
            DatabaseBudgetConfig::default().max_connections,
            identity_authorization,
        )
        .with_audit_event_store(Arc::new(MemoryAuditStore::default())))
    }

    #[cfg(test)]
    pub fn bootstrap_for_test_with_normalization_uow_and_identity_authorization(
        normalization_uow: Arc<dyn NormalizationUnitOfWork>,
        identity_authorization: Arc<dyn IdentityAuthorization>,
    ) -> anyhow::Result<Self> {
        let pool = sqlx::PgPool::connect_lazy(&test_database_url())?;
        Ok(Self::from_pool_with_normalization_uow(
            pool,
            DatabaseBudgetConfig::default().max_connections,
            normalization_uow,
            identity_authorization,
        )
        .with_audit_event_store(Arc::new(MemoryAuditStore::default())))
    }

    #[cfg(test)]
    pub fn bootstrap_for_test_with_lakehouse_uow_and_identity_authorization(
        lakehouse_uow: Arc<dyn LakehouseRegistryUnitOfWork>,
        identity_authorization: Arc<dyn IdentityAuthorization>,
    ) -> anyhow::Result<Self> {
        let pool = sqlx::PgPool::connect_lazy(&test_database_url())?;
        let normalization_uow = Arc::new(PgNormalizationUnitOfWork::new(pool.clone()));
        Ok(Self::from_pool_with_units_of_work(
            pool,
            DatabaseBudgetConfig::default().max_connections,
            normalization_uow,
            lakehouse_uow,
            identity_authorization,
        )
        .with_audit_event_store(Arc::new(MemoryAuditStore::default())))
    }

    async fn bootstrap_with_config(config: AppConfig) -> anyhow::Result<Self> {
        let statement_timeout = format!("{}ms", config.database.statement_timeout_ms);
        let pool = PgPoolOptions::new()
            .max_connections(config.database.max_connections)
            .min_connections(config.database.min_connections)
            .acquire_timeout(Duration::from_millis(config.database.acquire_timeout_ms))
            .idle_timeout(Duration::from_secs(config.database.idle_timeout_seconds))
            .after_connect(move |connection, _meta| {
                let statement_timeout = statement_timeout.clone();
                Box::pin(async move {
                    sqlx::query("SELECT set_config('statement_timeout', $1, false)")
                        .bind(&statement_timeout)
                        .execute(connection)
                        .await?;
                    Ok(())
                })
            })
            .connect_lazy(&config.database_url)?;
        wait_for_first_connection(
            &pool,
            Duration::from_millis(config.database.startup_timeout_ms),
        )
        .await?;

        let identity_authorization = Arc::new(http_identity_authorization(
            config.zitadel_issuer_url,
            config.zitadel_audience,
            config.identity_api_base_url,
            Duration::from_millis(config.identity_authorization_timeout_ms),
        )?);

        let state = Self::from_pool(
            pool,
            config.database.max_connections,
            identity_authorization,
        )
        .with_runtime_manifest_publication(config.runtime_manifest_publication);
        let state = match config.map_edit_store {
            Some(store) => state.with_map_edit_store(Arc::new(HttpMapEditStore::new(store)?)),
            None => state,
        };
        // Without a VWorld key a roster miss is a miss the live register did not confirm.
        let state = match VworldBrokerRegister::from_env()? {
            Some(live) => state.with_live_broker_register(Arc::new(live)),
            None => state,
        };
        Ok(state)
    }

    /// Records the deployment's publication capability.
    #[must_use]
    const fn with_runtime_manifest_publication(
        mut self,
        capability: RuntimeManifestPublicationCapability,
    ) -> Self {
        self.runtime_manifest_publication = capability;
        self
    }

    /// Uses this steward store instead of the database one (route tests).
    #[cfg(test)]
    #[must_use]
    pub fn with_lineage_stewardship_store(
        mut self,
        store: Arc<dyn LineageStewardshipStore>,
    ) -> Self {
        self.lineage_stewardship = store;
        self
    }

    /// Records operator requests in this ledger instead of the database one (route tests).
    #[cfg(test)]
    #[must_use]
    pub fn with_operator_action_ledger(
        mut self,
        ledger: Arc<dyn catalog_application::ports::OperatorActionLedger>,
        switches: Arc<dyn JobSwitchBoard>,
    ) -> Self {
        self.record_operator_action = RecordOperatorAction::new(ledger, switches);
        self
    }

    /// Reads and appends this audit chain instead of the database one (route tests).
    #[cfg(test)]
    #[must_use]
    pub fn with_audit_event_store(
        mut self,
        store: Arc<dyn catalog_application::ports::AuditEventStore>,
    ) -> Self {
        self.audit_events = store;
        self
    }

    /// Asks this live register on a roster miss (root ADR-0550 §5).
    #[must_use]
    pub fn with_live_broker_register(mut self, live: Arc<dyn BrokerRegister>) -> Self {
        let roster = Arc::new(PgRealEstateBrokerRoster::new(self.database_pool.clone()));
        self.verify_real_estate_broker = VerifyRealEstateBroker::new(roster, Some(live));
        self
    }

    /// Sends admin polygon edits to this store instead of refusing them (ADR-0112).
    #[must_use]
    pub fn with_map_edit_store(mut self, store: Arc<dyn MapEditStore>) -> Self {
        self.append_map_edit = self.append_map_edit.with_store(store);
        self
    }

    /// Pins admin polygon edits to the releases this names instead of the catalog's runtime
    /// manifest (root ADR-0621 §3). Tests only: a deployment reads the catalog.
    #[cfg(test)]
    #[must_use]
    pub fn with_served_releases(
        mut self,
        releases: Arc<dyn catalog_application::ports::ServedReleases>,
    ) -> Self {
        self.append_map_edit = self.append_map_edit.with_releases(releases);
        self
    }

    /// Whether this deployment may publish the v2 runtime manifest.
    #[must_use]
    pub const fn runtime_manifest_publication(&self) -> RuntimeManifestPublicationCapability {
        self.runtime_manifest_publication
    }

    fn from_pool(
        pool: sqlx::PgPool,
        database_max_connections: u32,
        identity_authorization: Arc<dyn IdentityAuthorization>,
    ) -> Self {
        let normalization_uow = Arc::new(PgNormalizationUnitOfWork::new(pool.clone()));
        Self::from_pool_with_normalization_uow(
            pool,
            database_max_connections,
            normalization_uow,
            identity_authorization,
        )
    }

    fn from_pool_with_normalization_uow(
        pool: sqlx::PgPool,
        database_max_connections: u32,
        normalization_uow: Arc<dyn NormalizationUnitOfWork>,
        identity_authorization: Arc<dyn IdentityAuthorization>,
    ) -> Self {
        let lakehouse_uow = Arc::new(PgLakehouseRegistryUnitOfWork::new(pool.clone()));
        Self::from_pool_with_units_of_work(
            pool,
            database_max_connections,
            normalization_uow,
            lakehouse_uow,
            identity_authorization,
        )
    }

    fn from_pool_with_units_of_work(
        pool: sqlx::PgPool,
        database_max_connections: u32,
        normalization_uow: Arc<dyn NormalizationUnitOfWork>,
        lakehouse_uow: Arc<dyn LakehouseRegistryUnitOfWork>,
        identity_authorization: Arc<dyn IdentityAuthorization>,
    ) -> Self {
        // Catalog mutations and matching outbox writes share one transaction boundary.
        let catalog_repo = Arc::new(PgCatalogRepository::new(pool.clone()));
        // Fail closed like publication below: without a configured store an edit is refused,
        // never silently dropped. An edit is pinned to the release the runtime manifest names
        // for its unit (root ADR-0621 §3).
        let append_map_edit = AppendMapEdit::new(
            Arc::new(UnconfiguredMapEditStore),
            Arc::new(RuntimeManifestReleases::new(catalog_repo.clone())),
        );
        let industrial_complex_gold_pointer_reader =
            Arc::new(PgIndustrialComplexGoldPointerReader::new(pool.clone()));
        let catalog_uow = Arc::new(PgCatalogUnitOfWork::new(pool.clone()));
        let register_complex = RegisterIndustrialComplex::new(catalog_uow.clone());
        let update_complex = UpdateIndustrialComplex::new(catalog_uow.clone());
        let archive_complex = ArchiveIndustrialComplex::new(catalog_uow);
        let lakehouse_batch_audit = Arc::new(PgLakehouseBatchRunAudit::new(pool.clone()));
        let record_lakehouse_batch_run = RecordLakehouseBatchRun::new(lakehouse_batch_audit);
        let register_lakehouse_object_artifact =
            RegisterLakehouseObjectArtifact::new(lakehouse_uow);
        let submit_normalization_proposal =
            SubmitNormalizationProposal::new(normalization_uow.clone());
        let review_normalization_proposal =
            ReviewNormalizationProposal::new(normalization_uow.clone());
        let apply_normalization_proposal =
            ApplyNormalizationProposal::new(normalization_uow.clone());
        let rollback_normalization_application =
            RollbackNormalizationApplication::new(normalization_uow);
        let lineage_stewardship = Arc::new(PgLineageStewardshipStore::new(pool.clone()));
        // The host's switch directory where the host runs the jobs; on AWS the ledger itself, whose
        // run-now rows the AWS Dagster's sensor reads (root ADR-0282 2026-12-11 addendum). Fail
        // closed like the map edit store: with neither, a request is refused before the ledger
        // records it (root ADR-0282 §3).
        let given =
            |name: &str| crate::environment::lookup(name).filter(|value| !value.trim().is_empty());
        let switches: Arc<dyn JobSwitchBoard> = match given(JOB_SWITCHES_DIR_ENV) {
            Some(dir) => Arc::new(FileJobSwitchBoard::new(dir.into())),
            None if given(RUN_NOW_BY_LEDGER_ENV).as_deref() == Some("true") => {
                Arc::new(LedgerJobSwitchBoard)
            }
            None => Arc::new(UnconfiguredJobSwitchBoard),
        };
        let record_operator_action = RecordOperatorAction::new(
            Arc::new(PgOperatorActionLedger::new(pool.clone())),
            switches,
        );
        let verify_real_estate_broker = VerifyRealEstateBroker::new(
            Arc::new(PgRealEstateBrokerRoster::new(pool.clone())),
            None,
        );
        let audit_events = Arc::new(PgAuditEventStore::new(pool.clone()));

        Self {
            database_pool: pool,
            database_max_connections,
            http_metrics: ApiHttpMetrics::default(),
            catalog_repo,
            industrial_complex_gold_pointer_reader,
            register_complex,
            update_complex,
            archive_complex,
            append_map_edit,
            record_lakehouse_batch_run,
            register_lakehouse_object_artifact,
            submit_normalization_proposal,
            review_normalization_proposal,
            apply_normalization_proposal,
            rollback_normalization_application,
            lineage_stewardship,
            record_operator_action,
            audit_events,
            verify_real_estate_broker,
            identity_authorization,
            // Fail closed. Only a deployment that says so turns publication on, so a test
            // harness or a forgotten variable can never publish.
            runtime_manifest_publication: RuntimeManifestPublicationCapability::disabled(),
        }
    }

    pub async fn database_ready(&self) -> bool {
        tokio::time::timeout(
            Duration::from_millis(500),
            sqlx::query_scalar::<_, i32>("SELECT 1::int4").fetch_one(&self.database_pool),
        )
        .await
        .is_ok_and(|result| result.is_ok())
    }

    /// Whether the running database holds every migration this binary shipped with.
    ///
    /// `database_ready` asks "can I reach you", and for six weeks that was the only question
    /// anyone asked: the deployment host sat at 4 of 33 migrations, every `catalog.*` table was
    /// absent, and `SELECT 1` succeeded the whole time — so `/readyz` said ready, the container
    /// healthcheck passed, and the `FoundationPlatformApiDatabaseUnavailable` alert never fired
    /// while the API answered 500 (root ADR-0071). This is the question that would have caught it
    /// on day one: applied < shipped is not ready.
    ///
    /// Asked through `sqlx`'s own `Migrate` machinery rather than by querying its ledger table,
    /// so this cannot drift from how the migrator itself records an application.
    pub async fn schema_ready(&self) -> SchemaReadiness {
        probe_schema(&self.database_pool).await
    }

    pub fn database_pool_metric(&self) -> ApiDatabasePoolMetric {
        ApiDatabasePoolMetric {
            pool_size: self.database_pool.size(),
            idle_connections: self.database_pool.num_idle(),
            max_connections: self.database_max_connections,
        }
    }

    pub fn record_http_request(
        &self,
        method: &str,
        route: &str,
        status: u16,
        duration_seconds: f64,
    ) {
        self.http_metrics
            .record_http_request(method, route, status, duration_seconds);
    }

    pub fn record_overload_rejection(&self, reason: &str) {
        self.http_metrics.record_overload_rejection(reason);
    }

    /// The HTTP metrics in the Prometheus text format, `# HELP` and `# TYPE` lines included.
    pub fn http_metrics_text(&self) -> String {
        self.http_metrics.render()
    }

    pub async fn latest_lakehouse_batch_run_metrics(&self) -> Vec<LakehouseBatchRunMetric> {
        let query =
            sqlx::query_as::<_, LakehouseBatchRunMetricRow>(LAKEHOUSE_BATCH_RUN_METRICS_SQL)
                .fetch_all(&self.database_pool);

        match tokio::time::timeout(Duration::from_millis(500), query).await {
            Ok(Ok(rows)) => rows
                .into_iter()
                .map(LakehouseBatchRunMetric::from)
                .collect(),
            Ok(Err(error)) => {
                tracing::warn!(%error, "metric query failed: lakehouse batch runs");
                Vec::new()
            }
            Err(_) => Vec::new(),
        }
    }

    pub async fn latest_ingestion_run_metrics(&self) -> Vec<IngestionRunMetric> {
        let query = sqlx::query_as::<_, IngestionRunMetricRow>(INGESTION_RUN_METRICS_SQL)
            .fetch_all(&self.database_pool);

        match tokio::time::timeout(Duration::from_millis(500), query).await {
            Ok(Ok(rows)) => rows.into_iter().map(IngestionRunMetric::from).collect(),
            Ok(Err(error)) => {
                tracing::warn!(%error, "metric query failed: ingestion runs");
                Vec::new()
            }
            Err(_) => Vec::new(),
        }
    }

    pub async fn outbox_queue_metrics(&self) -> Vec<OutboxQueueMetric> {
        let query = sqlx::query_as::<_, OutboxQueueMetricRow>(OUTBOX_QUEUE_METRICS_SQL)
            .fetch_all(&self.database_pool);

        match tokio::time::timeout(Duration::from_millis(500), query).await {
            Ok(Ok(rows)) => rows.into_iter().map(OutboxQueueMetric::from).collect(),
            Ok(Err(error)) => {
                tracing::warn!(%error, "metric query failed: outbox queues");
                Vec::new()
            }
            Err(_) => Vec::new(),
        }
    }
}

/// The metric queries `/metrics` runs, public so the schema test proves each one against the
/// migrated database (`tests/metrics_queries_match_schema.rs`, root ADR-0443). A query that names a
/// column the schema lacks fails there, not silently at run time: the ingestion query read
/// `bronze_object.payload_size_bytes` (the column is `size_bytes`) from its first day, every
/// scrape returned no rows, and the three ingestion alerts could never fire (2026-11-07 readiness sweep).
pub const LAKEHOUSE_BATCH_RUN_METRICS_SQL: &str = "SELECT DISTINCT ON (contract)
                    contract,
                    EXTRACT(EPOCH FROM created_at)::BIGINT AS created_at_unix_seconds,
                    EXTRACT(EPOCH FROM recorded_at)::BIGINT AS recorded_at_unix_seconds,
                    row_count
             FROM catalog.lakehouse_batch_run
             WHERE source_snapshot_truncated = false
               AND persisted_row_count = row_count
               AND write_disposition <> 'validate_only'
             ORDER BY contract ASC, created_at DESC, recorded_at DESC, id DESC";

pub const INGESTION_RUN_METRICS_SQL: &str = "SELECT DISTINCT ON (source.slug)
                    source.slug AS source_slug,
                    run.status,
                    EXTRACT(EPOCH FROM run.finished_at)::BIGINT AS finished_at_unix_seconds,
                    EXTRACT(EPOCH FROM (run.finished_at - run.started_at))::BIGINT AS duration_seconds,
                    run.logical_records_seen,
                    run.objects_written,
                    COALESCE(object_stats.raw_response_size_bytes, 0)::BIGINT AS raw_response_size_bytes
             FROM catalog.ingestion_run run
             JOIN catalog.source_catalog source
               ON source.id = run.source_catalog_id
             LEFT JOIN (
                 SELECT ingestion_run_id,
                        COALESCE(SUM(size_bytes), 0)::BIGINT AS raw_response_size_bytes
                 FROM catalog.bronze_object
                 GROUP BY ingestion_run_id
             ) object_stats
               ON object_stats.ingestion_run_id = run.id
             WHERE run.finished_at IS NOT NULL
             ORDER BY source.slug ASC, run.finished_at DESC, run.started_at DESC, run.id DESC";

pub const OUTBOX_QUEUE_METRICS_SQL: &str = "SELECT scope,
                    COUNT(*) FILTER (WHERE published_at IS NULL)::BIGINT AS pending_event_count,
                    COUNT(*) FILTER (
                        WHERE published_at IS NULL
                          AND retry_count > 0
                    )::BIGINT AS retry_event_count,
                    COALESCE(
                        EXTRACT(EPOCH FROM (
                            now() - MIN(occurred_at) FILTER (WHERE published_at IS NULL)
                        ))::BIGINT,
                        0
                    ) AS oldest_pending_age_seconds
             FROM (
                 SELECT 'catalog' AS scope, published_at, retry_count, occurred_at
                 FROM catalog.outbox_event
             ) outbox
             GROUP BY scope
             ORDER BY scope ASC";

/// Every metric query by name, for the schema test.
pub const METRICS_QUERIES: [(&str, &str); 3] = [
    ("lakehouse batch runs", LAKEHOUSE_BATCH_RUN_METRICS_SQL),
    ("ingestion runs", INGESTION_RUN_METRICS_SQL),
    ("outbox queues", OUTBOX_QUEUE_METRICS_SQL),
];

#[cfg(test)]
fn test_database_url() -> String {
    crate::environment::lookup("DATABASE_URL")
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| "postgres://localhost/foundation_platform_dev".to_owned())
}

fn required_var(
    lookup: &impl Fn(&str) -> Option<String>,
    key: &'static str,
) -> anyhow::Result<String> {
    let raw = lookup(key).ok_or_else(|| anyhow::anyhow!("{key} must be set"))?;
    let value = raw.trim();
    if value.is_empty() {
        Err(anyhow::anyhow!("{key} must not be empty"))
    } else {
        Ok(value.to_owned())
    }
}

fn optional_positive_u32_var(
    lookup: &impl Fn(&str) -> Option<String>,
    key: &'static str,
    default: u32,
) -> anyhow::Result<u32> {
    let Some(raw) = lookup(key) else {
        return Ok(default);
    };
    let value = raw.trim();
    if value.is_empty() {
        return Err(anyhow::anyhow!("{key} must not be empty"));
    }
    let parsed = value
        .parse::<u32>()
        .map_err(|_| anyhow::anyhow!("{key} must be a positive integer"))?;
    if parsed == 0 {
        return Err(anyhow::anyhow!("{key} must be positive"));
    }
    Ok(parsed)
}

fn optional_positive_u64_var(
    lookup: &impl Fn(&str) -> Option<String>,
    key: &'static str,
    default: u64,
) -> anyhow::Result<u64> {
    let Some(raw) = lookup(key) else {
        return Ok(default);
    };
    let value = raw.trim();
    if value.is_empty() {
        return Err(anyhow::anyhow!("{key} must not be empty"));
    }
    let parsed = value
        .parse::<u64>()
        .map_err(|_| anyhow::anyhow!("{key} must be a positive integer"))?;
    if parsed == 0 {
        return Err(anyhow::anyhow!("{key} must be positive"));
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::time::Duration;

    use super::{identity_network_request_timeout, AppConfig};
    use crate::traffic::TrafficConfig;

    fn vars(entries: &[(&str, &str)]) -> BTreeMap<String, String> {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect()
    }

    /// The variables `AppConfig::from_vars` refuses to run without. Tests that are about one
    /// optional switch should not restate them, or the switch under test gets lost in the noise.
    fn required_config_vars() -> Vec<(&'static str, &'static str)> {
        vec![
            (
                "DATABASE_URL",
                "postgres://foundation_platform:secret@localhost:15434/foundation_platform",
            ),
            ("IDENTITY_API_BASE_URL", "https://identity.example.test"),
            ("ZITADEL_ISSUER_URL", "https://issuer.example.test"),
            (
                foundation_shared_kernel::settings::names::ZITADEL_AUDIENCE,
                "foundation-api",
            ),
        ]
    }

    #[test]
    fn identity_network_calls_leave_budget_for_two_policy_attempts() -> anyhow::Result<()> {
        let authorization_timeout = Duration::from_secs(2);
        let request_timeout = identity_network_request_timeout(authorization_timeout)?;

        assert_eq!(request_timeout, Duration::from_millis(400));
        assert!(request_timeout * 4 < authorization_timeout);
        Ok(())
    }

    #[test]
    fn app_config_requires_database_url() -> anyhow::Result<()> {
        let vars = vars(&[("ZITADEL_ISSUER_URL", "https://issuer.example.test")]);

        let Err(error) = AppConfig::from_vars(|key| vars.get(key).cloned()) else {
            return Err(anyhow::anyhow!("DATABASE_URL should be required"));
        };

        assert!(error.to_string().contains("DATABASE_URL"));
        Ok(())
    }

    #[test]
    fn app_config_requires_zitadel_issuer_url() -> anyhow::Result<()> {
        let vars = vars(&[
            (
                "DATABASE_URL",
                "postgres://foundation_platform:secret@localhost:15434/foundation_platform",
            ),
            ("IDENTITY_API_BASE_URL", "https://identity.example.test"),
        ]);

        let Err(error) = AppConfig::from_vars(|key| vars.get(key).cloned()) else {
            return Err(anyhow::anyhow!("ZITADEL_ISSUER_URL should be required"));
        };

        assert!(error.to_string().contains("ZITADEL_ISSUER_URL"));
        Ok(())
    }

    #[test]
    fn app_config_requires_zitadel_audience() -> anyhow::Result<()> {
        let vars = vars(&[
            (
                "DATABASE_URL",
                "postgres://foundation_platform:secret@localhost:15434/foundation_platform",
            ),
            ("IDENTITY_API_BASE_URL", "https://identity.example.test"),
            ("ZITADEL_ISSUER_URL", "https://issuer.example.test"),
        ]);

        let Err(error) = AppConfig::from_vars(|key| vars.get(key).cloned()) else {
            return Err(anyhow::anyhow!(
                "FOUNDATION_PLATFORM_ZITADEL_AUDIENCE should be required"
            ));
        };

        assert!(error
            .to_string()
            .contains(foundation_shared_kernel::settings::names::ZITADEL_AUDIENCE));
        Ok(())
    }

    #[test]
    fn app_config_trims_required_values() -> anyhow::Result<()> {
        let vars = vars(&[
            (
                "DATABASE_URL",
                " postgres://foundation_platform:secret@localhost:15434/foundation_platform ",
            ),
            ("IDENTITY_API_BASE_URL", " https://identity.example.test "),
            ("ZITADEL_ISSUER_URL", " https://issuer.example.test "),
            (
                foundation_shared_kernel::settings::names::ZITADEL_AUDIENCE,
                " foundation-api ",
            ),
        ]);

        let config = AppConfig::from_vars(|key| vars.get(key).cloned())?;

        assert_eq!(
            config.database_url,
            "postgres://foundation_platform:secret@localhost:15434/foundation_platform"
        );
        assert_eq!(config.zitadel_issuer_url, "https://issuer.example.test");
        assert_eq!(
            config.identity_api_base_url,
            "https://identity.example.test"
        );
        assert_eq!(config.zitadel_audience, "foundation-api");
        Ok(())
    }

    /// The switch was read with `std::env::var` inside the request handler, so it could not be
    /// exercised without mutating the process environment. Through the injected lookup the
    /// deployment decision is an ordinary value with ordinary tests.
    #[test]
    fn runtime_manifest_publication_defaults_to_disabled_when_unset() -> anyhow::Result<()> {
        let vars = vars(&required_config_vars());

        let config = AppConfig::from_vars(|key| vars.get(key).cloned())?;

        assert!(!config.runtime_manifest_publication.is_enabled());
        Ok(())
    }

    #[test]
    fn runtime_manifest_publication_accepts_the_deployment_truthy_spellings() -> anyhow::Result<()>
    {
        for spelling in ["1", "true", "TRUE", "yes", "on", " true "] {
            let mut pairs = required_config_vars();
            pairs.push(("FOUNDATION_TILE_RUNTIME_MANIFEST_V2_ENABLED", spelling));
            let vars = vars(&pairs);

            let config = AppConfig::from_vars(|key| vars.get(key).cloned())?;

            assert!(
                config.runtime_manifest_publication.is_enabled(),
                "{spelling:?} should enable publication"
            );
        }
        Ok(())
    }

    /// Anything unrecognised is disabled. A publication capability that treated a typo as consent
    /// would publish from an environment that never said yes.
    #[test]
    fn runtime_manifest_publication_treats_unrecognised_values_as_disabled() -> anyhow::Result<()> {
        for spelling in ["", " ", "0", "false", "no", "off", "enabled", "ture"] {
            let mut pairs = required_config_vars();
            pairs.push(("FOUNDATION_TILE_RUNTIME_MANIFEST_V2_ENABLED", spelling));
            let vars = vars(&pairs);

            let config = AppConfig::from_vars(|key| vars.get(key).cloned())?;

            assert!(
                !config.runtime_manifest_publication.is_enabled(),
                "{spelling:?} must not enable publication"
            );
        }
        Ok(())
    }

    #[test]
    fn app_config_parses_database_budget_defaults() -> anyhow::Result<()> {
        let vars = vars(&[
            (
                "DATABASE_URL",
                "postgres://foundation_platform:secret@localhost:15434/foundation_platform",
            ),
            ("IDENTITY_API_BASE_URL", "https://identity.example.test"),
            ("ZITADEL_ISSUER_URL", "https://issuer.example.test"),
            (
                foundation_shared_kernel::settings::names::ZITADEL_AUDIENCE,
                "foundation-api",
            ),
        ]);

        let config = AppConfig::from_vars(|key| vars.get(key).cloned())?;

        assert_eq!(config.database.max_connections, 8);
        assert_eq!(config.database.min_connections, 1);
        assert_eq!(config.database.acquire_timeout_ms, 500);
        assert_eq!(config.database.startup_timeout_ms, 90_000);
        assert_eq!(config.database.statement_timeout_ms, 2500);
        assert_eq!(config.database.idle_timeout_seconds, 300);
        Ok(())
    }

    #[test]
    fn identity_dependency_budget_must_be_strictly_smaller_than_http_budget() -> anyhow::Result<()>
    {
        let vars = vars(&[
            (
                "DATABASE_URL",
                "postgres://foundation_api:secret@localhost:15434/foundation",
            ),
            ("IDENTITY_API_BASE_URL", "https://identity.example.test"),
            ("ZITADEL_ISSUER_URL", "https://issuer.example.test"),
            (
                foundation_shared_kernel::settings::names::ZITADEL_AUDIENCE,
                "foundation-api",
            ),
            (
                foundation_shared_kernel::settings::names::IDENTITY_AUTHORIZATION_TIMEOUT_MS,
                "1000",
            ),
        ]);
        let config = AppConfig::from_vars(|key| vars.get(key).cloned())?;

        assert!(config
            .validate_identity_authorization_budget(TrafficConfig {
                request_timeout_ms: 1001,
                ..TrafficConfig::default()
            })
            .is_ok());
        let error = match config.validate_identity_authorization_budget(TrafficConfig {
            request_timeout_ms: 1000,
            ..TrafficConfig::default()
        }) {
            Ok(()) => anyhow::bail!("equal Identity and HTTP budgets must fail validation"),
            Err(error) => error,
        };
        assert!(error.to_string().contains(
            foundation_shared_kernel::settings::names::IDENTITY_AUTHORIZATION_TIMEOUT_MS
        ));
        Ok(())
    }

    #[test]
    fn app_config_parses_database_budget_overrides() -> anyhow::Result<()> {
        let vars = vars(&[
            (
                "DATABASE_URL",
                "postgres://foundation_platform:secret@localhost:15434/foundation_platform",
            ),
            ("IDENTITY_API_BASE_URL", "https://identity.example.test"),
            ("ZITADEL_ISSUER_URL", "https://issuer.example.test"),
            (
                foundation_shared_kernel::settings::names::ZITADEL_AUDIENCE,
                "foundation-api",
            ),
            (
                foundation_shared_kernel::settings::names::DB_MAX_CONNECTIONS,
                "12",
            ),
            (
                foundation_shared_kernel::settings::names::DB_MIN_CONNECTIONS,
                "2",
            ),
            (
                foundation_shared_kernel::settings::names::DB_ACQUIRE_TIMEOUT_MS,
                "750",
            ),
            (
                foundation_shared_kernel::settings::names::DB_STARTUP_TIMEOUT_MS,
                "30000",
            ),
            (
                foundation_shared_kernel::settings::names::DB_STATEMENT_TIMEOUT_MS,
                "3000",
            ),
            (
                foundation_shared_kernel::settings::names::DB_IDLE_TIMEOUT_SECONDS,
                "120",
            ),
        ]);

        let config = AppConfig::from_vars(|key| vars.get(key).cloned())?;

        assert_eq!(config.database.max_connections, 12);
        assert_eq!(config.database.min_connections, 2);
        assert_eq!(config.database.acquire_timeout_ms, 750);
        assert_eq!(config.database.startup_timeout_ms, 30_000);
        assert_eq!(config.database.statement_timeout_ms, 3000);
        assert_eq!(config.database.idle_timeout_seconds, 120);
        Ok(())
    }

    #[test]
    fn app_config_rejects_invalid_database_budget() -> anyhow::Result<()> {
        let vars = vars(&[
            (
                "DATABASE_URL",
                "postgres://foundation_platform:secret@localhost:15434/foundation_platform",
            ),
            ("ZITADEL_ISSUER_URL", "https://issuer.example.test"),
            (
                foundation_shared_kernel::settings::names::DB_MAX_CONNECTIONS,
                "2",
            ),
            (
                foundation_shared_kernel::settings::names::DB_MIN_CONNECTIONS,
                "3",
            ),
        ]);

        let Err(error) = AppConfig::from_vars(|key| vars.get(key).cloned()) else {
            return Err(anyhow::anyhow!("min > max should be rejected"));
        };

        assert!(error
            .to_string()
            .contains(foundation_shared_kernel::settings::names::DB_MIN_CONNECTIONS));
        Ok(())
    }
}
