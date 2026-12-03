//! `describe-requirements <command>...`: what each named command needs from its unit's environment.
//!
//! The answer comes from the requirements the command's own configuration is loaded by, so the
//! check that holds a unit's environment files to it (`scripts/deploy/runtime_secrets.py`, in CI
//! and at release verify) compares the unit with the program, not with a list beside it.
//! 2026-11-21..24 the parcel registry's steps read the lakehouse writer keys and its unit loaded
//! no file that holds them; every run failed at its first probe.
//!
//! One JSON object on stdout, a key per command asked:
//! - `{"status": "described", "requirements": ["required NAME", "one-of NAME NAME", "optional NAME"]}`
//! - `{"status": "undescribed"}`: a command whose configuration does not say its requirements yet;
//! - `{"status": "unknown"}`: no such command.
//!
//! The lines are made from the settings' clap declarations (`foundation_shared_kernel::settings`), the
//! same ones clap loads them by (root ADR-0410 R1).

use clap::{Args as _, CommandFactory as _};
use foundation_shared_kernel::settings;
use serde_json::{json, Map, Value};

/// The word that asks.
pub(crate) const COMMAND: &str = "describe-requirements";

/// The word that checks the environment's values (`check-settings`).
pub(crate) const CHECK: &str = "check-settings";

/// The settings of a command that says them, as a command to describe (never parsed).
fn described(command: &str) -> Option<clap::Command> {
    match command {
        "probe-parcel-registry" | "load-parcel-registry" => Some(
            crate::parcel_registry_load::settings(clap::Command::new(command.to_owned())),
        ),
        _ => None,
    }
}

/// Every setting this program declares: its command line's, and the library settings its commands still
/// load from the environment themselves (goes as each command flattens its own, W126f).
fn declared() -> clap::Command {
    type Augment = fn(clap::Command) -> clap::Command;
    use foundation_publisher_collection as collection;
    let libraries: [Augment; 30] = [
        crate::parcel_registry_load::settings,
        foundation_outbox::object_storage::PostgresRecoveryReaderSettings::augment_args,
        lakehouse_infrastructure::CatalogClientSettings::augment_args,
        lakehouse_infrastructure::AllowedTablesSetting::augment_args,
        foundation_outbox::object_storage::LakehouseReaderSettings::augment_args,
        foundation_outbox::object_storage::LakehouseWriterSettings::augment_args,
        foundation_publisher_core::runtime_environment::RuntimeContext::augment_args,
        foundation_publisher_core::ledger_pool::LedgerDatabase::augment_args,
        foundation_publisher_core::public_data_control_support::RepoRoot::augment_args,
        collection::bronze_object_storage::LiveWritePreflightSettings::augment_args,
        collection::bronze_object_members::MeasureSettings::augment_args,
        collection::building_hub_bulk_collect::CollectSettings::augment_args,
        collection::building_hub_bulk_collection_plan::BuildingHubBulkCollectionPlanSettings::augment_args,
        collection::building_hub_bulk_ingest::BuildingHubBulkCollectionIngestSettings::augment_args,
        collection::building_hub_bulk_ingest::BuildingHubBulkIngestSettings::augment_args,
        collection::ingestion_run_recovery::AbandonSettings::augment_args,
        collection::national_data_collection_rollout_approval_check::CheckSettings::augment_args,
        collection::national_data_collection_rollout_approval_check::WriteSettings::augment_args,
        collection::provider_acquisition_import::ImportSettings::augment_args,
        collection::provider_acquisition_import::BronzeCommitSettings::augment_args,
        collection::provider_acquisition_import::ReplaySettings::augment_args,
        collection::provider_acquisition_import::StagingDirSetting::augment_args,
        collection::provider_acquisition_plan::ProviderAcquisitionPlanSettings::augment_args,
        collection::public_data_bronze_lane_orchestrator::OrchestratorSettings::augment_args,
        collection::rt_molit_real_transaction_collect::RtMolitCollectSettings::augment_args,
        collection::rt_molit_real_transaction_export_ingest::RtMolitExportIngestSettings::augment_args,
        collection::vworld_cadastral_silver_shard_export::ShardExportSettings::augment_args,
        collection::vworld_dataset_collection_plan::VWorldDatasetCollectionPlanSettings::augment_args,
        collection::vworld_dataset_file_ingest::VWorldDatasetFileIngestSettings::augment_args,
        collection::vworld_dataset_file_inventory::VWorldDatasetFileInventorySettings::augment_args,
    ];
    let libraries = libraries
        .into_iter()
        .fold(clap::Command::new("libraries"), |command, augment| {
            augment(command)
        });
    crate::command_line::Cli::command().subcommand(libraries)
}

