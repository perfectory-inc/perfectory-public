//! Configuration and key guards for immutable PMTiles derivatives.
//!
//! This module deliberately does not reuse the generic `R2_*` environment. A tile derivative is
//! a separate storage security boundary: the publisher may create objects, while Martin receives
//! a different read-only credential. No delete or overwrite operation is exposed here.

use std::path::Path;

use anyhow::{bail, ensure, Context};
use foundation_outbox::errors::PublishError;
use foundation_outbox::object_storage::{
    ByteStream, ObjectStorageStreamingService, ObjectWriteMode, R2KeyNamespace,
    R2ObjectStorageConfig, StreamingObjectRehash, StreamingPutObjectRequest,
    RUNTIME_ENVIRONMENT_ENV, STAGING_MULTIPART_THRESHOLD_ENV,
};
use sha2::{Digest as _, Sha256};
use tokio::io::AsyncReadExt as _;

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
// vendor's short keys on the lane's prefixes,
// asked again before they expire; on the host they are unset (API token key pairs).
const WRITE_SESSION_TOKEN: &str = "FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_SESSION_TOKEN";
const WRITE_CREDENTIAL_PROCESS: &str =
    "FOUNDATION_PLATFORM_TILE_DERIVATIVES_WRITER_CREDENTIAL_PROCESS";
const READ_SESSION_TOKEN: &str = "FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_SESSION_TOKEN";
const READ_CREDENTIAL_PROCESS: &str =
    "FOUNDATION_PLATFORM_TILE_DERIVATIVES_READER_CREDENTIAL_PROCESS";
const DEFAULT_PREFIX: &str = "gold/vector-tiles/releases";

/// The names one key pair is read by: its key, its secret, and a short pair's session token and renewing command.
struct Pair {
    access_key: &'static str,
    secret_key: &'static str,
    session_token: &'static str,
    credential_process: &'static str,
}

const WRITER: Pair = Pair {
    access_key: WRITE_ACCESS_KEY,
    secret_key: WRITE_SECRET_KEY,
    session_token: WRITE_SESSION_TOKEN,
    credential_process: WRITE_CREDENTIAL_PROCESS,
};
const READER: Pair = Pair {
    access_key: READ_ACCESS_KEY,
    secret_key: READ_SECRET_KEY,
    session_token: READ_SESSION_TOKEN,
    credential_process: READ_CREDENTIAL_PROCESS,
};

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
    /// The same bucket with the read-only pair, which the Martin deployment holds.
    reader: R2ObjectStorageConfig,
    /// Immutable object-key prefix.
    pub object_prefix: String,
}

impl TileDerivativeR2Config {
    /// Loads and validates the dedicated derivative environment.
    pub fn from_env() -> anyhow::Result<Self> {
        let given = settings::load_args(SETTINGS.map(setting))?;
        Self::from_lookup(|name| given.optional(name))
    }

    /// The bucket with the read-only pair alone, for a command that reads what the tile lanes publish.
    ///
    /// # Errors
    /// A setting is missing or names another bucket.
    pub fn reader_from_env() -> anyhow::Result<R2ObjectStorageConfig> {
        let given = settings::load_args(SETTINGS.map(setting))?;
        reached_with(&mut |name| given.optional(name), &READER)
    }

    fn from_lookup(mut lookup: impl FnMut(&str) -> Option<String>) -> anyhow::Result<Self> {
        let writer = reached_with(&mut lookup, &WRITER)?;
        let reader = reached_with(&mut lookup, &READER)?;
        // Two API-token pairs differ by their access keys. Two R2 temporary credentials minted from
        // one token share the token's id as their access key and differ by their session tokens: on
        // AWS both pairs are the vendor's (W135 2026-12-10, every AWS bake was
        // refused here).
        ensure!(
            writer.access_key_id != reader.access_key_id
                || matches!(
                    (&writer.session_token, &reader.session_token),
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
            writer,
            reader,
            object_prefix,
        })
    }

    /// Derives the immutable object key and prevents callers from choosing an arbitrary path.
    pub fn release_key(&self, publication_unit: &str, release_id: &str) -> anyhow::Result<String> {
        vector_tile_release_key(publication_unit, release_id)
    }

    /// The read-only configuration used by Martin and by the publisher's exact GET gate.
    #[must_use]
    pub fn reader_config(&self) -> R2ObjectStorageConfig {
        self.reader.clone()
    }
}

