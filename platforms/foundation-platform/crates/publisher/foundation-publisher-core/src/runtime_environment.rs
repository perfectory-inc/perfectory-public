//! Runtime environment policy for operational backend selection.
//!
//! The canonical developer environment uses a dedicated Cloudflare R2 bucket, not a local
//! object-store emulator. Before launch, a developer process may explicitly target production
//! through the guarded pre-launch acknowledgement. Unit tests may still use fakes, but live
//! operational commands must make both their backend target and process context explicit.

use anyhow::{bail, Context};
use foundation_shared_kernel::settings::{self, non_blank};
use lakehouse_domain::LakehouseOwnerService;

/// Environment variable carrying the canonical runtime environment name. The R2 client reads the
/// same variable to choose its key namespace (root ADR-0177), so the name is defined there once.
pub const RUNTIME_ENVIRONMENT_ENV: &str =
    foundation_outbox::object_storage::RUNTIME_ENVIRONMENT_ENV;
/// Environment variable identifying where the process is executing, independently of its backend target.
pub const EXECUTION_CONTEXT_ENV: &str = "FOUNDATION_PLATFORM_EXECUTION_CONTEXT";
/// Explicit acknowledgement required when a developer process targets production before launch.
pub const PRELAUNCH_SHARED_ENV: &str = "FOUNDATION_PLATFORM_PRELAUNCH_SHARED";

/// The runtime context an operational command runs under (root ADR-0410 R1).
///
/// The backend it targets, where the process runs, and the pre-launch acknowledgement. Optional to clap,
/// so a command that needs none parses it too; [`Self::checked`] requires the first two.
#[derive(clap::Args, Clone, Debug, Default)]
pub struct RuntimeContext {
    #[arg(id = "runtime_context_environment", long = "runtime-env", env = RUNTIME_ENVIRONMENT_ENV, value_parser = non_blank)]
    environment: Option<String>,
    #[arg(long = "execution-context", env = EXECUTION_CONTEXT_ENV, value_parser = non_blank)]
    execution_context: Option<String>,
    #[arg(long = "prelaunch-shared", env = PRELAUNCH_SHARED_ENV, value_parser = non_blank)]
    prelaunch_shared: Option<String>,
}

impl RuntimeContext {
    /// The runtime environment, required.
    ///
    /// # Errors
    /// Fails when it is not set or not one of the four.
    pub fn environment(&self) -> anyhow::Result<RuntimeEnvironment> {
        RuntimeEnvironment::parse(self.environment.as_deref().with_context(|| {
            format!("{RUNTIME_ENVIRONMENT_ENV} is required for operational commands")
        })?)
    }

    /// The runtime environment, checked against where the process runs and the pre-launch acknowledgement.
    ///
    /// # Errors
    /// Fails when either is not set or unusable, or when they do not go together.
    pub fn checked(&self) -> anyhow::Result<RuntimeEnvironment> {
        let environment = self.environment()?;
        let context =
            ExecutionContext::parse(self.execution_context.as_deref().with_context(|| {
                format!("{EXECUTION_CONTEXT_ENV} is required for operational commands")
            })?)?;
        let prelaunch_shared = match self.prelaunch_shared.as_deref() {
            None | Some("0") => false,
            Some("1") => true,
            Some(other) => bail!("{PRELAUNCH_SHARED_ENV} must be 0 or 1, got '{other}'"),
        };
        validate_execution_context(environment, context, prelaunch_shared)?;
        Ok(environment)
    }
}

/// Canonical deployment environments understood by Foundation operational commands.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RuntimeEnvironment {
    /// Developer environment using a dedicated R2 bucket.
    Local,
    /// CI environment using isolated test resources.
    Ci,
    /// Pre-production staging: the production bucket and database server, isolated by name — the
    /// `staging/` key namespace and the `foundation_staging` database (root ADR-0177).
    Staging,
    /// Production environment.
    Production,
}

/// Process location/role. This is deliberately separate from [`RuntimeEnvironment`]: a developer
/// process may temporarily target production before launch, but it must say so explicitly.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecutionContext {
    /// A command launched from a developer workstation.
    Developer,
    /// A disposable CI/test runner.
    Ci,
    /// A deployed service or operator runner outside a developer workstation.
    Service,
}

