//! `foundation-member-api`: the members-and-customers domain's server, and with
//! `erase <member_id…>` the erasure run's deleting of what those members left, and with `import-gongzzang` the old
//! Gongzzang members' one-off import, and with `check-canary` the monthly restore check's opening of the canary's contact,
//! and with `lister-standing` whether offices and businesses may still list.

use std::io::Write as _;

use clap::Parser as _;

/// The server, its settings all from the environment; or one command.
#[derive(clap::Parser)]
#[command(name = "foundation-member-api")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// Asks the service in this container whether it is healthy.
    #[arg(long)]
    healthcheck: bool,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Erases what the members who left kept, prints one JSON line a member.
    Erase(foundation_member_api::erasure::EraseSettings),
    /// Imports the old Gongzzang's members from the run's restored copy, prints the counts as one JSON line.
    ImportGongzzang(foundation_member_api::import::ImportSettings),
    /// Opens the canary member's contact in the database given (a restored copy) with its key; fails otherwise.
    CheckCanary(foundation_member_api::canary::CheckSettings),
    /// Ends the memberships the roster and the tax office no longer bear out, prints the counts as one JSON line.
    CheckStanding(foundation_member_api::standing::StandingSettings),
    /// Draws a member's paper from the standard input as pictures of its pages, in a process of its own (papers/open.rs).
    OpenPaper(foundation_member_api::papers::open::OpenSettings),
    /// Prints whether each office and business named may still list, from what is kept, as one JSON line.
    ListerStanding(foundation_member_api::standing::ListerStandingSettings),
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    if cli.healthcheck {
        let at = foundation_shared_kernel::settings::load::<foundation_member_api::Listen>()?;
        return service_shell::healthy(&at.listen);
    }
    service_shell::log();
    match cli.command {
        Some(Command::OpenPaper(settings)) => foundation_member_api::papers::open::run(&settings),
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
        Some(Command::CheckStanding(settings)) => {
            let report = foundation_member_api::standing::run(&settings).await?;
            writeln!(
                std::io::stdout().lock(),
                "{}",
                serde_json::to_string(&report)?
            )?;
            Ok(())
        }
        Some(Command::ListerStanding(settings)) => {
            let answer = foundation_member_api::standing::run_lister_standing(&settings).await?;
            writeln!(std::io::stdout().lock(), "{answer}")?;
            Ok(())
        }
        Some(Command::CheckCanary(settings)) => {
            foundation_member_api::canary::run_check(&settings).await?;
            writeln!(std::io::stdout().lock(), "{{\"canary\":\"opened\"}}")?;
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
