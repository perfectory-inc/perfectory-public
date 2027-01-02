//! `foundation-listing-api`: the listings domain's server, and with `erase-owner <member_id…>` the erasure run's step,
//! and with `wind-up` the standing run's.

use std::io::Write as _;

use clap::Parser as _;

/// The server, its settings all from the environment; or one command.
#[derive(clap::Parser)]
#[command(name = "foundation-listing-api")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Asks the service in this container whether it is healthy.
    #[arg(long)]
    healthcheck: bool,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Ends the listings of the members who left and deletes what is past its period, prints one JSON line of what it
    /// did; with `--photos`, only the photo keys whose files are to be deleted; with `--photos-left`, forgets those whose
    /// files are; with `--shown-photos`, only the photo keys the public sees.
    EraseOwner(foundation_listing_api::erase::EraseSettings),
    /// Ends the listings of the offices and businesses closed for good or left empty and asks of those whose day it is
    /// whether they are offered still, prints one JSON line of what it did.
    WindUp(foundation_listing_api::wind_up::WindUpSettings),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    use foundation_shared_kernel::settings::load;

    let cli = Cli::parse();
    if cli.healthcheck {
        let at = load::<foundation_listing_api::Listen>()?;
        return service_shell::healthy(&at.listen);
    }
    service_shell::log();
    let answer = match cli.command {
        Some(Command::EraseOwner(settings)) => {
            foundation_listing_api::erase::run(&settings).await?
        }
        Some(Command::WindUp(settings)) => foundation_listing_api::wind_up::run(&settings).await?,
        None => {
            let settings = load::<foundation_listing_api::ListingApiSettings>()?;
            return foundation_listing_api::serve(&settings).await;
        }
    };
    writeln!(std::io::stdout().lock(), "{answer}")?;
    Ok(())
}
