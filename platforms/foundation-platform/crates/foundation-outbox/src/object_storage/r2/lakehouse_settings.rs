//! The lakehouse bucket's settings, declared as clap arguments the environment gives
//! (`foundation_shared_kernel::settings`, root ADR-0410 R1).
//!
//! A command flattens the parts it uses ([`LakehouseBucket`] once, and the key pair it reads or writes with),
//! so what it says it needs (`describe-requirements`) is what clap refuses it without. A caller its command
//! does not give them to yet loads them from the environment with the same declaration
//! (`R2ObjectStorageConfig::from_env`, [`LakehouseWriterSettings`]).

use foundation_shared_kernel::settings::{self, non_blank};

use super::{R2KeyNamespace, R2ObjectStorageConfig};
use super::{RUNTIME_ENVIRONMENT_ENV, STAGING_MULTIPART_THRESHOLD_ENV};
use crate::errors::PublishError;

const ENDPOINT: &str = foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ENDPOINT;
const ACCOUNT_ID: &str = foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ACCOUNT_ID;
const BUCKET: &str = foundation_shared_kernel::settings::names::R2_LAKEHOUSE_BUCKET;
const REGION: &str = foundation_shared_kernel::settings::names::R2_LAKEHOUSE_REGION;
const WRITER_KEY: &str = foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_ACCESS_KEY_ID;
const WRITER_SECRET: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SECRET_ACCESS_KEY;
const READER_KEY: &str = foundation_shared_kernel::settings::names::LAKEHOUSE_READER_ACCESS_KEY_ID;
const READER_SECRET: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_READER_SECRET_ACCESS_KEY;
// With R2's temporary credentials, the key pair's session token (root ADR-0616 A2).
const WRITER_SESSION: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SESSION_TOKEN;
const READER_SESSION: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_READER_SESSION_TOKEN;
// A command for fresh temporary credentials, asked again before they expire (credential_process, W101c).
const WRITER_PROCESS: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_CREDENTIAL_PROCESS;
const READER_PROCESS: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_READER_CREDENTIAL_PROCESS;

/// The part of a bucket a client names (root ADR-0177): the runtime environment and the staging
/// multipart threshold.
#[derive(clap::Args, Clone, Debug, Default, Eq, PartialEq)]
pub struct KeyNamespaceSettings {
    /// `staging` names only the staging prefix.
    #[arg(long = "runtime-env", env = RUNTIME_ENVIRONMENT_ENV, value_parser = non_blank)]
    pub runtime_environment: Option<String>,
    /// Streaming puts at or above this many bytes go multipart; staging only.
    #[arg(
        long = "r2-staging-multipart-threshold-bytes",
        env = STAGING_MULTIPART_THRESHOLD_ENV,
        value_parser = non_blank
    )]
    pub staging_multipart_threshold: Option<String>,
}

impl KeyNamespaceSettings {
    /// The namespace these settings name.
    ///
    /// # Errors
    /// Returns `PublishError` when the threshold is set outside staging or is not a byte count in range.
    pub fn namespace(&self) -> Result<R2KeyNamespace, PublishError> {
        R2KeyNamespace::from_settings(
            self.runtime_environment.as_deref(),
            self.staging_multipart_threshold.as_deref(),
        )
    }
}

/// Where the lakehouse bucket is, and the part of it a client names: what the writer and the reader share.
#[derive(clap::Args, Clone, Debug, Eq, PartialEq)]
pub struct LakehouseBucket {
    #[command(flatten)]
    address: LakehouseAddress,
    /// The bucket's name.
    #[arg(long = "r2-lakehouse-bucket", env = BUCKET, value_parser = non_blank)]
    bucket: String,
    /// The region the SDK is given.
    #[arg(long = "r2-lakehouse-region", env = REGION, value_parser = non_blank, default_value = "auto")]
    region: String,
    #[command(flatten)]
    namespace: KeyNamespaceSettings,
}

/// The bucket's S3 endpoint, or the account it is made from: either will do.
#[derive(clap::Args, Clone, Debug, Eq, PartialEq)]
#[group(id = "r2_lakehouse_address", required = true, multiple = true)]
struct LakehouseAddress {
    #[arg(long = "r2-lakehouse-endpoint", env = ENDPOINT, value_parser = non_blank)]
    endpoint: Option<String>,
    #[arg(long = "r2-lakehouse-account-id", env = ACCOUNT_ID, value_parser = non_blank)]
    account_id: Option<String>,
}

