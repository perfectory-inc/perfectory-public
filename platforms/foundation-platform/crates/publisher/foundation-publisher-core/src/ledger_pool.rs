//! The publisher's Postgres pool, sized by `config/ledger-database.contract.json` (root ADR-0630 §5): a run holds the
//! connections its database work uses, not sqlx's default of ten. Every collection lane's command makes its pool
//! here, so the run queue can count a lane's connections from the contract.

use std::sync::OnceLock;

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

/// The contract's pool sizes, read once.
pub fn publisher_pool() -> &'static PublisherPool {
    static POOL: OnceLock<PublisherPool> = OnceLock::new();
    POOL.get_or_init(|| {
        let contract: LedgerDatabaseContract = serde_json::from_str(LEDGER_DATABASE_CONTRACT)
            .expect("config/ledger-database.contract.json parses");
        assert_eq!(
            contract.schema_version, 1,
            "config/ledger-database.contract.json schema_version"
        );
        assert!(
            contract.publisher_pool.sequential >= 1
                && contract.publisher_pool.concurrent_max >= contract.publisher_pool.sequential,
            "config/ledger-database.contract.json: 1 <= sequential <= concurrent_max"
        );
        contract.publisher_pool
    })
}

/// The connections a command with `width` database tasks side by side may hold: one a task and one more, at least
/// the sequential size and at most `concurrent_max`.
pub fn concurrent_connections(width: usize) -> u32 {
    let pool = publisher_pool();
    u32::try_from(width)
        .unwrap_or(u32::MAX)
        .saturating_add(1)
        .clamp(pool.sequential, pool.concurrent_max)
}

/// The pool of a command whose database work runs one step at a time.
pub async fn connect(url: &str) -> sqlx::Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(publisher_pool().sequential)
        .connect(url)
        .await
}

/// The pool of a command that runs `width` database tasks side by side (`buffer_unordered(width)`).
pub async fn connect_concurrent(url: &str, width: usize) -> sqlx::Result<PgPool> {
    PgPoolOptions::new()
        .max_connections(concurrent_connections(width))
        .connect(url)
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_contract_sizes_the_pools() {
        let pool = publisher_pool();
        assert_eq!((pool.sequential, pool.concurrent_max), (2, 9));
    }

    #[test]
    fn a_concurrent_pool_is_its_width_plus_one_within_the_contract() {
        let pool = publisher_pool();
        assert_eq!(concurrent_connections(0), pool.sequential);
        assert_eq!(concurrent_connections(4), 5);
        assert_eq!(concurrent_connections(8), pool.concurrent_max);
        assert_eq!(concurrent_connections(64), pool.concurrent_max);
    }
}
