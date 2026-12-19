//! The expired rows of the tables the web's sessions and this API's limits live in (migration
//! `..._sessions_tokens_locks_and_rate_windows_live_in_postgres`). Every reader already treats an expired row
//! as absent; this only keeps the tables small.

use std::time::Duration;

use sqlx::PgPool;

const EVERY: Duration = Duration::from_secs(600);
const TABLES: [&str; 4] = [
    "web_session",
    "denied_token",
    "single_flight_lock",
    "rate_limit_window",
];

/// Deletes every expired row of [`TABLES`] every [`EVERY`], for as long as the process runs. A failed pass is
/// logged and the next one tries again.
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
    }
}
