use std::path::PathBuf;

use crate::runtime_environment::{
    validate_bronze_driver, validate_foundation_r2_bucket, RuntimeContext,
};
use anyhow::{bail, Context};
use async_trait::async_trait;
use collection_application::{
    BronzeRawObjectWriter, BronzeStorageError, BronzeWriteMode, BronzeWriteOutcome,
    BronzeWriteRequest,
};
use foundation_outbox::{
    errors::PublishError,
    object_storage::{ObjectWriteMode, PutObjectRequest, R2ObjectStorageConfig},
    FileObjectStorage, ObjectStorageService, ObjectStorageStreamingService, R2ObjectStorage,
};
use foundation_shared_kernel::settings::{self, non_blank};

/// Thin services-layer adapter bridging the low-level [`ObjectStorageService`] port to the
/// [`BronzeRawObjectWriter`] write seam the [`collection_application::BronzeCommitter`] depends on.
///
/// `catalog-application` must not depend on the concrete object storage adapter, so the committer owns a
/// narrow write port and this adapter maps it to `put_object`. It maps the committer's
/// [`BronzeWriteMode`] to the low-level [`ObjectWriteMode`], stamps `x-amz-meta-sha256`, and
/// translates a `CreateOnly` collision ([`PublishError::ObjectAlreadyExists`]) into
/// [`BronzeWriteOutcome::AlreadyExists`] so the committer runs the recoverable commit protocol
/// instead of failing (ADR 0016).
pub struct BronzeObjectStorageWriter<'a, Storage: ?Sized> {
    storage: &'a Storage,
}

impl<'a, Storage> BronzeObjectStorageWriter<'a, Storage>
where
    Storage: ObjectStorageService + ?Sized,
{
    /// Wraps an existing object storage port as a Bronze raw-object writer.
    pub const fn new(storage: &'a Storage) -> Self {
        Self { storage }
    }
}

#[async_trait]
impl<Storage> BronzeRawObjectWriter for BronzeObjectStorageWriter<'_, Storage>
where
    Storage: ObjectStorageService + ?Sized,
{
    async fn write_object(
        &self,
        request: BronzeWriteRequest,
    ) -> Result<BronzeWriteOutcome, BronzeStorageError> {
        let result = self
            .storage
            .put_object(PutObjectRequest {
                key: request.key,
                body: request.body,
                content_type: request.content_type,
                cache_control: request.cache_control,
                write_mode: map_write_mode(request.write_mode),
                sha256: request.sha256,
            })
            .await;
        match result {
            Ok(()) => Ok(BronzeWriteOutcome::Written),
            // A CreateOnly collision is NOT a failure: report it so the committer reconciles by
            // checksum (idempotent success / recover / quarantine).
            Err(PublishError::ObjectAlreadyExists { .. }) => Ok(BronzeWriteOutcome::AlreadyExists),
            Err(error) => Err(BronzeStorageError(error.to_string())),
        }
    }

    async fn read_object_sha256(&self, key: &str) -> Result<Option<String>, BronzeStorageError> {
        self.storage
            .read_object_sha256(key)
            .await
            .map_err(|error| BronzeStorageError(error.to_string()))
    }
}