/// The derivative bucket as the holder of `pair` reaches it.
fn reached_with(
    lookup: &mut impl FnMut(&str) -> Option<String>,
    pair: &Pair,
) -> anyhow::Result<R2ObjectStorageConfig> {
    let account_id = required(lookup, ACCOUNT_ID)?;
    let endpoint = lookup(ENDPOINT)
        .unwrap_or_else(|| format!("https://{account_id}.r2.cloudflarestorage.com"));
    validate_endpoint(&account_id, &endpoint)?;
    let bucket_name = required(lookup, BUCKET)?;
    validate_bucket(&bucket_name)?;
    Ok(R2ObjectStorageConfig {
        bucket_name,
        endpoint,
        region: lookup(REGION).unwrap_or_else(|| "auto".to_owned()),
        access_key_id: required(lookup, pair.access_key)?,
        secret_access_key: required(lookup, pair.secret_key)?,
        session_token: lookup(pair.session_token),
        credential_process: lookup(pair.credential_process),
        credential_profile: None,
        namespace: R2KeyNamespace::from_settings(
            lookup(RUNTIME_ENVIRONMENT_ENV).as_deref(),
            lookup(STAGING_MULTIPART_THRESHOLD_ENV).as_deref(),
        )?,
    })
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
        "agency-public-assets",
        "dawneer-lakehouse-prod",
    ] {
        if bucket == protected {
            bail!("{BUCKET} may not target protected bucket {protected}");
        }
    }
    Ok(())
}

/// Uploads `path` create-only to `key` and reads it back whole: a key already there is accepted only
/// when its bytes are this file's.
pub(crate) async fn create_only_upload_and_rehash(
    writer: &dyn ObjectStorageStreamingService,
    reader: &dyn ObjectStorageStreamingService,
    path: &Path,
    key: &str,
) -> anyhow::Result<StreamingObjectRehash> {
    let local = hash_file(path).await?;
    let body = ByteStream::from_path(path)
        .await
        .with_context(|| format!("failed to open PMTiles stream {}", path.display()))?;
    let upload = writer
        .put_streaming_object(StreamingPutObjectRequest {
            key: key.to_owned(),
            content_type: "application/vnd.pmtiles".to_owned(),
            cache_control: "public, max-age=31536000, immutable".to_owned(),
            size_bytes: local.size_bytes,
            body,
            write_mode: ObjectWriteMode::CreateOnly,
            sha256: None,
        })
        .await;
    match upload {
        Ok(()) => {}
        Err(PublishError::ObjectAlreadyExists { key: collided }) if collided == key => {
            // A retry still performs the create-only request; storage rejects the second write.
            // Only a full GET rehash equal to this attempt's local archive may reconcile it.
        }
        Err(error) => {
            return Err(anyhow::Error::new(error))
                .with_context(|| format!("create-only PMTiles upload failed for {key}"));
        }
    }
    let readback = reader
        .read_object_sha256_and_size_by_rehash(key)
        .await
        .with_context(|| format!("exact GET rehash failed for uploaded PMTiles {key}"))?
        .with_context(|| format!("uploaded PMTiles {key} disappeared before registration"))?;
    ensure!(
        readback.checksum_sha256 == local.checksum_sha256
            && readback.size_bytes == local.size_bytes,
        "uploaded PMTiles readback mismatch: local sha256={} bytes={}, stored sha256={} bytes={}",
        local.checksum_sha256,
        local.size_bytes,
        readback.checksum_sha256,
        readback.size_bytes
    );
    Ok(readback)
}

async fn hash_file(path: &Path) -> anyhow::Result<StreamingObjectRehash> {
    let mut file = tokio::fs::File::open(path)
        .await
        .with_context(|| format!("failed to open {} for SHA-256", path.display()))?;
    let mut hasher = Sha256::new();
    let mut size_bytes = 0_u64;
    let mut buffer = vec![0_u8; 1024 * 1024];
    loop {
        let read = file.read(&mut buffer).await?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        size_bytes = size_bytes
            .checked_add(u64::try_from(read)?)
            .context("PMTiles byte count overflowed u64")?;
    }
    ensure!(size_bytes > 0, "PMTiles archive is empty");
    Ok(StreamingObjectRehash {
        checksum_sha256: format!("{:x}", hasher.finalize()),
        size_bytes,
        observed_e_tag: None,
        observed_last_modified: None,
    })
}

#[cfg(test)]
mod tests {
    use super::{
        reached_with, TileDerivativeR2Config, DEFAULT_PREFIX, READER, READ_CREDENTIAL_PROCESS,
        READ_SESSION_TOKEN, SETTINGS, WRITE_CREDENTIAL_PROCESS, WRITE_SESSION_TOKEN,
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
        let reader = config.reader_config();
        assert_eq!(config.writer.access_key_id, "writer");
        assert_eq!(reader.access_key_id, "reader");
        assert_eq!(reader.bucket_name, config.writer.bucket_name);
        assert_eq!(
            config
                .release_key("parcels", "018f0000-0000-7000-8000-000000000001")
                .unwrap(),
            "gold/vector-tiles/releases/parcels-018f0000-0000-7000-8000-000000000001.pmtiles"
        );
    }

    #[test]
    fn a_command_that_only_reads_needs_no_write_pair() {
        let mut values = valid();
        values.retain(|name, _| !name.contains("WRITER"));
        assert!(TileDerivativeR2Config::from_lookup(|name| values.get(name).cloned()).is_err());
        let reader = reached_with(&mut |name| values.get(name).cloned(), &READER)
            .expect("valid read-only config");
        assert_eq!(reader.access_key_id, "reader");
        assert_eq!(reader.bucket_name, "perfectory-tiles-prod");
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

#[cfg(test)]
#[path = "tile_derivative_upload_tests.rs"]
mod upload_tests;