/// The writer key pair (reads and writes the lakehouse bucket).
#[derive(clap::Args, Clone)]
pub struct LakehouseWriterKeys {
    #[arg(id = "writer_access_key_id", long = "lakehouse-writer-access-key-id", env = WRITER_KEY, value_parser = non_blank, hide_env_values = true)]
    access_key_id: String,
    #[arg(id = "writer_secret_access_key", long = "lakehouse-writer-secret-access-key", env = WRITER_SECRET, value_parser = non_blank, hide_env_values = true)]
    secret_access_key: String,
    #[arg(id = "writer_session_token", long = "lakehouse-writer-session-token", env = WRITER_SESSION, value_parser = non_blank, hide_env_values = true)]
    session_token: Option<String>,
    #[arg(id = "writer_credential_process", long = "lakehouse-writer-credential-process", env = WRITER_PROCESS, value_parser = non_blank)]
    credential_process: Option<String>,
}

/// The read-only key pair (root ADR-0152).
#[derive(clap::Args, Clone)]
pub struct LakehouseReaderKeys {
    #[arg(id = "reader_access_key_id", long = "lakehouse-reader-access-key-id", env = READER_KEY, value_parser = non_blank, hide_env_values = true)]
    access_key_id: String,
    #[arg(id = "reader_secret_access_key", long = "lakehouse-reader-secret-access-key", env = READER_SECRET, value_parser = non_blank, hide_env_values = true)]
    secret_access_key: String,
    #[arg(id = "reader_session_token", long = "lakehouse-reader-session-token", env = READER_SESSION, value_parser = non_blank, hide_env_values = true)]
    session_token: Option<String>,
    #[arg(id = "reader_credential_process", long = "lakehouse-reader-credential-process", env = READER_PROCESS, value_parser = non_blank)]
    credential_process: Option<String>,
}

/// What reading and writing the lakehouse bucket needs: the bucket and the writer key pair.
#[derive(clap::Args, Clone)]
pub struct LakehouseWriterSettings {
    #[command(flatten)]
    #[allow(missing_docs)]
    pub bucket: LakehouseBucket,
    #[command(flatten)]
    #[allow(missing_docs)]
    pub keys: LakehouseWriterKeys,
}

/// What only reading the lakehouse bucket needs: the bucket and the read-only key pair.
#[derive(clap::Args, Clone)]
pub struct LakehouseReaderSettings {
    #[command(flatten)]
    #[allow(missing_docs)]
    pub bucket: LakehouseBucket,
    #[command(flatten)]
    #[allow(missing_docs)]
    pub keys: LakehouseReaderKeys,
}

/// The database recovery bucket's read-only settings, the variables
/// `/etc/foundation-platform/recovery.env` carries (scripts/recovery/identity-backup-lib.sh).
#[derive(clap::Args, Clone)]
pub struct PostgresRecoveryReaderSettings {
    #[arg(
        long = "r2-postgres-recovery-endpoint-host",
        env = "FOUNDATION_PLATFORM_R2_POSTGRES_RECOVERY_ENDPOINT_HOST",
        value_parser = non_blank
    )]
    recovery_endpoint_host: String,
    #[arg(
        long = "r2-postgres-recovery-bucket",
        env = "FOUNDATION_PLATFORM_R2_POSTGRES_RECOVERY_BUCKET",
        value_parser = non_blank
    )]
    recovery_bucket: String,
    #[arg(
        long = "postgres-recovery-reader-access-key-id",
        env = "FOUNDATION_PLATFORM_POSTGRES_RECOVERY_READER_ACCESS_KEY_ID",
        value_parser = non_blank,
        hide_env_values = true
    )]
    recovery_access_key_id: String,
    #[arg(
        long = "postgres-recovery-reader-secret-access-key",
        env = "FOUNDATION_PLATFORM_POSTGRES_RECOVERY_READER_SECRET_ACCESS_KEY",
        value_parser = non_blank,
        hide_env_values = true
    )]
    recovery_secret_access_key: String,
    #[command(flatten)]
    namespace: KeyNamespaceSettings,
}

