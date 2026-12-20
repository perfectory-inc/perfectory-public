//! `foundation-listing-api`: the listings domain's server, and with `erase-owner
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
    /// Closes every listing of the members who left and deletes the listings past their period, prints one JSON line
    /// of what it did; with `--photos`, only the photo keys those listings alone name; with `--shown-photos`, only the
    /// photo keys a version the public sees names.
    EraseOwner(foundation_listing_api::erase::EraseSettings),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().json().init();
    match Cli::parse().command {
        Some(Command::EraseOwner(settings)) => {
            let answer = foundation_listing_api::erase::run(&settings).await?;
            writeln!(std::io::stdout().lock(), "{answer}")?;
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
