// Fixture for tools/semgrep/rules/command-line-goes-through-clap.yml (`opengrep scan --test`). Not compiled.

// The publisher before W126: the command word matched by hand.
fn parse_command() -> anyhow::Result<Command> {
    // ruleid: command-line-goes-through-clap
    let mut args = std::env::args();
    let _program = args.next();
    match args.next().as_deref() {
        None | Some("run") => Ok(Command::RunPublisher),
        Some("audit-r2-inventory") => Ok(Command::AuditR2Inventory),
        Some(other) => anyhow::bail!("unknown outbox-publisher command '{other}'"),
    }
}

// The services' health check before W126: only the first word was read.
fn healthcheck_requested() -> bool {
    // ruleid: command-line-goes-through-clap
    env::args_os().nth(1).as_deref() == Some(OsStr::new("--healthcheck"))
}

// ruleid: command-line-goes-through-clap
use std::env::{args, var};

// The accepted form.
#[derive(clap::Parser)]
struct Cli {
    #[arg(long)]
    healthcheck: bool,
}

fn main() {
    // ok: command-line-goes-through-clap
    let cli = Cli::parse();
    // ok: command-line-goes-through-clap
    let level = std::env::var("RUST_LOG");
}
