//! `foundation-member-api`: the members-and-customers domain's server (root ADR-0655 domain 3, ADR-0664).

use clap::Parser as _;

/// The server's settings, all from the environment.
#[derive(clap::Parser)]
#[command(name = "foundation-member-api")]
struct Cli {
    #[command(flatten)]
    settings: foundation_member_api::MemberApiSettings,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt().json().init();
    let Cli { settings } = Cli::parse();
    foundation_member_api::serve(&settings).await
}
