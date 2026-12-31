//! What every handler has.

use std::sync::Arc;

use axum::extract::FromRef;
use catalog_application::{
    ports::{AuditEventStore, MapEditStore},
    AppendMapEdit, RecordOperatorAction, RuntimeManifestReleases,
};
use catalog_infrastructure::{PgAuditEventStore, PgCatalogRepository, PgOperatorActionLedger};
use lakehouse_application::ports::IndustrialComplexGoldPointerReader;
use lakehouse_infrastructure::PgIndustrialComplexGoldPointerReader;
use service_shell::Behind;
use sqlx::PgPool;
use stewardship_application::LineageStewardshipStore;
use stewardship_infrastructure::PgLineageStewardshipStore;

use crate::{
    map_edit_http_store::UnconfiguredMapEditStore, release::Release, staff_accounts::StaffAccounts,
};

/// What every handler has.
#[derive(Clone)]
pub struct AppState {
    /// The database.
    pub pool: PgPool,
    /// What the release ships.
    pub release: Arc<Release>,
    /// The industrial complexes.
    pub catalog_repo: Arc<PgCatalogRepository>,
    /// Where each complex's served documents are.
    pub industrial_complex_gold_pointer_reader: Arc<dyn IndustrialComplexGoldPointerReader>,
    /// The map edits.
    pub append_map_edit: AppendMapEdit,
    /// Review items, claims, decisions and approvals of parcel lineage.
    pub lineage_stewardship: Arc<dyn LineageStewardshipStore>,
    /// Run-now requests of the AWS lanes, into the append-only ledger: the AWS Dagster's sensor `operator_run_now`
    /// starts what its row asks.
    pub record_operator_action: RecordOperatorAction,
    /// The audit chain of every change to the platform.
    pub audit_events: Arc<dyn AuditEventStore>,
    /// Who works here and what each may do.
    pub staff_accounts: Arc<StaffAccounts>,
}

impl<D> FromRef<Behind<D, Self>> for AppState {
    fn from_ref(behind: &Behind<D, Self>) -> Self {
        behind.state.clone()
    }
}

impl AppState {
    /// The state over `pool`. It refuses every map edit until [`Self::with_map_edit_store`] names where they go; an edit
    /// is pinned to the release the runtime manifest names for its unit.
    pub fn new(pool: PgPool, release: Release, staff_accounts: Arc<StaffAccounts>) -> Self {
        let catalog_repo = Arc::new(PgCatalogRepository::new(pool.clone()));
        Self {
            release: Arc::new(release),
            append_map_edit: AppendMapEdit::new(
                Arc::new(UnconfiguredMapEditStore),
                Arc::new(RuntimeManifestReleases::new(catalog_repo.clone())),
            ),
            catalog_repo,
            industrial_complex_gold_pointer_reader: Arc::new(
                PgIndustrialComplexGoldPointerReader::new(pool.clone()),
            ),
            lineage_stewardship: Arc::new(PgLineageStewardshipStore::new(pool.clone())),
            record_operator_action: RecordOperatorAction::new(Arc::new(
                PgOperatorActionLedger::new(pool.clone()),
            )),
            audit_events: Arc::new(PgAuditEventStore::new(pool.clone())),
            staff_accounts,
            pool,
        }
    }

    /// Sends map edits to `store`.
    #[must_use]
    pub fn with_map_edit_store(mut self, store: Arc<dyn MapEditStore>) -> Self {
        self.append_map_edit = self.append_map_edit.with_store(store);
        self
    }
}

/// What the staff data status reads (`routes/data_catalog/data_status.rs`): Dagster's one judged row.
pub const DATA_STATUS_SQL: &str = "SELECT judged_at, document FROM catalog.data_status";

