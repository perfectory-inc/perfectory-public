//! `foundation-api`: the staff console's own server.

use clap::Parser as _;
use foundation_shared_kernel::settings::load;

/// The server, its settings all from the environment.
#[derive(clap::Parser)]
#[command(name = "foundation-api")]
struct Cli {
    /// Asks the server in this container whether it is healthy.
    #[arg(long)]
    healthcheck: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if Cli::parse().healthcheck {
        return service_shell::healthy(&load::<foundation_api::Listen>()?.listen);
    }
    service_shell::log();
    foundation_api::serve(load()?).await
}