impl ExecutionContext {
    /// Parses the canonical process-context names.
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        match raw.trim() {
            "developer" => Ok(Self::Developer),
            "ci" => Ok(Self::Ci),
            "service" => Ok(Self::Service),
            "" => bail!("{EXECUTION_CONTEXT_ENV} must not be empty"),
            other => bail!(
                "{EXECUTION_CONTEXT_ENV} must be one of developer, ci, service; got '{other}'"
            ),
        }
    }

    /// Returns the stable wire value.
    #[cfg(any(test, feature = "test-fixtures"))]
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Developer => "developer",
            Self::Ci => "ci",
            Self::Service => "service",
        }
    }
}

impl RuntimeEnvironment {
    /// Parses a canonical environment name.
    ///
    /// # Errors
    ///
    /// Returns an error for an empty or unknown value. Aliases are deliberately rejected so an
    /// environment name cannot drift between manifests and runtime code.
    pub fn parse(raw: &str) -> anyhow::Result<Self> {
        match raw.trim() {
            "local" => Ok(Self::Local),
            "ci" => Ok(Self::Ci),
            "staging" => Ok(Self::Staging),
            "production" => Ok(Self::Production),
            "" => bail!("{RUNTIME_ENVIRONMENT_ENV} must not be empty"),
            other => bail!(
                "{RUNTIME_ENVIRONMENT_ENV} must be one of local, ci, staging, production; got '{other}'"
            ),
        }
    }

    /// Reads the required runtime environment from the process environment.
    ///
    /// # Errors
    ///
    /// Returns an error when the variable is missing or invalid.
    pub fn from_env() -> anyhow::Result<Self> {
        settings::load::<RuntimeContext>()?.environment()
    }

    /// Reads and validates both the backend target and the process context.
    ///
    /// A developer process targeting production is accepted only with the explicit pre-launch
    /// acknowledgement. This prevents a copied production bucket from silently becoming a
    /// developer default while preserving the requested pre-launch sharing policy.
    pub fn from_env_with_execution_context() -> anyhow::Result<Self> {
        settings::load::<RuntimeContext>()?.checked()
    }

    /// Returns the stable wire value.
    #[must_use]
    pub const fn wire_name(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Ci => "ci",
            Self::Staging => "staging",
            Self::Production => "production",
        }
    }

    /// Returns the environment-specific Foundation R2 bucket.
    ///
    /// Production deliberately delegates to the lakehouse domain SSOT instead of duplicating its
    /// governed bucket name here. Staging uses the same bucket: the R2 client puts every staging
    /// key under `staging/` and refuses any other (root ADR-0177), so no second bucket, key pair or
    /// account exists for it.
    #[must_use]
    pub const fn foundation_r2_bucket(self) -> &'static str {
        match self {
            Self::Local => "foundation-platform-lakehouse-dev",
            Self::Ci => "foundation-platform-lakehouse-ci",
            Self::Staging | Self::Production => {
                LakehouseOwnerService::FoundationPlatform.production_r2_bucket_name()
            }
        }
    }

    /// Returns whether the runtime is allowed to use a non-R2 catalog storage adapter.
    #[must_use]
    pub const fn allows_catalog_non_r2(self) -> bool {
        matches!(self, Self::Local | Self::Ci)
    }

    /// Returns whether the runtime is allowed to use file-backed Bronze storage.
    #[must_use]
    pub const fn allows_bronze_file_storage(self) -> bool {
        matches!(self, Self::Local | Self::Ci)
    }
}

