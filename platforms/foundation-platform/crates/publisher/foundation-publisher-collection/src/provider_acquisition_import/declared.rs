//! The settings a provider acquisition import reads from its unit's environment (root ADR-0410 R1).

use foundation_publisher_core::ledger_pool::LedgerDatabase;
use foundation_shared_kernel::settings::{non_blank, switch};

use super::{
    BASE_URI_ENV, BRONZE_KEY_ENV, COMMIT_BRONZE_ENV, DATASET_NAME_ENV, DEFAULT_OUTPUT_PATH,
    DIRECT_TO_BRONZE_ENV, OPERATION_ENV, PROVIDER_ENV, PROVIDER_FILE_ID_ENV,
    PROVIDER_FILE_NAME_ENV, PROVIDER_FILE_PERIOD_ENV, PROVIDER_SNAPSHOT_DATE_ENV,
    PROVIDER_UPDATED_AT_ENV, RETIRED_LOCAL_ARTIFACT_PATH_ENV, SOURCE_NAME_ENV, SOURCE_SLUG_ENV,
    TERMS_URL_ENV,
};

/// The landing or replay a provider acquisition import reads (root ADR-0410 R1).
///
/// Its Bronze commit, the replay's database and its staging directory are [`BronzeCommitSettings`],
/// [`ReplaySettings`] and [`StagingDirSetting`].
#[derive(clap::Args, Clone, Debug)]
pub struct ImportSettings {
    #[arg(long = "provider-acquisition-import-output-path", env = foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_IMPORT_OUTPUT_PATH, value_parser = non_blank, default_value = DEFAULT_OUTPUT_PATH)]
    pub(super) output_path: String,
    #[arg(long = "provider-acquisition-local-artifact-path", env = RETIRED_LOCAL_ARTIFACT_PATH_ENV, value_parser = non_blank, hide = true)]
    pub(super) retired_local_artifact_path: Option<String>,
    #[arg(long = "provider-acquisition-replay-request-path", env = foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_REPLAY_REQUEST_PATH, value_parser = non_blank)]
    pub(super) replay_request_path: Option<String>,
    #[arg(long = "provider-acquisition-landing-object-key", env = "FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_LANDING_OBJECT_KEY", value_parser = non_blank)]
    pub(super) landing_object_key: Option<String>,
    #[arg(long = "provider-acquisition-landing-payload-path", env = foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_LANDING_PAYLOAD_PATH, value_parser = non_blank)]
    pub(super) landing_payload_path: Option<String>,
}

/// The Bronze commit of an import, when `FOUNDATION_PLATFORM_PROVIDER_ACQUISITION_COMMIT_BRONZE` is on.
#[derive(clap::Args, Clone, Debug)]
pub struct BronzeCommitSettings {
    #[arg(long = "provider-acquisition-commit-bronze", env = COMMIT_BRONZE_ENV, value_parser = switch, action = clap::ArgAction::Set, default_value = "false")]
    pub(super) commit_bronze: bool,
    #[arg(long = "provider-acquisition-source-slug", env = SOURCE_SLUG_ENV, value_parser = non_blank)]
    pub(super) source_slug: Option<String>,
    #[arg(long = "provider-acquisition-source-name", env = SOURCE_NAME_ENV, value_parser = non_blank)]
    pub(super) source_name: Option<String>,
    #[arg(long = "provider-acquisition-provider", env = PROVIDER_ENV, value_parser = non_blank)]
    pub(super) provider: Option<String>,
    #[arg(long = "provider-acquisition-dataset-name", env = DATASET_NAME_ENV, value_parser = non_blank)]
    pub(super) dataset_name: Option<String>,
    #[arg(long = "provider-acquisition-base-uri", env = BASE_URI_ENV, value_parser = non_blank)]
    pub(super) base_uri: Option<String>,
    #[arg(long = "provider-acquisition-terms-url", env = TERMS_URL_ENV, value_parser = non_blank)]
    pub(super) terms_url: Option<String>,
    #[arg(long = "provider-acquisition-operation", env = OPERATION_ENV, value_parser = non_blank)]
    pub(super) operation: Option<String>,
    #[arg(long = "provider-acquisition-provider-file-id", env = PROVIDER_FILE_ID_ENV, value_parser = non_blank)]
    pub(super) provider_file_id: Option<String>,
    #[arg(long = "provider-acquisition-provider-file-name", env = PROVIDER_FILE_NAME_ENV, value_parser = non_blank)]
    pub(super) provider_file_name: Option<String>,
    #[arg(long = "provider-acquisition-provider-file-period", env = PROVIDER_FILE_PERIOD_ENV, value_parser = non_blank)]
    pub(super) provider_file_period: Option<String>,
    #[arg(long = "provider-acquisition-provider-snapshot-date", env = PROVIDER_SNAPSHOT_DATE_ENV, value_parser = non_blank)]
    pub(super) provider_snapshot_date: Option<String>,
    #[arg(long = "provider-acquisition-provider-updated-at", env = PROVIDER_UPDATED_AT_ENV, value_parser = non_blank)]
    pub(super) provider_updated_at: Option<String>,
    #[arg(long = "provider-acquisition-bronze-key", env = BRONZE_KEY_ENV, value_parser = non_blank)]
    pub(super) bronze_key: Option<String>,
}

impl BronzeCommitSettings {
    /// Each given value under its environment name, for [`super::ProviderAcquisitionBronzeCommitConfig::from_lookup`].
    pub(super) fn given(self) -> std::collections::BTreeMap<&'static str, String> {
        [
            (SOURCE_SLUG_ENV, self.source_slug),
            (SOURCE_NAME_ENV, self.source_name),
            (PROVIDER_ENV, self.provider),
            (DATASET_NAME_ENV, self.dataset_name),
            (BASE_URI_ENV, self.base_uri),
            (TERMS_URL_ENV, self.terms_url),
            (OPERATION_ENV, self.operation),
            (PROVIDER_FILE_ID_ENV, self.provider_file_id),
            (PROVIDER_FILE_NAME_ENV, self.provider_file_name),
            (PROVIDER_FILE_PERIOD_ENV, self.provider_file_period),
            (PROVIDER_SNAPSHOT_DATE_ENV, self.provider_snapshot_date),
            (PROVIDER_UPDATED_AT_ENV, self.provider_updated_at),
            (BRONZE_KEY_ENV, self.bronze_key),
        ]
        .into_iter()
        .filter_map(|(name, value)| Some((name, value?)))
        .collect()
    }
}

/// How a replay import lands: straight into Bronze, and the ledger it commits to.
#[derive(clap::Args, Clone, Debug)]
pub struct ReplaySettings {
    #[arg(long = "provider-acquisition-direct-to-bronze", env = DIRECT_TO_BRONZE_ENV, value_parser = switch, action = clap::ArgAction::Set, default_value = "false")]
    pub(super) direct_to_bronze: bool,
    #[command(flatten)]
    pub(super) database: LedgerDatabase,
}

/// Where a replay stages the provider's bytes while it hashes them.
#[derive(clap::Args, Clone, Debug)]
pub struct StagingDirSetting {
    #[arg(long = "provider-acquisition-staging-dir", env = foundation_shared_kernel::settings::names::PROVIDER_ACQUISITION_STAGING_DIR, value_parser = non_blank, default_value = "target/provider-acquisition-staging")]
    pub(super) staging_dir: String,
}
