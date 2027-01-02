//! Catalog infrastructure: `SQLx` repository, unit of work (atomic mutation),
//! ACL adapters.

pub mod audit_events;
pub mod operator_action_ledger;
mod row_map;
pub mod sqlx_repository;
pub mod unit_of_work;

pub use audit_events::PgAuditEventStore;
pub use operator_action_ledger::PgOperatorActionLedger;
pub use sqlx_repository::PgCatalogRepository;
pub use unit_of_work::{PgCatalogUnitOfWork, RELEASE_IS_LAKEHOUSE_MADE_SQL};
