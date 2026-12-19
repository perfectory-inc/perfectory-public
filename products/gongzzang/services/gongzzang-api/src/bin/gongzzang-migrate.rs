//! Runs every migration of `products/gongzzang/migrations` once, under sqlx's lock, as the migrator, the tables'
//! owner. The platform account's gongzzang migrate task runs it (infra/aws gongzzang.tf) before the service moves;
//! elsewhere `scripts/sqlx-migrate.sh` does the same with sqlx's own command.

#![forbid(unsafe_code)]

use std::error::Error;

use clap::Parser;
use sqlx::postgres::PgPoolOptions;

/// The runner's one setting: the database it migrates, never printed.
#[derive(Parser)]
struct Settings {
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    database_url: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let Settings { database_url } = Settings::parse();
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&database_url)
        .await?;
    sqlx::migrate!("../../migrations").run(&pool).await?;
    pool.close().await;
    Ok(())
}
