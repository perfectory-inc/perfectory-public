//! `foundation-listing-api`: the listings domain's server, and with `erase-owner
//! <member_id…>` the erasure run's closing of those members' listings, with `listers` and `hold` the standing run's
//! pausing of a stopped office's or business's listings.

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
    /// Prints the offices and businesses with a listing not closed, as one JSON line; changes nothing.
    Listers(foundation_listing_api::hold::HoldSettings),
    /// Pauses the published listings of `--stopped` offices and businesses and publishes again the paused listings of
    /// `--open` ones, prints one JSON line of what it did.
    Hold(foundation_listing_api::hold::HoldSettings),
    /// Prints, as one JSON line of counts, what the move of the versions to their new columns would find; changes nothing.
    CountForMove(foundation_listing_api::hold::HoldSettings),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // On stderr: a command's one JSON line on stdout is its answer (orchestration/foundation_dagster/member_standing.py).
    tracing_subscriber::fmt()
        .json()
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().command {
        Some(Command::EraseOwner(settings)) => {
            let answer = foundation_listing_api::erase::run(&settings).await?;
            writeln!(std::io::stdout().lock(), "{answer}")?;
            Ok(())
        }
        Some(Command::Listers(settings)) => {
            let answer = foundation_listing_api::hold::run(&settings, true).await?;
            writeln!(std::io::stdout().lock(), "{answer}")?;
            Ok(())
        }
        Some(Command::Hold(settings)) => {
            let answer = foundation_listing_api::hold::run(&settings, false).await?;
            writeln!(std::io::stdout().lock(), "{answer}")?;
            Ok(())
        }
        Some(Command::CountForMove(settings)) => {
            let answer = foundation_listing_api::hold::run_count(&settings).await?;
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
