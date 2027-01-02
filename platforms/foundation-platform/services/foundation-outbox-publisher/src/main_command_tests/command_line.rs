//! The command line as clap parses it (`crate::command_line`).

use crate::parse_command;

#[test]
fn unknown_command_is_rejected() -> anyhow::Result<()> {
    let error = match parse_command(["foundation-outbox-publisher", "publish-now"]) {
        Ok(command) => anyhow::bail!("expected parse failure, got {command:?}"),
        Err(error) => error,
    };
    assert_eq!(
        error.downcast_ref::<clap::Error>().map(clap::Error::kind),
        Some(clap::error::ErrorKind::InvalidSubcommand)
    );
    Ok(())
}

/// clap's own checks of the command line: no name twice, among them the names the dataset folders
/// spell (`command_line::Table`).
#[test]
fn the_command_line_is_well_formed() {
    use clap::CommandFactory as _;
    crate::command_line::Cli::command().debug_assert();
}
