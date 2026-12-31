//! The publisher's Postgres pool, sized by `config/ledger-database.contract.json`: a run holds the
//! connections its database work uses, not sqlx's default of ten. Every collection lane's command makes its pool
//! here, so the run queue can count a lane's connections from the contract.

use std::sync::OnceLock;

use anyhow::Context as _;

use serde::Deserialize;
use sqlx::postgres::{PgPool, PgPoolOptions};

const LEDGER_DATABASE_CONTRACT: &str =
    include_str!("../../../../config/ledger-database.contract.json");

#[derive(Debug, Deserialize)]
struct LedgerDatabaseContract {
    schema_version: u64,
    publisher_pool: PublisherPool,
}

/// The contract's pool sizes.
#[derive(Debug, Deserialize)]
pub struct PublisherPool {
    /// A command whose database work runs one step at a time.
    pub sequential: u32,
    /// The most a command with database tasks side by side holds: its width plus one, up to this.
    pub concurrent_max: u32,
}

fn contract() -> anyhow::Result<&'static LedgerDatabaseContract> {
    static CONTRACT: OnceLock<Result<LedgerDatabaseContract, String>> = OnceLock::new();
    CONTRACT
        .get_or_init(|| {
            let contract: LedgerDatabaseContract =
                serde_json::from_str(LEDGER_DATABASE_CONTRACT)
                    .map_err(|error| format!("invalid ledger database contract: {error}"))?;
            let pool = &contract.publisher_pool;
            if contract.schema_version != 1 {
                return Err(format!(
                    "ledger database contract schema must be 1, got {}",
                    contract.schema_version
                ));
            }
            if pool.sequential < 1 || pool.concurrent_max < pool.sequential {
                return Err(format!(
                    "ledger database contract needs 1 <= sequential <= concurrent_max, got {} and {}",
                    pool.sequential, pool.concurrent_max
                ));
            }
            Ok(contract)
        })
        .as_ref()
        .map_err(|message| anyhow::anyhow!(message.clone()))
}

/// The contract's pool sizes, read once.
pub fn publisher_pool() -> anyhow::Result<&'static PublisherPool> {
    Ok(&contract()?.publisher_pool)
}

/// The connections a command with `width` database tasks side by side may hold: one a task and one more, at least
/// the sequential size and at most `concurrent_max`.
pub fn concurrent_connections(width: usize) -> anyhow::Result<u32> {
    let pool = publisher_pool()?;
    Ok(u32::try_from(width)
        .unwrap_or(u32::MAX)
        .saturating_add(1)
        .clamp(pool.sequential, pool.concurrent_max))
}

/// The ledger a command opens (`DATABASE_URL`).
///
/// Declared once for every command that reads it; optional to clap, because a dry run opens none, and
/// required by [`Self::url`].
#[derive(clap::Args, Clone, Debug, Default, Eq, PartialEq)]
pub struct LedgerDatabase {
    #[arg(long = "database-url", env = "DATABASE_URL", value_parser = foundation_shared_kernel::settings::non_blank, hide_env_values = true)]
    database_url: Option<String>,
}

impl LedgerDatabase {
    /// The URL, for a run that opens the ledger.
    ///
    /// # Errors
    /// Fails when `DATABASE_URL` is not set.
    pub fn url(&self) -> anyhow::Result<&str> {
        self.database_url
            .as_deref()
            .context("DATABASE_URL is required")
    }
}

/// The pool of a command whose database work runs one step at a time.
#[expect(clippy::disallowed_methods, reason = "what every run calls instead")]
pub async fn connect(url: &str) -> anyhow::Result<PgPool> {
    Ok(PgPoolOptions::new()
        .max_connections(publisher_pool()?.sequential)
        .connect(url)
        .await?)
}

/// The pool of a command that runs `width` database tasks side by side (`buffer_unordered(width)`).
#[expect(clippy::disallowed_methods, reason = "what every run calls instead")]
pub async fn connect_concurrent(url: &str, width: usize) -> anyhow::Result<PgPool> {
    Ok(PgPoolOptions::new()
        .max_connections(concurrent_connections(width)?)
        .connect(url)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_contract_sizes_the_pools() -> anyhow::Result<()> {
        let pool = publisher_pool()?;
        assert_eq!((pool.sequential, pool.concurrent_max), (2, 9));
        Ok(())
    }

    #[test]
    fn a_concurrent_pool_is_its_width_plus_one_within_the_contract() -> anyhow::Result<()> {
        let pool = publisher_pool()?;
        assert_eq!(concurrent_connections(0)?, pool.sequential);
        assert_eq!(concurrent_connections(4)?, 5);
        assert_eq!(concurrent_connections(8)?, pool.concurrent_max);
        assert_eq!(concurrent_connections(64)?, pool.concurrent_max);
        Ok(())
    }
}
