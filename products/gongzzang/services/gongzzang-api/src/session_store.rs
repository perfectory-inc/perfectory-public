//! The expired rows of the tables the web's sessions and this API's limits live in (migration
//! `..._sessions_tokens_locks_and_rate_windows_live_in_postgres`), `audit_log`'s months (migration
//! `..._audit_log_is_kept_by_month`) and the closed listing reports past their retention (migration
//! `..._a_closed_listing_report_leaves_after_its_retention`). Every reader already treats an expired row as absent; a
//! month of `audit_log` leaves whole once the retention is past it, and the months ahead exist before a row needs them.

use std::time::Duration;

use sqlx::PgPool;

const EVERY: Duration = Duration::from_secs(600);
const TABLES: [&str; 4] = [
    "web_session",
    "denied_token",
    "single_flight_lock",
    "rate_limit_window",
];

/// Makes this month's and the next two months' `audit_log` partitions and drops the months past retention.
/// Returns how many months it dropped. The days are the database's own (`audit_log_keep_days()`, which the
/// rollout sets from the retention contract as the migrator): this API cannot shorten them.
///
/// # Errors
///
/// The database's error.
pub async fn keep_audit_months(pool: &PgPool) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar("SELECT audit_log_keep_months()")
        .fetch_one(pool)
        .await
}

/// Deletes the listing reports closed longer ago than their retention, with their status history. Returns how many.
/// The days are the database's own (`listing_report_keep_days()`, set by the rollout from the retention contract's
/// `dispute_record`): this API cannot shorten them, and a report still open is never deleted.
///
/// # Errors
///
/// The database's error.
pub async fn end_closed_reports(pool: &PgPool) -> Result<i32, sqlx::Error> {
    sqlx::query_scalar("SELECT listing_reports_past_retention()")
        .fetch_one(pool)
        .await
}

/// Every [`EVERY`], for as long as the process runs: deletes every expired row of [`TABLES`], keeps
/// `audit_log`'s months ([`keep_audit_months`]) and ends the closed reports past retention ([`end_closed_reports`]).
/// A failed pass is logged and the next one tries again.
pub async fn sweep_expired(pool: PgPool) {
    let mut every = tokio::time::interval(EVERY);
    loop {
        every.tick().await;
        for table in TABLES {
            let sql = format!("DELETE FROM {table} WHERE expires_at <= now()");
            if let Err(error) = sqlx::query(&sql).execute(&pool).await {
                tracing::warn!(error = %error, table, "expired session rows were not swept");
            }
        }
        match keep_audit_months(&pool).await {
            Ok(0) => {}
            Ok(dropped) => tracing::info!(dropped, "audit_log months past retention dropped"),
            Err(error) => tracing::warn!(error = %error, "audit_log months were not kept"),
        }
        match end_closed_reports(&pool).await {
            Ok(0) => {}
            Ok(removed) => tracing::info!(removed, "closed listing reports past retention deleted"),
            Err(error) => tracing::warn!(error = %error, "closed listing reports were not ended"),
        }
    }
}
