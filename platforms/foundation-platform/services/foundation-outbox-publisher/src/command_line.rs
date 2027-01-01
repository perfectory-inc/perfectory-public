//! The publisher's command line, parsed by clap.
//!
//! Every command takes its settings from the environment, so a command line is one word. `describe-checks` takes the commands it describes. A command
//! whose name a contract spells (a HUB family lane's export, a dataset folder's) is a `Table`:
//! clap learns its names from that contract, so they are listed in `--help`, an unknown word is
//! clap's error, and two commands of the same name fail `Cli::command().debug_assert()`.

use clap::error::ErrorKind;
use clap::{ArgMatches, FromArgMatches, Parser, Subcommand};

use crate::{describe_checks, Command};

/// `foundation-outbox-publisher <command>`.
#[derive(Debug, Parser)]
#[command(name = "foundation-outbox-publisher")]
pub struct Cli {
    /// What to run.
    #[command(subcommand)]
    pub invocation: Invocation,
}

/// What a command line asks for.
#[derive(Debug, Subcommand)]
pub enum Invocation {
    /// The checks each named command reports, and on which asset.
    #[command(name = describe_checks::COMMAND)]
    DescribeChecks {
        /// Command names.
        commands: Vec<String>,
    },
    #[command(flatten)]
    Run(Command),
}

/// Commands that a contract names, one per entry.
pub trait Spelled: Sized {
    /// Every name with the command it runs.
    fn table() -> Vec<(String, Self)>;
}

/// The commands of one `Spelled` contract, as clap subcommands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Table<T>(pub T);

impl<T: Spelled> FromArgMatches for Table<T> {
    fn from_arg_matches(matches: &ArgMatches) -> Result<Self, clap::Error> {
        let name = matches
            .subcommand_name()
            .ok_or_else(|| clap::Error::new(ErrorKind::MissingSubcommand))?;
        T::table()
            .into_iter()
            .find_map(|(spelled, command)| (spelled == name).then_some(Self(command)))
            .ok_or_else(|| clap::Error::new(ErrorKind::InvalidSubcommand))
    }

    fn update_from_arg_matches(&mut self, matches: &ArgMatches) -> Result<(), clap::Error> {
        *self = Self::from_arg_matches(matches)?;
        Ok(())
    }
}

impl<T: Spelled> Subcommand for Table<T> {
    fn augment_subcommands(command: clap::Command) -> clap::Command {
        command.subcommands(
            T::table()
                .into_iter()
                .map(|(name, _)| clap::Command::new(name)),
        )
    }

    fn augment_subcommands_for_update(command: clap::Command) -> clap::Command {
        Self::augment_subcommands(command)
    }

    fn has_subcommand(name: &str) -> bool {
        T::table().iter().any(|(spelled, _)| spelled == name)
    }
}

/// A HUB family lane's Silver export, `export-<lane>-silver-handoff`, by its lane id.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HubFamilyExport(pub &'static str);

impl Spelled for HubFamilyExport {
    fn table() -> Vec<(String, Self)> {
        lakehouse_domain::hub_family_lanes()
            .iter()
            .map(|lane| (lane.export.to_owned(), Self(lane.id)))
            .collect()
    }
}

/// A dataset folder's lane's Silver export, `export-<table>-silver-handoff`, by that command.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct FolderExport(pub &'static str);

impl Spelled for FolderExport {
    fn table() -> Vec<(String, Self)> {
        lakehouse_domain::FOLDER_LANES
            .iter()
            .map(|lane| (lane.export.to_owned(), Self(lane.export)))
            .collect()
    }
}

/// A Gold of appended row versions the build registry holds, `build-<kind>-versions`, by its job
/// (SSOT item 35: the name is the registry's alone).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct KindVersions(pub &'static str);

impl Spelled for KindVersions {
    fn table() -> Vec<(String, Self)> {
        crate::kind_versions_build::KIND_BUILDS
            .iter()
            .map(|kind| (kind.job.to_owned(), Self(kind.job)))
            .collect()
    }
}
