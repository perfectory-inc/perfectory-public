//! Configuration and key guards for immutable PMTiles derivatives.
//!
//! This module deliberately does not reuse the generic `R2_*` environment. A tile derivative is
//! a separate storage security boundary: the publisher may create objects, while Martin receives
//! a different read-only credential. No delete or overwrite operation is exposed here.

use anyhow::{bail, ensure, Context};
use foundation_outbox::object_storage::{
    R2KeyNamespace, R2ObjectStorageConfig, RUNTIME_ENVIRONMENT_ENV, STAGING_MULTIPART_THRESHOLD_ENV,
};

use foundation_shared_kernel::settings::{self, setting};

use crate::r2_layout::vector_tile_release_key;

const ACCOUNT_ID: &str = foundation_shared_kernel::settings::names::R2_TILE_DERIVATIVES_ACCOUNT_ID;
const ENDPOINT: &str = foundation_shared_kernel::settings::names::R2_TILE_DERIVATIVES_ENDPOINT;
const BUCKET: &str = foundation_shared_kernel::settings::names::R2_TILE_DERIVATIVES_BUCKET;
const REGION: &str = foundation_shared_kernel::settings::names::R2_TILE_DERIVATIVES_REGION;
const WRITE_ACCESS_KEY: &str = "FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_ACCESS_KEY_ID";
const WRITE_SECRET_KEY: &str = "FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_SECRET_ACCESS_KEY";
const READ_ACCESS_KEY: &str = "FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_ACCESS_KEY_ID";
const READ_SECRET_KEY: &str = "FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_SECRET_ACCESS_KEY";
const PREFIX: &str = foundation_shared_kernel::settings::names::R2_TILE_DERIVATIVES_PREFIX;
// A pair's session token and the command that renews it: on AWS both pairs are the credential
// vendor's short keys on the lane's prefixes (root ADR-0623 §2, ADR-0618 2026-12-09 addendum 5),
// asked again before they expire; on the host they are unset (API token key pairs).
const WRITE_SESSION_TOKEN: &str = "FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_SESSION_TOKEN";
const WRITE_CREDENTIAL_PROCESS: &str =
    "FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_CREDENTIAL_PROCESS";
const READ_SESSION_TOKEN: &str = "FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_SESSION_TOKEN";
const READ_CREDENTIAL_PROCESS: &str =
    "FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_CREDENTIAL_PROCESS";
const DEFAULT_PREFIX: &str = "gold/vector-tiles/releases";
/// Every name the derivative configuration reads; clap is asked for these and no other.
const SETTINGS: [&str; 15] = [
    ACCOUNT_ID,
    ENDPOINT,
    BUCKET,
    WRITE_ACCESS_KEY,
    WRITE_SECRET_KEY,
    READ_ACCESS_KEY,
    READ_SECRET_KEY,
    WRITE_SESSION_TOKEN,
    WRITE_CREDENTIAL_PROCESS,
    READ_SESSION_TOKEN,
    READ_CREDENTIAL_PROCESS,
    PREFIX,
    REGION,
    RUNTIME_ENVIRONMENT_ENV,
    STAGING_MULTIPART_THRESHOLD_ENV,
];

/// Dedicated R2 configuration for PMTiles derivative publication.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TileDerivativeR2Config {
    /// Generic SDK configuration used only for create-only writes.
    pub writer: R2ObjectStorageConfig,
    /// Read-only access key configured on the Martin deployment.
    pub martin_read_access_key_id: String,
    /// Read-only secret configured on the Martin deployment.
    pub martin_read_secret_access_key: String,
    /// The read pair's session token, when it is a short credential.
    pub martin_read_session_token: Option<String>,
    /// The command that renews the read pair, when it is a short credential.
    pub martin_read_credential_process: Option<String>,
    /// Immutable object-key prefix.
    pub object_prefix: String,
}

impl TileDerivativeR2Config {
    /// Loads and validates the dedicated derivative environment.
    pub fn from_env() -> anyhow::Result<Self> {
        let given = settings::load_args(SETTINGS.map(setting))?;
        Self::from_lookup(|name| given.optional(name))
    }