/// A settings refusal in the journal's words: what is wrong and the names, never a value.
pub(super) fn refused(error: &clap::Error) -> PublishError {
    PublishError::Infrastructure(format!(
        "lakehouse bucket settings: {}",
        settings::refusal(error)
    ))
}

impl R2ObjectStorageConfig {
    /// The lakehouse configuration with the writer key pair.
    ///
    /// # Errors
    /// Returns `PublishError` when the staging multipart threshold is not usable.
    pub fn lakehouse_writer(settings: &LakehouseWriterSettings) -> Result<Self, PublishError> {
        let keys = &settings.keys;
        lakehouse(
            &settings.bucket,
            [&keys.access_key_id, &keys.secret_access_key],
            [
                keys.session_token.as_deref(),
                keys.credential_process.as_deref(),
            ],
        )
    }

    /// The lakehouse configuration with the read-only key pair.
    ///
    /// # Errors
    /// Returns `PublishError` when the staging multipart threshold is not usable.
    pub fn lakehouse_reader(settings: &LakehouseReaderSettings) -> Result<Self, PublishError> {
        let keys = &settings.keys;
        lakehouse(
            &settings.bucket,
            [&keys.access_key_id, &keys.secret_access_key],
            [
                keys.session_token.as_deref(),
                keys.credential_process.as_deref(),
            ],
        )
    }

    /// The database recovery bucket's configuration with its read-only key pair.
    ///
    /// # Errors
    /// Returns `PublishError` when the staging multipart threshold is not usable.
    pub fn postgres_recovery_reader(
        settings: &PostgresRecoveryReaderSettings,
    ) -> Result<Self, PublishError> {
        Ok(Self {
            bucket_name: settings.recovery_bucket.clone(),
            endpoint: format!("https://{}", settings.recovery_endpoint_host),
            region: "auto".to_owned(),
            access_key_id: settings.recovery_access_key_id.clone(),
            secret_access_key: settings.recovery_secret_access_key.clone(),
            session_token: None,
            credential_process: None,
            namespace: settings.namespace.namespace()?,
        })
    }
}