/// Maps the committer's write-mode choice to the low-level object-storage policy.
const fn map_write_mode(mode: BronzeWriteMode) -> ObjectWriteMode {
    match mode {
        BronzeWriteMode::CreateOnly => ObjectWriteMode::CreateOnly,
        BronzeWriteMode::OverwriteAllowed => ObjectWriteMode::OverwriteAllowed,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum BronzeObjectStorageDriver {
    R2,
    Local(PathBuf),
}

/// Where Bronze objects go (root ADR-0410 R1).
///
/// R2 unless `local`, and the local root then.
#[derive(clap::Args, Clone, Debug, Default)]
pub struct BronzeStorageSettings {
    #[arg(long = "bronze-object-storage-driver", env = foundation_shared_kernel::settings::names::BRONZE_OBJECT_STORAGE_DRIVER, value_parser = non_blank)]
    driver: Option<String>,
    #[arg(long = "bronze-local-object-root", env = "FOUNDATION_PLATFORM_BRONZE_LOCAL_OBJECT_ROOT", value_parser = non_blank)]
    local_root: Option<String>,
}

impl BronzeStorageSettings {
    /// The driver these settings select.
    ///
    /// # Errors
    /// The driver is neither `r2` nor `local`, or `local` has no root.
    pub fn driver(&self) -> anyhow::Result<BronzeObjectStorageDriver> {
        bronze_object_storage_driver_from_options(
            self.driver.as_deref(),
            self.local_root.as_deref(),
        )
    }
}

/// What a live write's preflight reads.
///
/// The runtime context and the Bronze driver; the writer settings are read only for R2.
#[derive(clap::Args, Clone, Debug, Default)]
pub struct LiveWritePreflightSettings {
    #[command(flatten)]
    runtime: RuntimeContext,
    #[command(flatten)]
    storage: BronzeStorageSettings,
}

pub async fn bronze_object_storage_from_env() -> anyhow::Result<Box<dyn ObjectStorageService>> {
    match settings::load::<BronzeStorageSettings>()?.driver()? {
        BronzeObjectStorageDriver::R2 => Ok(Box::new(R2ObjectStorage::from_env()?)),
        BronzeObjectStorageDriver::Local(root) => Ok(Box::new(FileObjectStorage::new(root)?)),
    }
}

pub async fn bronze_streaming_object_storage_from_env(
) -> anyhow::Result<Box<dyn ObjectStorageStreamingService>> {
    match settings::load::<BronzeStorageSettings>()?.driver()? {
        BronzeObjectStorageDriver::R2 => Ok(Box::new(R2ObjectStorage::from_env()?)),
        BronzeObjectStorageDriver::Local(root) => Ok(Box::new(FileObjectStorage::new(root)?)),
    }
}

/// Builds a Bronze object-storage adapter for a live write after enforcing the shared runtime
/// and bucket preflight. Callers may still run the preflight earlier to fail before a provider
/// download; this second boundary protects the actual write adapter from future call-site drift.
pub async fn live_write_bronze_object_storage_from_env(
) -> anyhow::Result<Box<dyn ObjectStorageService>> {
    live_write_target_preflight()?;
    bronze_object_storage_from_env().await
}

/// Builds a streaming Bronze object-storage adapter for a live write after enforcing the shared
/// runtime and bucket preflight. Keeping the check in the adapter boundary makes it impossible
/// for a new streaming write path to silently select a wrong environment by omitting a manual
/// preflight call.
pub async fn live_write_bronze_streaming_object_storage_from_env(
) -> anyhow::Result<Box<dyn ObjectStorageStreamingService>> {
    live_write_target_preflight()?;
    bronze_streaming_object_storage_from_env().await
}

pub fn bronze_object_storage_driver_from_options(
    driver: Option<&str>,
    local_root: Option<&str>,
) -> anyhow::Result<BronzeObjectStorageDriver> {
    let normalized_driver = driver.unwrap_or("r2").trim().to_ascii_lowercase();
    match normalized_driver.as_str() {
        "r2" => Ok(BronzeObjectStorageDriver::R2),
        "local" => {
            let root = local_root
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .with_context(|| {
                    "FOUNDATION_PLATFORM_BRONZE_LOCAL_OBJECT_ROOT is required when local Bronze object storage is selected"
                })?;
            Ok(BronzeObjectStorageDriver::Local(PathBuf::from(root)))
        }
        "" => bail!("FOUNDATION_PLATFORM_BRONZE_OBJECT_STORAGE_DRIVER must not be empty"),
        other => bail!(
            "FOUNDATION_PLATFORM_BRONZE_OBJECT_STORAGE_DRIVER must be 'r2' or 'local', got '{other}'"
        ),
    }
}

/// Validates a live-write Bronze target *before* the first put and logs exactly what a live run
/// will write to. A misconfigured target (missing R2 credentials, wrong/empty driver) fails fast
/// here instead of mid-run, after a multi-gigabyte download has already streamed from the provider.
///
/// Resolves the storage driver from `FOUNDATION_PLATFORM_BRONZE_OBJECT_STORAGE_DRIVER` (the same env the
/// real storage builders read), and for `r2` requires the full R2 environment that
/// [`R2ObjectStorage::from_env`] needs (`FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET`, `FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID`,
/// `FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY`, and at least one of `FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT` / `FOUNDATION_PLATFORM_R2_LAKEHOUSE_ACCOUNT_ID`). For `r2` it also
/// requires the bucket governed by `FOUNDATION_PLATFORM_RUNTIME_ENV`; production continues to use
/// the lakehouse domain's exact production-bucket SSOT. A wrong-but-present bucket would otherwise
/// pass env-presence checks and let a direct live-write subcommand stream Bronze objects into the
/// wrong environment. The shared preflight covers every live-write entrypoint that calls it.
///
/// Call this from a live-write ingest path only when live write is enabled, before the first put.
///
/// # Errors
/// - the driver env is empty or not `r2`/`local`, or `local` is selected without
///   `FOUNDATION_PLATFORM_BRONZE_LOCAL_OBJECT_ROOT`;
/// - the driver is `r2` and any required R2 environment variable is missing/blank;
/// - `FOUNDATION_PLATFORM_RUNTIME_ENV` is missing or invalid;
/// - the driver is `r2` and `FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET` is not the bucket governed by that runtime environment.
pub fn live_write_target_preflight() -> anyhow::Result<()> {
    preflight(
        &settings::load()?,
        || Ok(R2ObjectStorageConfig::from_env()?),
    )
}

/// [`live_write_target_preflight`] over `given`, with `writer` the lakehouse writer's configuration (clap
/// requires its bucket, key pair and endpoint or account), asked only for R2.
fn preflight(
    given: &LiveWritePreflightSettings,
    writer: impl FnOnce() -> anyhow::Result<R2ObjectStorageConfig>,
) -> anyhow::Result<()> {
    let runtime_environment = given.runtime.checked()?;
    let resolved = given.storage.driver()?;
    let (driver_label, target) = match &resolved {
        BronzeObjectStorageDriver::R2 => {
            validate_bronze_driver(runtime_environment, "r2")?;
            let bucket = writer()
                .context("live-write preflight: the R2 writer settings")?
                .bucket_name;
            validate_foundation_r2_bucket(runtime_environment, &bucket)?;
            ("r2", bucket)
        }
        BronzeObjectStorageDriver::Local(root) => {
            validate_bronze_driver(runtime_environment, "local")?;
            ("local", root.to_string_lossy().replace('\\', "/"))
        }
    };
    tracing::info!(
        driver = driver_label,
        bucket = %target,
        live_write = true,
        "live-write preflight: driver={driver_label} bucket={target} live_write=true"
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use foundation_outbox::object_storage::R2ObjectStorageConfig;
    use foundation_shared_kernel::settings;
    use lakehouse_domain::LakehouseOwnerService;

    use super::preflight;
    use crate::runtime_environment::{
        ExecutionContext, RuntimeEnvironment, EXECUTION_CONTEXT_ENV, PRELAUNCH_SHARED_ENV,
        RUNTIME_ENVIRONMENT_ENV,
    };

    const WRITER_SECRET: &str =
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SECRET_ACCESS_KEY;

    /// A whole R2 live-write environment for `runtime`, writing to `bucket`.
    fn r2_env(runtime: RuntimeEnvironment, bucket: &str) -> BTreeMap<String, String> {
        [
            (RUNTIME_ENVIRONMENT_ENV, runtime.wire_name()),
            (
                EXECUTION_CONTEXT_ENV,
                ExecutionContext::Developer.wire_name(),
            ),
            (
                PRELAUNCH_SHARED_ENV,
                if matches!(runtime, RuntimeEnvironment::Production) {
                    "1"
                } else {
                    "0"
                },
            ),
            (
                foundation_shared_kernel::settings::names::BRONZE_OBJECT_STORAGE_DRIVER,
                "r2",
            ),
            (
                foundation_shared_kernel::settings::names::R2_LAKEHOUSE_BUCKET,
                bucket,
            ),
            (
                foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_ACCESS_KEY_ID,
                "test-access",
            ),
            (WRITER_SECRET, "test-secret"),
            (
                foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ENDPOINT,
                "https://account.r2.cloudflarestorage.com",
            ),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect()
    }

    fn preflight_with(env: &BTreeMap<String, String>) -> anyhow::Result<()> {
        preflight(&settings::from_pairs(env)?, || {
            Ok(R2ObjectStorageConfig::lakehouse_writer(
                &settings::from_pairs(env)?,
            )?)
        })
    }

    fn production_bucket() -> &'static str {
        LakehouseOwnerService::FoundationPlatform.production_r2_bucket_name()
    }

    fn refusal(env: &BTreeMap<String, String>) -> String {
        preflight_with(env)
            .expect_err("the preflight must refuse")
            .chain()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(": ")
    }

    #[test]
    fn a_whole_r2_environment_passes() {
        assert!(
            preflight_with(&r2_env(RuntimeEnvironment::Production, production_bucket())).is_ok()
        );
    }

    #[test]
    fn an_account_id_does_instead_of_an_endpoint() {
        let mut env = r2_env(RuntimeEnvironment::Production, production_bucket());
        env.remove(foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ENDPOINT);
        env.insert(
            foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ACCOUNT_ID.to_owned(),
            "test-account".to_owned(),
        );
        assert!(preflight_with(&env).is_ok());
    }

    #[test]
    fn a_missing_writer_secret_is_named() {
        let mut env = r2_env(RuntimeEnvironment::Production, production_bucket());
        env.remove(WRITER_SECRET);
        let message = refusal(&env);
        assert!(message.contains(WRITER_SECRET), "{message}");
    }

    #[test]
    fn a_blank_bucket_is_named() {
        let mut env = r2_env(RuntimeEnvironment::Production, production_bucket());
        env.insert(
            foundation_shared_kernel::settings::names::R2_LAKEHOUSE_BUCKET.to_owned(),
            "   ".to_owned(),
        );
        let message = refusal(&env);
        assert!(
            message.contains(foundation_shared_kernel::settings::names::R2_LAKEHOUSE_BUCKET),
            "{message}"
        );
    }

    #[test]
    fn r2_needs_an_endpoint_or_an_account() {
        let mut env = r2_env(RuntimeEnvironment::Production, production_bucket());
        env.remove(foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ENDPOINT);
        let message = refusal(&env);
        assert!(
            message.contains(foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ENDPOINT),
            "{message}"
        );
    }

    /// A wrong-but-present bucket fails the preflight naming the expected and the actual bucket: without
    /// this gate a direct live-write subcommand could stream Bronze objects into the wrong bucket.
    #[test]
    fn a_wrong_bucket_is_refused_naming_expected_and_actual() {
        let wrong = "foundation-platform-bronze";
        let message = refusal(&r2_env(RuntimeEnvironment::Production, wrong));
        assert!(message.contains(production_bucket()), "{message}");
        assert!(message.contains(wrong), "{message}");
    }

    #[test]
    fn the_local_runtime_writes_its_own_r2_bucket() {
        let bucket = RuntimeEnvironment::Local.foundation_r2_bucket();
        assert!(preflight_with(&r2_env(RuntimeEnvironment::Local, bucket)).is_ok());
    }

    #[test]
    fn a_live_write_needs_its_runtime_context() {
        let env: BTreeMap<String, String> = [
            (
                foundation_shared_kernel::settings::names::BRONZE_OBJECT_STORAGE_DRIVER,
                "local",
            ),
            (
                "FOUNDATION_PLATFORM_BRONZE_LOCAL_OBJECT_ROOT",
                "target/bronze-live-write-context-test",
            ),
        ]
        .into_iter()
        .map(|(name, value)| (name.to_owned(), value.to_owned()))
        .collect();
        let message = refusal(&env);
        assert!(message.contains(RUNTIME_ENVIRONMENT_ENV), "{message}");
    }
}