    fn from_lookup(mut lookup: impl FnMut(&str) -> Option<String>) -> anyhow::Result<Self> {
        let account_id = required(&mut lookup, ACCOUNT_ID)?;
        let endpoint = lookup(ENDPOINT)
            .unwrap_or_else(|| format!("https://{account_id}.r2.cloudflarestorage.com"));
        validate_endpoint(&account_id, &endpoint)?;
        let bucket = required(&mut lookup, BUCKET)?;
        validate_bucket(&bucket)?;
        let writer_access_key = required(&mut lookup, WRITE_ACCESS_KEY)?;
        let writer_secret_key = required(&mut lookup, WRITE_SECRET_KEY)?;
        let martin_read_access_key_id = required(&mut lookup, READ_ACCESS_KEY)?;
        let martin_read_secret_access_key = required(&mut lookup, READ_SECRET_KEY)?;
        let writer_session_token = lookup(WRITE_SESSION_TOKEN);
        let martin_read_session_token = lookup(READ_SESSION_TOKEN);
        // Two API-token pairs differ by their access keys. Two R2 temporary credentials minted from
        // one token share the token's id as their access key and differ by their session tokens: on
        // AWS both pairs are the vendor's (ADR-0618 addendum 5; W135 2026-12-10, every AWS bake was
        // refused here).
        ensure!(
            writer_access_key != martin_read_access_key_id
                || matches!(
                    (&writer_session_token, &martin_read_session_token),
                    (Some(writer), Some(reader)) if writer != reader
                ),
            "writer and Martin read credentials must be distinct"
        );
        let object_prefix = lookup(PREFIX).unwrap_or_else(|| DEFAULT_PREFIX.to_owned());
        ensure!(
            object_prefix == DEFAULT_PREFIX,
            "{PREFIX} must be the canonical immutable tile derivative prefix"
        );

        Ok(Self {
            writer: R2ObjectStorageConfig {
                bucket_name: bucket,
                endpoint,
                region: lookup(REGION).unwrap_or_else(|| "auto".to_owned()),
                access_key_id: writer_access_key,
                secret_access_key: writer_secret_key,
                session_token: writer_session_token,
                credential_process: lookup(WRITE_CREDENTIAL_PROCESS),
                namespace: R2KeyNamespace::from_settings(
                    lookup(RUNTIME_ENVIRONMENT_ENV).as_deref(),
                    lookup(STAGING_MULTIPART_THRESHOLD_ENV).as_deref(),
                )?,
            },
            martin_read_access_key_id,
            martin_read_secret_access_key,
            martin_read_session_token,
            martin_read_credential_process: lookup(READ_CREDENTIAL_PROCESS),
            object_prefix,
        })
    }

    /// Derives the immutable object key and prevents callers from choosing an arbitrary path.
    pub fn release_key(&self, publication_unit: &str, release_id: &str) -> anyhow::Result<String> {
        vector_tile_release_key(publication_unit, release_id)
    }

    /// Builds the read-only configuration used by Martin and by the publisher's exact GET gate.
    #[must_use]
    pub fn reader_config(&self) -> R2ObjectStorageConfig {
        R2ObjectStorageConfig {
            bucket_name: self.writer.bucket_name.clone(),
            endpoint: self.writer.endpoint.clone(),
            region: self.writer.region.clone(),
            access_key_id: self.martin_read_access_key_id.clone(),
            secret_access_key: self.martin_read_secret_access_key.clone(),
            session_token: self.martin_read_session_token.clone(),
            credential_process: self.martin_read_credential_process.clone(),
            namespace: self.writer.namespace,
        }
    }
}

/// Validates the dedicated R2 boundary without performing any network operation or write.
pub fn validate_environment() -> anyhow::Result<()> {
    let config = TileDerivativeR2Config::from_env()?;
    let key_shape = config.release_key("parcels", "00000000-0000-7000-8000-000000000001")?;
    println!(
        "tile derivative R2 configuration OK bucket={} prefix={} key_shape={}",
        config.writer.bucket_name, config.object_prefix, key_shape
    );
    Ok(())
}

fn required(lookup: &mut impl FnMut(&str) -> Option<String>, name: &str) -> anyhow::Result<String> {
    lookup(name)
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
        .with_context(|| format!("missing required tile derivative environment variable {name}"))
}

fn validate_endpoint(account_id: &str, endpoint: &str) -> anyhow::Result<()> {
    let account_id = account_id.trim().to_ascii_lowercase();
    let endpoint = endpoint.trim().trim_end_matches('/');
    ensure!(
        account_id.len() == 32 && account_id.bytes().all(|byte| byte.is_ascii_hexdigit()),
        "{ACCOUNT_ID} must be a 32-character hexadecimal account id"
    );
    ensure!(
        endpoint == format!("https://{account_id}.r2.cloudflarestorage.com"),
        "{ENDPOINT} must be the standard Cloudflare R2 S3 endpoint for {ACCOUNT_ID}"
    );
    Ok(())
}

