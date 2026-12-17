//! `foundation-listing-api`: the listings domain's server (root ADR-0655 domain 2, ADR-0658).

use clap::Parser as _;

/// The server's settings, all from the environment.
#[derive(clap::Parser)]
#[command(name = "foundation-listing-api")]
struct Cli {
    #[command(flatten)]
    settings: foundation_listing_api::ListingApiSettings,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().json().init();
    let Cli { settings } = Cli::parse();
    foundation_listing_api::serve(&settings).await
}
