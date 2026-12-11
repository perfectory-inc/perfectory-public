//! The platform's work store (W140, contract `collect.work_store`): an S3 bucket in the account's Region where a
//! run hands its intermediate files from one step to the next (a Silver export's parts to its commit).
//!
//! Every byte an AWS task writes to R2 leaves AWS as internet egress (2026-12-01..11: 373 GB of `work/` handoffs,
//! measured on R2's own analytics), and a handoff is read back by the same run, so it never had to leave. The work
//! store is in the tasks' Region and reached through the VPC's S3 gateway endpoint (infra/aws work.tf): no egress,
//! no NAT, and its objects expire by the bucket's lifecycle. A lane may name only the `work/<source>/` prefixes its
//! contract declares (its run role's policy, infra/aws collect.tf).
//!
//! The client is this crate's S3 adapter with AWS's own defaults: the Region's endpoint, virtual-hosted addressing and
//! the SDK's default credential chain, which in a task is the task role's (no key in the environment).

use aws_config::default_provider::credentials::DefaultCredentialsChain;
use aws_credential_types::provider::{ProvideCredentials as _, SharedCredentialsProvider};
use aws_sdk_s3::{
    config::{retry::RetryConfig, BehaviorVersion, Region},
    Client,
};
use foundation_shared_kernel::settings;

use crate::errors::PublishError;

use super::{
    namespace, read_retry, request_timeouts, R2KeyNamespace, R2ObjectStorage, R2_FIRST_BYTE_TIMEOUT,
};

/// The work store's bucket (`collect_lane` sets it for a lane that declares `work/` prefixes).
pub const WORK_BUCKET_ENV: &str = "FOUNDATION_PLATFORM_WORK_BUCKET";
/// The work store's Region.
pub const WORK_REGION_ENV: &str = "FOUNDATION_PLATFORM_WORK_REGION";

/// Where the work store is.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WorkStoreSettings {
    /// The bucket.
    pub bucket: String,
    /// The bucket's Region, the tasks' own.
    pub region: String,
}

impl WorkStoreSettings {
    /// The work store the environment names.
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when either setting is missing or blank.
    pub fn from_env() -> Result<Self, PublishError> {
        let read = |name: &str| {
            settings::one(name)
                .map_err(|error| PublishError::Infrastructure(format!("{name}: {error}")))?
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| {
                    PublishError::Infrastructure(format!(
                        "{name} is not set: the lane declares no work/ prefix (contract collect.work_store)"
                    ))
                })
        };
        Ok(Self {
            bucket: read(WORK_BUCKET_ENV)?,
            region: read(WORK_REGION_ENV)?,
        })
    }

    /// `s3://<bucket>/<key>`: the URL a `DuckDB` stage reads or writes a handoff object by.
    #[must_use]
    pub fn url(&self, key: &str) -> String {
        format!("s3://{}/{}", self.bucket, key.trim_start_matches('/'))
    }
}

/// The credentials the work store is reached with, resolved once: for a reader that cannot ask the SDK's chain
/// itself (a `DuckDB` secret holds them as text).
#[derive(Clone)]
pub struct WorkStoreCredentials {
    /// The access key id.
    pub access_key_id: String,
    /// The secret access key.
    pub secret_access_key: String,
    /// The session token of temporary credentials (a task role's always has one).
    pub session_token: Option<String>,
}

impl std::fmt::Debug for WorkStoreCredentials {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("WorkStoreCredentials")
            .field("access_key_id", &self.access_key_id)
            .finish_non_exhaustive()
    }
}

async fn credentials_provider(settings: &WorkStoreSettings) -> SharedCredentialsProvider {
    SharedCredentialsProvider::new(
        DefaultCredentialsChain::builder()
            .region(Region::new(settings.region.clone()))
            .build()
            .await,
    )
}

/// The work store's credentials as the SDK's default chain gives them now.
///
/// # Errors
///
/// Returns `PublishError` when no provider of the chain has credentials.
pub async fn work_store_credentials(
    settings: &WorkStoreSettings,
) -> Result<WorkStoreCredentials, PublishError> {
    let credentials = credentials_provider(settings)
        .await
        .provide_credentials()
        .await
        .map_err(|error| {
            PublishError::Infrastructure(format!("no credentials for the work store: {error}"))
        })?;
    Ok(WorkStoreCredentials {
        access_key_id: credentials.access_key_id().to_owned(),
        secret_access_key: credentials.secret_access_key().to_owned(),
        session_token: credentials.session_token().map(str::to_owned),
    })
}

impl R2ObjectStorage {
    /// The work store's client: the same adapter, on AWS S3 in `settings.region` with the default credential chain
    /// (which renews a task role's credentials itself), held to the environment's key namespace (root ADR-0177).
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when the key namespace setting is unusable.
    pub async fn work_store(settings: &WorkStoreSettings) -> Result<Self, PublishError> {
        let key_namespace = R2KeyNamespace::from_env()?;
        let config = aws_sdk_s3::Config::builder()
            .behavior_version(BehaviorVersion::latest())
            .region(Region::new(settings.region.clone()))
            .credentials_provider(credentials_provider(settings).await)
            .retry_config(RetryConfig::standard().with_max_attempts(8))
            .timeout_config(request_timeouts(Some(R2_FIRST_BYTE_TIMEOUT)))
            .interceptor(namespace::R2NamespaceInterceptor::new(
                key_namespace,
                settings.bucket.clone(),
            ))
            .build();
        Ok(Self {
            client: Client::from_conf(config),
            bucket_name: settings.bucket.clone(),
            namespace: key_namespace,
            read_policy: read_retry::R2ReadPolicy::ADR_0102,
        })
    }

    /// The work store's client from the environment ([`WorkStoreSettings::from_env`]).
    ///
    /// # Errors
    ///
    /// Returns `PublishError` when a setting is missing or unusable.
    pub async fn work_store_from_env() -> Result<Self, PublishError> {
        Self::work_store(&WorkStoreSettings::from_env()?).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_handoff_url_is_the_bucket_and_the_key() {
        let store = WorkStoreSettings {
            bucket: "perfectory-platform-work-000000000000".to_owned(),
            region: "ap-northeast-2".to_owned(),
        };
        assert_eq!(
            store.url("work/x/part-0001.parquet"),
            "s3://perfectory-platform-work-000000000000/work/x/part-0001.parquet"
        );
        assert_eq!(
            store.url("/work/x"),
            "s3://perfectory-platform-work-000000000000/work/x"
        );
    }

    #[test]
    fn credentials_never_print_their_secret() {
        let shown = format!(
            "{:?}",
            WorkStoreCredentials {
                access_key_id: "AKIAEXAMPLE".to_owned(),
                secret_access_key: "secret-value".to_owned(),
                session_token: Some("token-value".to_owned()),
            }
        );
        assert!(shown.contains("AKIAEXAMPLE"));
        assert!(!shown.contains("secret-value") && !shown.contains("token-value"));
    }
}
