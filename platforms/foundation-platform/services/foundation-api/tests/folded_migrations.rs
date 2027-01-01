//! A database made by the files one by one goes on with the file that folds them, and back.

use foundation_api::migrations::apply;
use foundation_disposable_database::{run_in_disposable_database, TestResult};
use sqlx::{
    migrate::{Migration, MigrationType},
    PgPool, SqlSafeStr as _,
};

fn file(version: i64, name: &'static str, sql: &'static str) -> Migration {
    Migration::new(
        version,
        name.into(),
        MigrationType::Simple,
        sql.into_sql_str(),
        false,
    )
}

/// The ledgers and how many files each says the database had.
async fn ledgers(pool: &PgPool) -> TestResult<Vec<(String, i64)>> {
    Ok(sqlx::query_as(
        "SELECT relname::text, (xpath('/row/n/text()', query_to_xml('SELECT count(*) AS n FROM public.' || relname, \
             false, true, '')))[1]::text::bigint \
         FROM pg_class WHERE relname ~ '^_sqlx_migrations(_[0-9]+)?$' AND relkind = 'r' ORDER BY relname COLLATE \"C\"",
    )
    .fetch_all(pool)
    .await?)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_folded_set_goes_on_from_its_files_and_back() -> TestResult {
    run_in_disposable_database("folded_migrations", |pool| async move {
        let one = file(1, "one", "CREATE TABLE one (id int)");
        let two = file(2, "two", "CREATE TABLE two (id int)");
        // Neither of these runs twice: a table there already refuses it.
        let folded = file(
            2,
            "baseline",
            "CREATE TABLE one (id int); CREATE TABLE two (id int)",
        );
        let three = file(3, "three", "CREATE TABLE three (id int)");

        apply(&pool, vec![one.clone()]).await?;
        let early = apply(&pool, vec![folded.clone(), three.clone()]).await;
        assert!(
            early.is_err(),
            "a database short of the baseline has not had it"
        );

        apply(&pool, vec![one.clone(), two.clone()]).await?;
        for _ in 0..2 {
            apply(&pool, vec![folded.clone(), three.clone()]).await?;
            apply(&pool, vec![one.clone(), two.clone()]).await?;
        }
        let ledger = |name: &str, files| (name.to_owned(), files);
        assert_eq!(
            ledgers(&pool).await?,
            [
                ledger("_sqlx_migrations", 2),
                ledger("_sqlx_migrations_2", 2)
            ]
        );

        let again = file(
            3,
            "baseline",
            "CREATE TABLE one (id int); CREATE TABLE three (id int)",
        );
        apply(
            &pool,
            vec![again, file(4, "four", "CREATE TABLE four (id int)")],
        )
        .await?;
        apply(&pool, vec![folded, three]).await?;
        assert_eq!(
            ledgers(&pool).await?.last(),
            Some(&ledger("_sqlx_migrations_3", 2))
        );
        Ok(())
    })
    .await?;
    run_in_disposable_database("folded_migrations_empty", |pool| async move {
        apply(
            &pool,
            vec![file(2, "baseline", "CREATE TABLE one (id int)")],
        )
        .await?;
        sqlx::query("SELECT FROM one").fetch_all(&pool).await?;
        Ok(())
    })
    .await
}