/// Each source's newest object, and the newest day a provider said its data is of: a day taken from when we asked is not
/// one.
pub const NEWEST_DELIVERY_SQL: &str = "SELECT source.slug, max(object.collected_at) AS newest_at,
            max(object.snapshot_date) FILTER (WHERE object.snapshot_basis IN
                ('provider_snapshot_date', 'provider_file_period', 'provider_updated_at')) AS as_of
     FROM catalog.bronze_object AS object
     JOIN catalog.source_catalog AS source ON source.id = object.source_catalog_id
     GROUP BY source.slug";

/// Both by name, public so the schema test runs each on the migrated database.
pub const DATA_STATUS_QUERIES: [(&str, &str); 2] = [
    ("data status", DATA_STATUS_SQL),
    ("newest delivery", NEWEST_DELIVERY_SQL),
];

#[cfg(test)]
pub use testing::MemoryAuditStore;

#[cfg(test)]
mod testing {
    use catalog_application::ports::{
        AuditAppend, AuditDigest, AuditEvent, AuditEventFilter, AuditExport, AuditImportStatus,
        AuditStoreError, OperatorActionLedger, ServedReleases,
    };

    use super::{
        AppState, Arc, AuditEventStore, LineageStewardshipStore, PgPool, RecordOperatorAction,
        Release, StaffAccounts,
    };

    /// The audit record route tests write to: appends are kept, reads answer nothing.
    #[derive(Default)]
    pub struct MemoryAuditStore {
        pub appended: std::sync::Mutex<Vec<AuditAppend>>,
    }

    #[async_trait::async_trait]
    impl AuditEventStore for MemoryAuditStore {
        async fn page(&self, _: &AuditEventFilter) -> Result<Vec<AuditEvent>, AuditStoreError> {
            Ok(Vec::new())
        }

        async fn append(&self, event: &AuditAppend) -> Result<Option<i64>, AuditStoreError> {
            let mut appended = self
                .appended
                .lock()
                .map_err(|_| AuditStoreError::Unavailable("poisoned".to_owned()))?;
            appended.push(event.clone());
            Ok(i64::try_from(appended.len()).ok())
        }

        async fn import_status(&self) -> Result<Vec<AuditImportStatus>, AuditStoreError> {
            Ok(Vec::new())
        }

        async fn export(
            &self,
            _: &AuditEventFilter,
            _: u32,
        ) -> Result<AuditExport, AuditStoreError> {
            Ok(AuditExport {
                events: Vec::new(),
                cursor: "1:1:".to_owned(),
                digests: Vec::new(),
                uncovered: 0,
            })
        }

        async fn latest_digest(&self) -> Result<Option<AuditDigest>, AuditStoreError> {
            Ok(None)
        }
    }

    impl AppState {
        /// The state over a database nobody connects to, its audit events kept in memory.
        pub fn for_test() -> anyhow::Result<Self> {
            let pool = PgPool::connect_lazy("postgres://localhost/synthetic")?;
            let staff_accounts = StaffAccounts::for_test("http://127.0.0.1:1")?;
            let mut state = Self::new(pool, Release::read(None, None)?, Arc::new(staff_accounts));
            state.audit_events = Arc::new(MemoryAuditStore::default());
            Ok(state)
        }

        #[must_use]
        pub fn with_lineage_stewardship_store(
            mut self,
            store: Arc<dyn LineageStewardshipStore>,
        ) -> Self {
            self.lineage_stewardship = store;
            self
        }

        #[must_use]
        pub fn with_operator_action_ledger(
            mut self,
            ledger: Arc<dyn OperatorActionLedger>,
        ) -> Self {
            self.record_operator_action = RecordOperatorAction::new(ledger);
            self
        }

        #[must_use]
        pub fn with_audit_event_store(mut self, store: Arc<dyn AuditEventStore>) -> Self {
            self.audit_events = store;
            self
        }

        /// Pins edits to the releases this names instead of the catalog's runtime manifest.
        #[must_use]
        pub fn with_served_releases(mut self, releases: Arc<dyn ServedReleases>) -> Self {
            self.append_map_edit = self.append_map_edit.with_releases(releases);
            self
        }
    }
}
