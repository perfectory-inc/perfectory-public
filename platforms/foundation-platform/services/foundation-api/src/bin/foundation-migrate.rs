//! One-shot `SQLx` migration runner for the independent Foundation database.

use std::error::Error;

use foundation_shared_kernel::settings::{self, non_blank};
use sqlx::postgres::PgPoolOptions;

// The library's embedded migrator — defined once in `foundation_api` (see `src/lib.rs`), never
// re-embedded here. `/readyz` compares the running database against the same static, so the
// runner and the probe cannot disagree about which migrations exist.
use foundation_api::MIGRATOR;

/// The runner's one setting (root ADR-0410 R1): the database it migrates, as the migrator role, which
/// owns the schema.
#[derive(clap::Args)]
struct Settings {
    /// The connection string, never printed.
    #[arg(long = "migrator-database-url", env = "FOUNDATION_MIGRATOR_DATABASE_URL", value_parser = non_blank, hide_env_values = true)]
    database_url: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let Settings { database_url } = settings::load()?;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&database_url)
        .await?;
    MIGRATOR.run(&pool).await?;
    pool.close().await;
    Ok(())
}
