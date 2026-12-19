//! `foundation-listing-api`: the listings domain's server (root ADR-0655 domain 2, ADR-0658), and with `erase-owner
//! <member_id…>` the erasure run's closing of those members' listings.

use std::io::Write as _;

use clap::Parser as _;

/// The server's settings, all from the environment.
#[derive(clap::Parser)]
#[command(name = "foundation-listing-api")]
struct Cli {
    #[command(flatten)]
    settings: foundation_listing_api::ListingApiSettings,
}

/// `erase-owner`: closes every listing of the members who left, prints one JSON line of what it did.
#[derive(clap::Parser)]
#[command(name = "foundation-listing-api erase-owner")]
struct EraseOwner {
    #[command(flatten)]
    settings: foundation_listing_api::erase::EraseSettings,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().json().init();
    let mut args: Vec<_> = std::env::args_os().collect();
    // The server takes no command, its settings all from the environment; a command is the one word after the name.
    if args.get(1).is_some_and(|word| word == "erase-owner") {
        args.remove(1);
        let EraseOwner { settings } = EraseOwner::parse_from(args);
        let erased = foundation_listing_api::erase::run(&settings).await?;
        writeln!(
            std::io::stdout().lock(),
            "{}",
            serde_json::to_string(&erased)?
        )?;
        return Ok(());
    }
    let Cli { settings } = Cli::parse_from(args);
    foundation_listing_api::serve(&settings).await
}
