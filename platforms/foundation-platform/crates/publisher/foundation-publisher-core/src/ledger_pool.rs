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
    /// What a run holds at most.
    pub connections: u32,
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
            if pool.connections < 1 {
                return Err("a publisher's pool holds no connection".to_owned());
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

/// The pool of a command: its tasks side by side wait for one of its connections, which each holds for its statements alone.
pub async fn connect(url: &str) -> anyhow::Result<PgPool> {
    Ok(PgPoolOptions::new()
        .max_connections(publisher_pool()?.connections)
        .connect(url)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_contract_sizes_the_pool() -> anyhow::Result<()> {
        assert_eq!(publisher_pool()?.connections, 2);
        Ok(())
    }
}
