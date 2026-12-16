//! The settings a V-World dataset file ingest reads from its unit's environment (root ADR-0410 R1).

use std::path::PathBuf;

use foundation_publisher_core::ledger_pool::LedgerDatabase;
use foundation_shared_kernel::settings::{self, non_blank};

use super::{
    live_write_enabled, parse_bronze_key_form, parse_dataset_file_max_in_flight,
    parse_positive_u64, parse_positive_usize, VWorldDatasetFileIngestConfig, BRONZE_KEY_ENV,
    DEFAULT_EVIDENCE_PATH, DEFAULT_FILE_INVENTORY_PATH, DEFAULT_PAGE_SIZE, DEFAULT_USER_AGENT,
    MAX_NEW_BYTES_ENV, SPOOL_DIR_ENV,
};
use crate::vworld_credentials::VWorldLoginSettings;

/// The settings of a V-World dataset file ingest (root ADR-0410 R1).
#[derive(clap::Args, Clone, Debug)]
pub struct VWorldDatasetFileIngestSettings {
    #[arg(long = "vworld-dataset-file-inventory-path", env = foundation_shared_kernel::settings::names::VWORLD_DATASET_FILE_INVENTORY_PATH, value_parser = non_blank, default_value = DEFAULT_FILE_INVENTORY_PATH)]
    file_inventory_path: String,
    #[arg(long = "vworld-dataset-file-ingest-evidence-path", env = "FOUNDATION_PLATFORM_VWORLD_DATASET_FILE_INGEST_EVIDENCE_PATH", value_parser = non_blank, default_value = DEFAULT_EVIDENCE_PATH)]
    evidence_path: String,
    #[arg(long = "vworld-dataset-file-user-agent", env = foundation_shared_kernel::settings::names::VWORLD_DATASET_FILE_USER_AGENT, value_parser = non_blank, default_value = DEFAULT_USER_AGENT)]
    user_agent: String,
    #[arg(long = "vworld-dataset-file-page-size", env = foundation_shared_kernel::settings::names::VWORLD_DATASET_FILE_PAGE_SIZE, value_parser = non_blank)]
    page_size: Option<String>,
    #[arg(long = "vworld-dataset-cookie-header", env = foundation_shared_kernel::settings::names::VWORLD_DATASET_COOKIE_HEADER, value_parser = non_blank, hide_env_values = true)]
    cookie_header: Option<String>,
    #[command(flatten)]
    login: VWorldLoginSettings,
    #[arg(long = "vworld-dataset-file-live-write", env = "FOUNDATION_PLATFORM_VWORLD_DATASET_FILE_LIVE_WRITE", value_parser = non_blank)]
    live_write: Option<String>,
    #[arg(long = "vworld-dataset-file-max-jobs", env = foundation_shared_kernel::settings::names::VWORLD_DATASET_FILE_MAX_JOBS, value_parser = non_blank)]
    max_jobs: Option<String>,
    #[arg(long = "vworld-dataset-file-max-files", env = "FOUNDATION_PLATFORM_VWORLD_DATASET_FILE_MAX_FILES", value_parser = non_blank)]
    max_files: Option<String>,
    #[arg(long = "vworld-dataset-file-max-new-bytes", env = MAX_NEW_BYTES_ENV, value_parser = non_blank)]
    max_new_bytes: Option<String>,
    #[arg(long = "vworld-dataset-file-max-in-flight", env = foundation_shared_kernel::settings::names::VWORLD_DATASET_FILE_MAX_IN_FLIGHT, value_parser = non_blank)]
    max_in_flight: Option<String>,
    #[arg(long = "vworld-dataset-file-confirm-full-download", env = "FOUNDATION_PLATFORM_VWORLD_DATASET_FILE_CONFIRM_FULL_DOWNLOAD", value_parser = non_blank)]
    confirm_full_download: Option<String>,
    #[arg(long = "vworld-dataset-file-exclude-selection-archives", env = "FOUNDATION_PLATFORM_VWORLD_DATASET_FILE_EXCLUDE_SELECTION_ARCHIVES", value_parser = non_blank)]
    exclude_selection_archives: Option<String>,
    #[arg(long = "vworld-dataset-file-defer-provider-acquisition-blocked", env = "FOUNDATION_PLATFORM_VWORLD_DATASET_FILE_DEFER_PROVIDER_ACQUISITION_BLOCKED", value_parser = non_blank)]
    defer_provider_acquisition_blocked: Option<String>,
    #[arg(long = "vworld-dataset-file-bronze-key", env = BRONZE_KEY_ENV, value_parser = non_blank)]
    bronze_key: Option<String>,
    #[arg(long = "vworld-dataset-file-spool-dir", env = SPOOL_DIR_ENV, value_parser = non_blank)]
    spool_dir: Option<String>,
    #[command(flatten)]
    database: LedgerDatabase,
}

impl VWorldDatasetFileIngestConfig {
    pub(super) fn from_env() -> anyhow::Result<Self> {
        Self::from_settings(settings::load()?)
    }

    fn from_settings(given: VWorldDatasetFileIngestSettings) -> anyhow::Result<Self> {
        Ok(Self {
            file_inventory_path: PathBuf::from(given.file_inventory_path),
            evidence_path: PathBuf::from(given.evidence_path),
            user_agent: given.user_agent,
            page_size: given
                .page_size
                .map(|value| {
                    parse_positive_u64(
                        foundation_shared_kernel::settings::names::VWORLD_DATASET_FILE_PAGE_SIZE,
                        &value,
                    )
                })
                .transpose()?
                .unwrap_or(DEFAULT_PAGE_SIZE),
            cookie_header: given.cookie_header,
            username: given.login.username()?,
            password: given.login.password()?,
            live_write: given.live_write,
            max_jobs: given
                .max_jobs
                .map(|value| {
                    parse_positive_usize(
                        foundation_shared_kernel::settings::names::VWORLD_DATASET_FILE_MAX_JOBS,
                        &value,
                    )
                })
                .transpose()?,
            max_files: given
                .max_files
                .map(|value| {
                    parse_positive_usize(
                        "FOUNDATION_PLATFORM_VWORLD_DATASET_FILE_MAX_FILES",
                        &value,
                    )
                })
                .transpose()?,
            max_new_bytes: given
                .max_new_bytes
                .map(|value| parse_positive_u64(MAX_NEW_BYTES_ENV, &value))
                .transpose()?,
            max_in_flight: parse_dataset_file_max_in_flight(given.max_in_flight)?,
            full_download_confirmed: live_write_enabled(given.confirm_full_download.as_deref()),
            exclude_selection_archives: live_write_enabled(
                given.exclude_selection_archives.as_deref(),
            ),
            defer_provider_acquisition_blocked: live_write_enabled(
                given.defer_provider_acquisition_blocked.as_deref(),
            ),
            bronze_key: parse_bronze_key_form(given.bronze_key.as_deref())?,
            spool_dir: given.spool_dir.map(PathBuf::from),
            database: given.database,
        })
    }
}
