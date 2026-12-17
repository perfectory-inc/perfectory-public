//! The publisher's command line, parsed by clap (root ADR-0410 R1, W126).
//!
//! Every command takes its settings from the environment, so a command line is one word, or none
//! (`run`). `describe-requirements` and `describe-checks` take the commands they describe. A command
//! whose name a contract spells (a section pack command, a HUB family lane's export) is a `Table`:
//! clap learns its names from that contract, so they are listed in `--help`, an unknown word is
//! clap's error, and two commands of the same name fail `Cli::command().debug_assert()`.

use clap::error::ErrorKind;
use clap::{ArgMatches, FromArgMatches, Parser, Subcommand};
use foundation_publisher_by_pnu::building_by_pnu_serving_export::section_packs::PackCommand;

use crate::{describe_checks, describe_requirements, Command};

/// `foundation-outbox-publisher [<command>]`.
#[derive(Debug, Parser)]
#[command(name = "foundation-outbox-publisher")]
pub struct Cli {
    /// No command is `run`, the outbox publisher.
    #[command(subcommand)]
    pub invocation: Option<Invocation>,
}

/// What a command line asks for.
#[derive(Debug, Subcommand)]
pub enum Invocation {
    /// What each named command needs from its unit's environment.
    #[command(name = describe_requirements::COMMAND)]
    DescribeRequirements {
        /// Command names.
        commands: Vec<String>,
    },
    /// Every declared setting whose value the environment holds is usable (none blank).
    #[command(name = describe_requirements::CHECK)]
    CheckSettings,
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

/// A HUB family lane's Silver export, `export-<lane>-silver-handoff` (root ADR-0551), by its lane id.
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

/// The section pack commands (root ADR-0190). A contract that cannot be read names none, and the
/// pack commands' own runs report it.
impl Spelled for PackCommand {
    fn table() -> Vec<(String, Self)> {
        Self::all().unwrap_or_default()
    }
}