/// Parses the explicit pre-launch acknowledgement flag.
/// Validates the relationship between process location and backend target.
///
/// The pre-launch acknowledgement is intentionally narrow: it is valid only for a developer
/// process targeting production. CI and deployed services must use their own normal contexts.
pub fn validate_execution_context(
    environment: RuntimeEnvironment,
    context: ExecutionContext,
    prelaunch_shared: bool,
) -> anyhow::Result<()> {
    if prelaunch_shared
        && !(matches!(environment, RuntimeEnvironment::Production)
            && matches!(context, ExecutionContext::Developer))
    {
        bail!(
            "{PRELAUNCH_SHARED_ENV}=1 is valid only for developer execution targeting production"
        );
    }

    if matches!(environment, RuntimeEnvironment::Production)
        && matches!(context, ExecutionContext::Developer)
        && !prelaunch_shared
    {
        bail!(
            "developer execution targeting production requires {PRELAUNCH_SHARED_ENV}=1 until launch"
        );
    }

    if matches!(environment, RuntimeEnvironment::Ci) && !matches!(context, ExecutionContext::Ci) {
        bail!("runtime environment ci requires {EXECUTION_CONTEXT_ENV}=ci");
    }

    if matches!(environment, RuntimeEnvironment::Local) && matches!(context, ExecutionContext::Ci) {
        bail!("runtime environment local cannot use {EXECUTION_CONTEXT_ENV}=ci");
    }

    Ok(())
}

/// Validates the Catalog publisher object-storage driver for an environment.
///
/// # Errors
///
/// Returns an error when staging or production selects the logging adapter, or when the driver
/// name is unknown.
pub fn validate_catalog_driver(
    environment: RuntimeEnvironment,
    driver: &str,
) -> anyhow::Result<()> {
    match driver {
        // Root ADR-0636 §2: no object storage; the events that write objects stay pending (the AWS relay).
        "r2" | "none" => Ok(()),
        "log" if environment.allows_catalog_non_r2() => Ok(()),
        "log" => bail!(
            "{RUNTIME_ENVIRONMENT_ENV}={} requires FOUNDATION_PLATFORM_OBJECT_STORAGE_DRIVER=r2; log is local/CI only",
            environment.wire_name()
        ),
        other => bail!(
            "FOUNDATION_PLATFORM_OBJECT_STORAGE_DRIVER must be 'r2', 'none' or 'log', got '{other}'"
        ),
    }
}

/// Validates the Bronze object-storage driver for an environment.
///
/// # Errors
///
/// Returns an error when staging or production selects file-backed storage, or when the driver
/// name is unknown.
pub fn validate_bronze_driver(environment: RuntimeEnvironment, driver: &str) -> anyhow::Result<()> {
    match driver {
        "r2" => Ok(()),
        "local" if environment.allows_bronze_file_storage() => Ok(()),
        "local" => bail!(
            "{RUNTIME_ENVIRONMENT_ENV}={} requires FOUNDATION_PLATFORM_BRONZE_OBJECT_STORAGE_DRIVER=r2; local is local/CI-only",
            environment.wire_name()
        ),
        other => bail!(
            "FOUNDATION_PLATFORM_BRONZE_OBJECT_STORAGE_DRIVER must be 'r2' or 'local', got '{other}'"
        ),
    }
}

