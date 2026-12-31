//! The one way to a service's database.
//!
//! A service, or a command of its image, says where and how many connections; what a connection is like is here once.
//! Each lives half an hour at most, and ten minutes unused, as sqlx has it.

use std::{str::FromStr as _, time::Duration};

use anyhow::Context as _;
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    PgPool,
};

/// The statements a connection keeps prepared, each in the database's memory: a busy connection of the listing service
/// held 42 MB with the 100 sqlx keeps, and holds 26 MB with these at the same cost a request.
const STATEMENTS: usize = 40;

/// The longest a request waits for a connection: less than it has ([`Limits`](crate::Limits)), so that it is told that
/// the service is busy.
const WAIT: Duration = Duration::from_secs(5);

/// At most `connections` to the database at `url`, one of them open.
///
/// # Errors
/// `url` does not read, or the database does not connect.
pub async fn store(url: &str, connections: u32) -> anyhow::Result<PgPool> {
    store_with(url, connections, &[]).await
}

/// [`store`], each connection with the database's settings of `session` too (`statement_timeout`): a command's, whose
/// work is no request's.
///
/// # Errors
/// As [`store`]'s.
#[expect(
    clippy::disallowed_methods,
    reason = "what every service calls instead"
)]
pub async fn store_with(
    url: &str,
    connections: u32,
    session: &[(&str, &str)],
) -> anyhow::Result<PgPool> {
    let program = std::env::current_exe().ok();
    let program = program.as_deref().and_then(std::path::Path::file_stem);
    let options = PgConnectOptions::from_str(url)
        .context("the database's address does not read")?
        // Whose connection it is, among the database's (`pg_stat_activity`).
        .application_name(&program.unwrap_or_default().to_string_lossy())
        .statement_cache_capacity(STATEMENTS)
        // The views of who is open cost so much on paper that PostgreSQL would compile each query, a second for a tile
        // that takes a fifth of one.
        .options([("jit", "off")])
        .options(session.iter().copied());
    PgPoolOptions::new()
        .max_connections(connections)
        .acquire_timeout(WAIT)
        .connect_with(options)
        .await
        .context("the database does not connect")
}