/// `check-settings`: every declared setting whose value the environment holds is usable, or the
/// `NAME: reason` lines of those that are not (never a value). The deploy asks the new release this
/// against each environment file of the host before it switches, so a blank value fails the deploy,
/// not the running service (W126f).
///
/// # Errors
/// Returns the unusable settings.
pub(crate) fn check() -> anyhow::Result<()> {
    let unusable = settings::unusable(&declared());
    anyhow::ensure!(
        unusable.is_empty(),
        "unusable settings:\n{}",
        unusable.join("\n")
    );
    Ok(())
}

/// The answer for `commands`; `known` says whether a word is a command of this program.
pub(crate) fn answer(commands: &[String], known: impl Fn(&str) -> bool) -> Value {
    let mut all = Map::new();
    for command in commands {
        let one = match (known(command), described(command)) {
            (false, _) => json!({"status": "unknown"}),
            (true, None) => json!({"status": "undescribed"}),
            (true, Some(declared)) => json!({
                "status": "described",
                "requirements": settings::requirements(&declared),
            }),
        };
        all.insert(command.clone(), one);
    }
    Value::Object(all)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(commands: &[&str]) -> Value {
        let commands: Vec<String> = commands.iter().map(|word| (*word).to_owned()).collect();
        answer(&commands, |word| word != "no-such-command")
    }

    #[test]
    fn the_registry_commands_say_the_writer_keys_the_unit_did_not_load() {
        let found = asked(&["probe-parcel-registry", "load-parcel-registry"]);
        for command in ["probe-parcel-registry", "load-parcel-registry"] {
            assert_eq!(found[command]["status"], "described");
            let lines: Vec<&str> = found[command]["requirements"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            for line in [
                "one-of FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT FOUNDATION_PLATFORM_R2_LAKEHOUSE_ACCOUNT_ID",
                "required FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET",
                "required FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID",
                "required FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY",
                "required FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_URI",
                // The stage's DuckDB reads with reader credentials only; the committer writes. The
                // read-only token is optional to the stage (read_catalog_config), and named.
                "optional FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_READER_TOKEN",
                "required FOUNDATION_PLATFORM_LAKEHOUSE_READER_ACCESS_KEY_ID",
                "required FOUNDATION_PLATFORM_LAKEHOUSE_READER_SECRET_ACCESS_KEY",
            ] {
                assert!(lines.contains(&line), "{command} lacks `{line}` in {lines:?}");
            }
            let once = lines.iter().collect::<std::collections::BTreeSet<_>>();
            assert_eq!(once.len(), lines.len(), "each line once: {lines:?}");
        }
    }

    #[test]
    fn every_declared_setting_is_one_clap_parses() {
        // The described commands repeat parts, so they are checked as a list, never parsed together;
        // the command line itself is clap's own.
        crate::command_line::Cli::command().debug_assert();
        // The parts a command flattens, each once, are one command clap accepts: no two share an id or
        // a long name.
        type Augment = fn(clap::Command) -> clap::Command;
        let parts: [Augment; 8] = [
            lakehouse_infrastructure::CatalogLocation::augment_args,
            lakehouse_infrastructure::CatalogWriterToken::augment_args,
            lakehouse_infrastructure::CatalogReaderToken::augment_args,
            lakehouse_infrastructure::CatalogClientSettings::augment_args,
            lakehouse_infrastructure::AllowedTablesSetting::augment_args,
            foundation_outbox::object_storage::LakehouseBucket::augment_args,
            foundation_outbox::object_storage::LakehouseWriterKeys::augment_args,
            foundation_outbox::object_storage::LakehouseReaderKeys::augment_args,
        ];
        parts
            .into_iter()
            .fold(clap::Command::new("parts"), |command, augment| {
                augment(command)
            })
            .debug_assert();
        let declared = declared();
        let libraries = declared
            .find_subcommand("libraries")
            .map(|libraries| libraries.get_arguments().count());
        assert!(libraries.is_some_and(|count| count > 20), "{libraries:?}");
    }

    #[test]
    fn a_command_that_does_not_say_yet_and_a_word_that_is_no_command_are_told_apart() {
        let found = asked(&["run", "no-such-command"]);
        assert_eq!(found["run"], json!({"status": "undescribed"}));
        assert_eq!(found["no-such-command"], json!({"status": "unknown"}));
    }
}
