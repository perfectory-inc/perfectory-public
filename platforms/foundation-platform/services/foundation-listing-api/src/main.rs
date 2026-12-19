//! `foundation-listing-api`: the listings domain's server (root ADR-0655 domain 2, ADR-0658), and with `erase-owner
//! <member_id…>` the erasure run's closing of those members' listings.

use std::io::Write as _;

use clap::Parser as _;

/// The server, its settings all from the environment; or one command.
#[derive(clap::Parser)]
#[command(name = "foundation-listing-api")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Closes every listing of the members who left, prints one JSON line of what it did.
    EraseOwner(foundation_listing_api::erase::EraseSettings),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().json().init();
    match Cli::parse().command {
        Some(Command::EraseOwner(settings)) => {
            let erased = foundation_listing_api::erase::run(&settings).await?;
            writeln!(
                std::io::stdout().lock(),
                "{}",
                serde_json::to_string(&erased)?
            )?;
            Ok(())
        }
        None => {
            let settings = foundation_shared_kernel::settings::load::<
                foundation_listing_api::ListingApiSettings,
            >()?;
            foundation_listing_api::serve(&settings).await
        }
    }
}