fn validate_bucket(bucket: &str) -> anyhow::Result<()> {
    ensure!(
        bucket.len() >= 3
            && bucket.len() <= 63
            && bucket == bucket.to_ascii_lowercase()
            && bucket
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            && !bucket.starts_with('-')
            && !bucket.ends_with('-')
            && !bucket.contains("--"),
        "{BUCKET} is not a valid R2 bucket name"
    );
    ensure!(
        bucket.contains("tile") || bucket.contains("derivative"),
        "{BUCKET} must be a dedicated tile-derivative bucket"
    );
    for protected in [
        "foundation-platform-lakehouse-prod",
        "gongzzang-lakehouse-prod",
        "foundation-platform-postgres-recovery-prod",
        "agency-public-assets",
        "dawneer-lakehouse-prod",
    ] {
        if bucket == protected {
            bail!("{BUCKET} may not target protected bucket {protected}");
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        TileDerivativeR2Config, DEFAULT_PREFIX, READ_CREDENTIAL_PROCESS, READ_SESSION_TOKEN,
        SETTINGS, WRITE_CREDENTIAL_PROCESS, WRITE_SESSION_TOKEN,
    };
    use std::collections::BTreeMap;

    fn valid() -> BTreeMap<&'static str, String> {
        BTreeMap::from([
            (
                foundation_shared_kernel::settings::names::R2_TILE_DERIVATIVES_ACCOUNT_ID,
                "a".repeat(32),
            ),
            (
                foundation_shared_kernel::settings::names::R2_TILE_DERIVATIVES_BUCKET,
                "perfectory-tiles-prod".to_owned(),
            ),
            (
                "FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_ACCESS_KEY_ID",
                "writer".to_owned(),
            ),
            (
                "FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_SECRET_ACCESS_KEY",
                "writer-secret".to_owned(),
            ),
            (
                "FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_ACCESS_KEY_ID",
                "reader".to_owned(),
            ),
            (
                "FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_SECRET_ACCESS_KEY",
                "reader-secret".to_owned(),
            ),
        ])
    }

    #[test]
    fn requires_separate_writer_and_martin_reader_credentials() {
        let values = valid();
        let config = TileDerivativeR2Config::from_lookup(|name| values.get(name).cloned())
            .expect("valid derivative config");
        assert_eq!(config.object_prefix, DEFAULT_PREFIX);
        assert_ne!(
            config.writer.access_key_id,
            config.martin_read_access_key_id
        );
        let reader = config.reader_config();
        assert_eq!(reader.access_key_id, config.martin_read_access_key_id);
        assert_eq!(reader.bucket_name, config.writer.bucket_name);
        assert_eq!(
            config
                .release_key("parcels", "018f0000-0000-7000-8000-000000000001")
                .unwrap(),
            "gold/vector-tiles/releases/parcels-018f0000-0000-7000-8000-000000000001.pmtiles"
        );
    }

    #[test]
    fn the_short_pairs_names_are_settings_clap_reads() {
        for name in [
            WRITE_SESSION_TOKEN,
            WRITE_CREDENTIAL_PROCESS,
            READ_SESSION_TOKEN,
            READ_CREDENTIAL_PROCESS,
        ] {
            assert!(SETTINGS.contains(&name), "{name} is not read");
        }
    }

    #[test]
    fn short_pairs_carry_their_session_tokens_and_renewing_commands() {
        let mut values = valid();
        for (name, value) in [
            (WRITE_SESSION_TOKEN, "writer-session"),
            (WRITE_CREDENTIAL_PROCESS, "renew writer"),
            (READ_SESSION_TOKEN, "reader-session"),
            (READ_CREDENTIAL_PROCESS, "renew reader"),
        ] {
            values.insert(name, value.to_owned());
        }
        let config = TileDerivativeR2Config::from_lookup(|name| values.get(name).cloned())
            .expect("valid derivative config");
        assert_eq!(
            (
                config.writer.session_token.as_deref(),
                config.writer.credential_process.as_deref()
            ),
            (Some("writer-session"), Some("renew writer"))
        );
        let reader = config.reader_config();
        assert_eq!(
            (
                reader.session_token.as_deref(),
                reader.credential_process.as_deref()
            ),
            (Some("reader-session"), Some("renew reader"))
        );
        let plain = valid();
        let config = TileDerivativeR2Config::from_lookup(|name| plain.get(name).cloned())
            .expect("valid derivative config");
        assert!(
            config.writer.session_token.is_none()
                && config.reader_config().credential_process.is_none()
        );
    }

    #[test]
    fn two_short_pairs_from_one_token_differ_by_their_session_tokens() {
        // R2 temporary credentials carry their parent token's id as their access key (the AWS tile
        // lanes' writer and reader pairs, W135 2026-12-10): their session tokens tell them apart, and
        // the same session token is the same credential.
        let mut values = valid();
        values.insert(
            "FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_ACCESS_KEY_ID",
            "writer".to_owned(),
        );
        values.insert(WRITE_SESSION_TOKEN, "writer-session".to_owned());
        values.insert(READ_SESSION_TOKEN, "reader-session".to_owned());
        assert!(TileDerivativeR2Config::from_lookup(|name| values.get(name).cloned()).is_ok());
        values.insert(READ_SESSION_TOKEN, "writer-session".to_owned());
        assert!(TileDerivativeR2Config::from_lookup(|name| values.get(name).cloned()).is_err());
        values.remove(READ_SESSION_TOKEN);
        assert!(TileDerivativeR2Config::from_lookup(|name| values.get(name).cloned()).is_err());
    }

    #[test]
    fn rejects_protected_bucket_and_credential_reuse() {
        let mut values = valid();
        values.insert(
            foundation_shared_kernel::settings::names::R2_TILE_DERIVATIVES_BUCKET,
            "foundation-platform-lakehouse-prod".to_owned(),
        );
        assert!(TileDerivativeR2Config::from_lookup(|name| values.get(name).cloned()).is_err());

        let mut values = valid();
        values.insert(
            "FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_ACCESS_KEY_ID",
            "writer".to_owned(),
        );
        assert!(TileDerivativeR2Config::from_lookup(|name| values.get(name).cloned()).is_err());
    }
}
