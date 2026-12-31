//! One-shot `SQLx` migration runner for the independent Foundation database.

use std::error::Error;

use foundation_shared_kernel::settings::{self, non_blank};
use service_shell::store_with;

// The library's embedded migrator: defined once in `foundation_api` (`src/lib.rs`), which its tests run too.
use foundation_api::MIGRATOR;

/// The runner's one setting: the database it migrates, as the migrator role, which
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
    // A migration that waits for a table a query holds makes every later query wait behind it, so it gives up and the
    // rollout stops with the release before it still serving.
    let pool = store_with(&database_url, 1, &[("lock_timeout", "10s")]).await?;
    MIGRATOR.run(&pool).await?;
    pool.close().await;
    Ok(())
}