/// Checks that an R2 bucket matches the runtime's governed bucket.
///
/// # Errors
///
/// Returns an error when the configured bucket is empty or belongs to another environment.
pub fn validate_foundation_r2_bucket(
    environment: RuntimeEnvironment,
    bucket: &str,
) -> anyhow::Result<()> {
    let bucket = bucket.trim();
    if bucket.is_empty() {
        bail!("FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET must not be empty")
    }
    let expected = environment.foundation_r2_bucket();
    if bucket != expected {
        bail!(
            "FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET must be {expected} for runtime environment {}, got {bucket}",
            environment.wire_name()
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{validate_bronze_driver, validate_catalog_driver, validate_foundation_r2_bucket};
    use super::{
        validate_execution_context, ExecutionContext, RuntimeEnvironment, EXECUTION_CONTEXT_ENV,
        RUNTIME_ENVIRONMENT_ENV,
    };

    #[test]
    fn parses_only_canonical_environment_names() {
        assert_eq!(
            RuntimeEnvironment::parse("local").unwrap(),
            RuntimeEnvironment::Local
        );
        assert_eq!(
            RuntimeEnvironment::parse("ci").unwrap(),
            RuntimeEnvironment::Ci
        );
        assert_eq!(
            RuntimeEnvironment::parse("staging").unwrap(),
            RuntimeEnvironment::Staging
        );
        assert_eq!(
            RuntimeEnvironment::parse("production").unwrap(),
            RuntimeEnvironment::Production
        );
        assert!(RuntimeEnvironment::parse("prod").is_err());
        assert!(RuntimeEnvironment::parse("").is_err());
        assert!(RuntimeEnvironment::parse("qa")
            .unwrap_err()
            .to_string()
            .contains(RUNTIME_ENVIRONMENT_ENV));
    }

    #[test]
    fn parses_only_canonical_execution_context_names() {
        assert_eq!(
            ExecutionContext::parse("developer").unwrap(),
            ExecutionContext::Developer
        );
        assert_eq!(ExecutionContext::parse("ci").unwrap(), ExecutionContext::Ci);
        assert_eq!(
            ExecutionContext::parse("service").unwrap(),
            ExecutionContext::Service
        );
        assert!(ExecutionContext::parse("").is_err());
        assert!(ExecutionContext::parse("local")
            .unwrap_err()
            .to_string()
            .contains(EXECUTION_CONTEXT_ENV));
    }

    #[test]
    fn developer_production_requires_explicit_prelaunch_acknowledgement() {
        assert!(validate_execution_context(
            RuntimeEnvironment::Production,
            ExecutionContext::Developer,
            false,
        )
        .is_err());
        assert!(validate_execution_context(
            RuntimeEnvironment::Production,
            ExecutionContext::Developer,
            true,
        )
        .is_ok());
        assert!(validate_execution_context(
            RuntimeEnvironment::Production,
            ExecutionContext::Service,
            false,
        )
        .is_ok());
        assert!(validate_execution_context(
            RuntimeEnvironment::Local,
            ExecutionContext::Developer,
            false,
        )
        .is_ok());
    }

    #[test]
    fn prelaunch_acknowledgement_cannot_leak_to_other_contexts() {
        assert!(validate_execution_context(
            RuntimeEnvironment::Local,
            ExecutionContext::Developer,
            true,
        )
        .is_err());
        assert!(
            validate_execution_context(RuntimeEnvironment::Ci, ExecutionContext::Ci, true,)
                .is_err()
        );
    }

    #[test]
    fn maps_non_production_buckets_without_duplicating_production_ssot() {
        assert_eq!(
            RuntimeEnvironment::Local.foundation_r2_bucket(),
            "foundation-platform-lakehouse-dev"
        );
        assert_eq!(
            RuntimeEnvironment::Ci.foundation_r2_bucket(),
            "foundation-platform-lakehouse-ci"
        );
        // Root ADR-0177: staging shares the bucket and is isolated by the key namespace.
        assert_eq!(
            RuntimeEnvironment::Staging.foundation_r2_bucket(),
            RuntimeEnvironment::Production.foundation_r2_bucket()
        );
        assert_eq!(
            RuntimeEnvironment::Production.foundation_r2_bucket(),
            "foundation-platform-lakehouse-prod"
        );
    }

    #[test]
    fn production_rejects_local_and_logging_drivers() {
        assert!(validate_bronze_driver(RuntimeEnvironment::Production, "local").is_err());
        assert!(validate_catalog_driver(RuntimeEnvironment::Production, "log").is_err());
        assert!(validate_bronze_driver(RuntimeEnvironment::Local, "local").is_ok());
        assert!(validate_catalog_driver(RuntimeEnvironment::Ci, "log").is_ok());
        // Root ADR-0636 §2: no object storage holds the object-writing events pending, so it loses no effect.
        assert!(validate_catalog_driver(RuntimeEnvironment::Production, "none").is_ok());
    }

    #[test]
    fn bucket_must_match_runtime_environment() {
        assert!(validate_foundation_r2_bucket(
            RuntimeEnvironment::Local,
            "foundation-platform-lakehouse-dev"
        )
        .is_ok());
        assert!(validate_foundation_r2_bucket(
            RuntimeEnvironment::Local,
            "foundation-platform-lakehouse-prod"
        )
        .is_err());
    }
}
