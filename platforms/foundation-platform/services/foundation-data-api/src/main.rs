//! `foundation-data-api`: the public data API's server (root ADR-0655, domain 1).

use clap::Parser as _;

/// The server's settings, all from the environment.
#[derive(clap::Parser)]
#[command(name = "foundation-data-api")]
struct Cli {
    #[command(flatten)]
    settings: foundation_data_api::DataApiSettings,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().json().init();
    let Cli { settings } = Cli::parse();
    foundation_data_api::serve(&settings).await
}
