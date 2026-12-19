//! `foundation-member-api`: the members-and-customers domain's server (root ADR-0655 domain 3), and with
//! `erase <member_id…>` the erasure run's deleting of what those members left, and with `import-gongzzang` the old
//! Gongzzang members' one-off import.

use std::io::Write as _;

use clap::Parser as _;

/// The server, its settings all from the environment; or one command.
#[derive(clap::Parser)]
#[command(name = "foundation-member-api")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Erases what the members who left kept, prints one JSON line a member.
    Erase(foundation_member_api::erasure::EraseSettings),
    /// Imports the old Gongzzang's members from the run's restored copy, prints the counts as one JSON line.
    ImportGongzzang(foundation_member_api::import::ImportSettings),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    // Logs go to stderr: `erase` prints its lines on stdout for the erasure run to read.
    tracing_subscriber::fmt()
        .json()
        .with_writer(std::io::stderr)
        .init();
    match Cli::parse().command {
        Some(Command::Erase(settings)) => {
            let lines = foundation_member_api::erasure::run(&settings).await?;
            let mut out = std::io::stdout().lock();
            for line in lines {
                writeln!(out, "{}", serde_json::to_string(&line)?)?;
            }
            Ok(())
        }
        Some(Command::ImportGongzzang(settings)) => {
            let report = foundation_member_api::import::run(&settings).await?;
            writeln!(
                std::io::stdout().lock(),
                "{}",
                serde_json::to_string(&report)?
            )?;
            Ok(())
        }
        None => {
            let settings = foundation_shared_kernel::settings::load::<
                foundation_member_api::MemberApiSettings,
            >()?;
            foundation_member_api::serve(&settings).await
        }
    }
}
