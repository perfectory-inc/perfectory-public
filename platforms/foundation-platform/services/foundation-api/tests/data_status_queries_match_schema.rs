//! Every query the console's data status reads is accepted by the migrated schema.
//!
//! What real incident does failing this prevent? A query named a column of `catalog.bronze_object` that the table does
//! not have, and from its first day the console showed no collection (2026-11-07 readiness sweep).
//! PostgreSQL resolves every column when it parses a query, so running each one on the empty production
//! database, as the role the API logs in as, is enough to refuse a wrong name or a missing grant in CI.

use foundation_api::DATA_STATUS_QUERIES;
use foundation_disposable_database::{login, run_in_production_database, TestResult};

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn every_query_runs_on_the_migrated_schema() -> TestResult {
    run_in_production_database("data_status_queries_schema", |admin| async move {
        let pool = login(&admin, "foundation_staff").await?;
        for (name, sql) in DATA_STATUS_QUERIES {
            sqlx::query(sql).fetch_all(&pool).await.map_err(|error| {
                format!("the {name} query does not run on the migrated schema: {error}")
            })?;
        }
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_column_the_table_lacks_is_refused() -> TestResult {
    run_in_production_database("data_status_queries_refuse", |admin| async move {
        let pool = login(&admin, "foundation_staff").await?;
        let (_, newest) = DATA_STATUS_QUERIES
            .into_iter()
            .find(|(name, _)| *name == "newest delivery")
            .ok_or("no newest delivery query")?;
        let planted = newest.replace("object.collected_at", "object.collected_on");
        assert_ne!(
            planted, newest,
            "the planted query must differ from the real one"
        );
        assert!(
            sqlx::query(&planted).fetch_all(&pool).await.is_err(),
            "a query naming a column the schema lacks must fail, or this test proves nothing"
        );
        Ok(())
    })
    .await
}