fn lakehouse(
    bucket: &LakehouseBucket,
    [key, secret]: [&str; 2],
    [session, process]: [Option<&str>; 2],
) -> Result<R2ObjectStorageConfig, PublishError> {
    let address = &bucket.address;
    let endpoint = match (&address.endpoint, &address.account_id) {
        (Some(endpoint), _) => endpoint.clone(),
        (None, Some(account)) => format!("https://{account}.r2.cloudflarestorage.com"),
        // clap refuses the group without either.
        (None, None) => {
            return Err(PublishError::Infrastructure(format!(
                "one of the {ENDPOINT}, {ACCOUNT_ID} environment variables is required"
            )))
        }
    };
    Ok(R2ObjectStorageConfig {
        bucket_name: bucket.bucket.clone(),
        endpoint,
        region: bucket.region.clone(),
        access_key_id: key.to_owned(),
        secret_access_key: secret.to_owned(),
        session_token: session.map(str::to_owned),
        credential_process: process.map(str::to_owned),
        namespace: bucket.namespace.namespace()?,
    })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use clap::Args as _;
    use foundation_shared_kernel::settings::{from_pairs, requirements};

    use super::*;

    /// Every name the settings `T` say must be there (the first of a one-of), and nothing optional.
    fn exactly<T: clap::Args>() -> BTreeMap<String, String> {
        requirements(&T::augment_args(clap::Command::new("settings")))
            .iter()
            .filter_map(|line| match line.split_once(' ') {
                Some(("required" | "one-of", names)) => names.split(' ').next(),
                _ => None,
            })
            .map(|name| {
                (
                    name.to_owned(),
                    format!("synthetic-{}", name.to_lowercase()),
                )
            })
            .collect()
    }

    fn writer(pairs: &BTreeMap<String, String>) -> Result<R2ObjectStorageConfig, PublishError> {
        R2ObjectStorageConfig::lakehouse_writer(&from_pairs(pairs).map_err(|e| refused(&e))?)
    }

    fn reader(pairs: &BTreeMap<String, String>) -> Result<R2ObjectStorageConfig, PublishError> {
        R2ObjectStorageConfig::lakehouse_reader(&from_pairs(pairs).map_err(|e| refused(&e))?)
    }

    type Load = fn(&BTreeMap<String, String>) -> Result<R2ObjectStorageConfig, PublishError>;

    fn loaders() -> [(BTreeMap<String, String>, Load); 2] {
        [
            (exactly::<LakehouseWriterSettings>(), writer),
            (exactly::<LakehouseReaderSettings>(), reader),
        ]
    }

    #[test]
    fn what_is_declared_is_enough_and_every_declared_name_is_needed() {
        for (enough, load) in loaders() {
            assert!(load(&enough).is_ok(), "the declared names alone load");
            for name in enough.keys() {
                let mut without = enough.clone();
                without.remove(name);
                let refused = load(&without).err().map(|error| error.to_string());
                assert!(
                    refused
                        .as_deref()
                        .is_some_and(|message| message.contains(name.as_str())),
                    "without {name}: {refused:?}"
                );
            }
        }
    }

    #[test]
    fn the_writer_needs_the_bucket_and_its_pair_and_names_the_rest() {
        assert_eq!(
            requirements(&LakehouseWriterSettings::augment_args(clap::Command::new(
                "w"
            ))),
            [
                format!("one-of {ENDPOINT} {ACCOUNT_ID}"),
                format!("required {BUCKET}"),
                format!("optional {REGION}"),
                format!("optional {RUNTIME_ENVIRONMENT_ENV}"),
                format!("optional {STAGING_MULTIPART_THRESHOLD_ENV}"),
                format!("required {WRITER_KEY}"),
                format!("required {WRITER_SECRET}"),
                format!("optional {WRITER_SESSION}"),
                format!("optional {WRITER_PROCESS}"),
            ]
        );
    }

    #[test]
    fn either_address_will_do_and_the_refusal_names_both() -> Result<(), PublishError> {
        let mut by_account = exactly::<LakehouseWriterSettings>();
        by_account.remove(ENDPOINT);
        let refused = writer(&by_account)
            .err()
            .map(|error| error.to_string())
            .unwrap_or_default();
        assert!(
            refused.contains(ENDPOINT) && refused.contains(ACCOUNT_ID),
            "{refused}"
        );
        by_account.insert(ACCOUNT_ID.to_owned(), "synthetic".to_owned());
        let config = writer(&by_account)?;
        assert_eq!(
            config.endpoint,
            "https://synthetic.r2.cloudflarestorage.com"
        );
        assert_eq!(config.region, "auto");
        Ok(())
    }

    #[test]
    fn a_blank_setting_is_refused_by_name_not_read_as_unset() {
        let mut blank = exactly::<LakehouseWriterSettings>();
        blank.insert(WRITER_SESSION.to_owned(), "  ".to_owned());
        let refused = writer(&blank).err().map(|error| error.to_string());
        assert!(
            refused
                .as_deref()
                .is_some_and(|message| message.contains(WRITER_SESSION)),
            "{refused:?}"
        );
    }

    #[test]
    fn a_pair_takes_its_own_session_token_and_none_without_one() -> Result<(), PublishError> {
        for ((mut source, load), session) in
            loaders().into_iter().zip([WRITER_SESSION, READER_SESSION])
        {
            assert_eq!(
                load(&source)?.session_token,
                None,
                "an API token's pair has none"
            );
            source.insert(session.to_owned(), "synthetic-session".to_owned());
            assert_eq!(
                load(&source)?.session_token.as_deref(),
                Some("synthetic-session"),
                "{session}"
            );
        }
        // Neither pair takes the other's token.
        let mut only_writer = exactly::<LakehouseWriterSettings>();
        only_writer.insert(READER_SESSION.to_owned(), "synthetic-session".to_owned());
        assert_eq!(writer(&only_writer)?.session_token, None);
        Ok(())
    }

    #[test]
    fn the_reader_never_takes_the_writer_pair() -> Result<(), PublishError> {
        let mut both = exactly::<LakehouseReaderSettings>();
        both.extend(exactly::<LakehouseWriterSettings>());
        let read = reader(&both)?;
        assert_eq!(read.access_key_id, both[READER_KEY]);
        assert_eq!(read.secret_access_key, both[READER_SECRET]);
        assert_eq!(writer(&both)?.access_key_id, both[WRITER_KEY]);
        Ok(())
    }
}
