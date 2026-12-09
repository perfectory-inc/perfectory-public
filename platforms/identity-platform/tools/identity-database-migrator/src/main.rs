//! One-shot `SQLx` migration runner for the Identity database.

use clap::Parser as _;
use sqlx::migrate::Migrator;
use sqlx::postgres::PgPoolOptions;
use std::error::Error;

static MIGRATOR: Migrator = sqlx::migrate!("../../migrations");

/// The runner's one setting, from the environment alone (root ADR-0410 R1): the database it migrates,
/// as the migrator role.
#[derive(clap::Parser)]
#[command(name = "identity-database-migrator")]
struct Settings {
    /// The connection string, never printed.
    #[arg(
        long = "migrator-database-url",
        env = "IDENTITY_MIGRATOR_DATABASE_URL",
        hide_env_values = true,
        value_parser = clap::builder::NonEmptyStringValueParser::new()
    )]
    database_url: String,
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let Settings { database_url } = Settings::try_parse_from(["identity-database-migrator"])?;
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&database_url)
        .await?;
    MIGRATOR.run(&pool).await?;
    pool.close().await;
    Ok(())
}
