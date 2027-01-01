use std::{
    fs,
    path::{Path, PathBuf},
};

use anyhow::Context;
use serde::Serialize;
use serde_json::Value as JsonValue;

pub fn read_json(path: &Path, label: &str) -> anyhow::Result<JsonValue> {
    let bytes =
        fs::read(path).with_context(|| format!("failed to read {label} {}", path.display()))?;
    serde_json::from_slice(strip_utf8_bom(&bytes))
        .with_context(|| format!("failed to parse {label} {}", path.display()))
}

/// Writes `value` as pretty JSON at `path`, whole or not at all.
///
/// The bytes go to a hidden file beside it, renamed over `path`: a command stopped at any instant
/// leaves the old file or the new one, never a cut one. A collector's state is such a file, and a
/// stopped run on AWS saves it as it stands (`collect_lane.py`, W119c).
pub fn write_json_file<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create report directory {}", parent.display()))?;
    }
    let bytes = serde_json::to_vec_pretty(value).context("failed to serialize JSON report")?;
    let mut staging = std::ffi::OsString::from(".");
    staging.push(
        path.file_name()
            .context("a JSON file's path names a file")?,
    );
    staging.push(".tmp");
    let staging = path.with_file_name(staging);
    fs::write(&staging, bytes).with_context(|| format!("failed to write {}", staging.display()))?;
    fs::rename(&staging, path).with_context(|| format!("failed to install {}", path.display()))
}

/// The repository checkout a command reads its contracts from.
///
/// `FOUNDATION_PLATFORM_REPO_ROOT`, the working directory when unset.
#[derive(clap::Args, Clone, Debug)]
pub struct RepoRoot {
    #[arg(id = "repo_root", long = "repo-root", env = foundation_shared_kernel::settings::names::REPO_ROOT, value_parser = foundation_shared_kernel::settings::non_blank, default_value = ".")]
    checkout: String,
}

impl RepoRoot {
    /// The checkout, as given.
    #[must_use]
    pub fn path(&self) -> PathBuf {
        PathBuf::from(&self.checkout)
    }
}

/// A required setting read by its name alone (`settings::required`), for the files that still name
/// it this way: `legal_dong_pairing_load`, `parcel_registry_load` and `tile_assets` in the outbox
/// publisher. It goes when they declare their settings.
///
/// # Errors
/// Refuses the run when the variable is unset, blank or not UTF-8.
pub fn required_env_value(name: &str) -> anyhow::Result<String> {
    Ok(foundation_shared_kernel::settings::required(name)?)
}

/// Name of the shared opt-in force-refetch flag, read by [`bronze_force_refetch_enabled`].
pub const BRONZE_FORCE_REFETCH_ENV: &str =
    foundation_shared_kernel::settings::names::BRONZE_FORCE_REFETCH;

/// Whether the operator has opted in to forcing a re-download of bulk-file Bronze objects whose
/// `source_partition_key` (request fingerprint, which includes `provider_file_id`) already exists.
///
/// Default off (returns `false` when unset/blank), preserving the request-fingerprint pre-download
/// skip. When set, bulk-file ingest BYPASSES that skip and re-downloads, so the post-download SHA256
/// content check runs again — a full or hash-verified snapshot is the correctness baseline. This is
/// the escape hatch for the rare case a provider reuses a file id with changed bytes (the
/// `provider_file_id` content-stability assumption).
///
/// # Errors
/// Bails when the variable is present but is not one of the accepted boolean tokens.
pub fn bronze_force_refetch_enabled() -> anyhow::Result<bool> {
    Ok(foundation_shared_kernel::settings::one_switch(BRONZE_FORCE_REFETCH_ENV)?.unwrap_or(false))
}

fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

#[cfg(test)]
mod bronze_force_refetch_tests {
    use super::{bronze_force_refetch_enabled, BRONZE_FORCE_REFETCH_ENV};

    #[test]
    fn bronze_force_refetch_defaults_off_and_honors_the_flag() -> anyhow::Result<()> {
        // Fixed env name (no other test reads it), saved/restored so the suite stays clean.
        let saved = foundation_shared_kernel::settings::one(BRONZE_FORCE_REFETCH_ENV)
            .ok()
            .flatten();

        std::env::remove_var(BRONZE_FORCE_REFETCH_ENV);
        assert!(
            !bronze_force_refetch_enabled()?,
            "unset must default to off"
        );

        std::env::set_var(BRONZE_FORCE_REFETCH_ENV, "1");
        assert!(
            bronze_force_refetch_enabled()?,
            "1 must enable force-refetch"
        );

        std::env::set_var(BRONZE_FORCE_REFETCH_ENV, "0");
        assert!(!bronze_force_refetch_enabled()?, "0 must keep it off");

        std::env::set_var(BRONZE_FORCE_REFETCH_ENV, "maybe");
        assert!(
            bronze_force_refetch_enabled().is_err(),
            "an unrecognized token must be a hard error, not silently off"
        );

        match saved {
            Some(value) => std::env::set_var(BRONZE_FORCE_REFETCH_ENV, value),
            None => std::env::remove_var(BRONZE_FORCE_REFETCH_ENV),
        }
        Ok(())
    }
}
