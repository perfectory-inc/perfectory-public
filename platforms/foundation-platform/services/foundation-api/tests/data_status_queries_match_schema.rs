//! The query the console's data status reads is accepted by the migrated schema.
//!
//! What real incident does failing this prevent? A query named a column that its table does not have, and from its first
//! day the console showed no collection (2026-11-07 readiness sweep).
//! PostgreSQL resolves every column when it parses a query, so running it on the empty production
//! database, as the role the API logs in as, is enough to refuse a wrong name or a missing grant in CI.

use foundation_api::DATA_STATUS_SQL;
use foundation_disposable_database::{login, run_in_production_database, TestResult};

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_query_runs_on_the_migrated_schema() -> TestResult {
    run_in_production_database("data_status_query_schema", |admin| async move {
        let pool = login(&admin, "foundation_staff").await?;
        sqlx::query(DATA_STATUS_SQL).fetch_all(&pool).await?;
        Ok(())
    })
    .await
}
