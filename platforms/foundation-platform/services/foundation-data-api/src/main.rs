//! `foundation-data-api`: the public data API's server (domain 1), and `init`, the start of its task.

use clap::Parser as _;
use foundation_data_api::{init, serve, DataApiSettings, InitSettings};

/// The settings, all from the environment, of the server or of what it is told to do in its place.
#[derive(clap::Parser)]
#[command(name = "foundation-data-api")]
struct Cli {
    #[command(flatten)]
    settings: DataApiSettings,
    #[command(subcommand)]
    instead: Option<Instead>,
}

#[derive(clap::Subcommand)]
enum Instead {
    /// Leaves on the task's volume what the server and the engine beside it start from, and ends.
    Init(InitSettings),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().json().init();
    let Cli { settings, instead } = Cli::parse();
    match instead {
        None => serve(&settings).await,
        Some(Instead::Init(start)) => Box::pin(init(&settings, &start)).await,
    }
}
