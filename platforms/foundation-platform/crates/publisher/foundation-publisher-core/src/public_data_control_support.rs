use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

use anyhow::{bail, Context};
use chrono::{SecondsFormat, Utc};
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

/// The repository checkout a command reads its contracts from (root ADR-0410 R1).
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

pub fn env_path(name: &str, default: &str) -> anyhow::Result<PathBuf> {
    let value = match env::var(name) {
        Ok(raw) if !raw.trim().is_empty() => raw,
        Ok(_) | Err(env::VarError::NotPresent) => default.to_owned(),
        Err(error) => bail!("invalid {name} environment variable: {error}"),
    };
    Ok(PathBuf::from(value))
}

/// A required setting read by its name alone (`settings::required`), for the files that still name
/// it this way: `legal_dong_pairing_load`, `parcel_registry_load` and `tile_assets` in the outbox
/// publisher. It goes when they declare their settings (root ADR-0410 R1).
///
/// # Errors
/// Refuses the run when the variable is unset, blank or not UTF-8.
pub fn required_env_value(name: &str) -> anyhow::Result<String> {
    Ok(foundation_shared_kernel::settings::required(name)?)
}

/// Validates a `*_SOURCE_SLUG` env override against the canonical generator slug, failing fast at
/// config-build time (before any download) when the override is wrong.
///
/// `expected_dataset_slug` is the canonical semantic dataset identity for this producer/run; the
/// canonical slug is `collection_domain::source_slug(provider, expected_dataset_slug)`. Behavior:
/// - `override_value == None` -> returns the generated canonical slug (generator owns the value).
/// - `override_value == Some(v)` and `v == expected` -> returns `v` (override is redundant but
///   harmless).
/// - `override_value == Some(v)` and `v != expected` -> hard error naming the env, the bad value,
///   and the canonical value, so an old/mismatched override can never silently reach the write path.
///
/// This is the early (config-time) companion to the Bronze write-boundary backstop
/// (`assert_canonical_source_slug` inside `build_bronze_object_key`).
///
/// # Errors
/// - the `(provider, expected_dataset_slug)` pair is not a valid canonical slug input (see
///   [`collection_domain::source_slug`]);
/// - the override is present and does not equal the canonical slug.
pub fn resolve_canonical_source_slug(
    env_name: &str,
    override_value: Option<String>,
    provider: &str,
    expected_dataset_slug: &str,
) -> anyhow::Result<String> {
    let expected = collection_domain::source_slug(provider, expected_dataset_slug)?;
    match override_value {
        Some(value) if value == expected => Ok(value),
        Some(value) => bail!(
            "{env_name}={value} is not the canonical source_slug for this dataset; expected \
             {expected}. Unset it to let the generator derive it, or set it correctly."
        ),
        None => Ok(expected),
    }
}

/// Name of the shared opt-in force-refetch flag, read by [`bronze_force_refetch_enabled`].
pub const BRONZE_FORCE_REFETCH_ENV: &str = "FOUNDATION_PLATFORM_BRONZE_FORCE_REFETCH";

/// Whether the operator has opted in to forcing a re-download of bulk-file Bronze objects whose
/// `source_partition_key` (request fingerprint, which includes `provider_file_id`) already exists.
///
/// Default off (returns `false` when unset/blank), preserving the request-fingerprint pre-download
/// skip. When set, bulk-file ingest BYPASSES that skip and re-downloads, so the post-download SHA256
/// content check runs again — the policy's "full or hash-verified snapshot is the correctness
/// baseline" (see `docs/catalog/source-change-detection-policy.md`). This is the escape hatch for
/// the rare case a provider reuses a file id with changed bytes (see the
/// `provider_file_id` content-stability assumption in that policy).
///
/// # Errors
/// Bails when the variable is present but is not one of the accepted boolean tokens.
pub fn bronze_force_refetch_enabled() -> anyhow::Result<bool> {
    Ok(foundation_shared_kernel::settings::one_switch(BRONZE_FORCE_REFETCH_ENV)?.unwrap_or(false))
}

pub fn resolve_repo_path(root: &Path, path: &Path, label: &str) -> anyhow::Result<PathBuf> {
    if path
        .components()
        .any(|component| matches!(component, std::path::Component::ParentDir))
    {
        bail!("{label} must not contain parent directory segments");
    }
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    if !path_is_within_root(root, &resolved) {
        bail!("{label} must stay within repo root");
    }
    Ok(resolved)
}

fn path_is_within_root(root: &Path, candidate: &Path) -> bool {
    let normalized_root = normalize_path_for_prefix(root);
    let normalized_candidate = normalize_path_for_prefix(candidate);
    normalized_candidate == normalized_root
        || normalized_candidate
            .strip_prefix(normalized_root.as_str())
            .is_some_and(|suffix| suffix.starts_with('/'))
}

fn normalize_path_for_prefix(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    let normalized = normalized
        .strip_prefix("//?/")
        .unwrap_or(normalized.as_str());
    if cfg!(windows) {
        normalized.trim_end_matches('/').to_ascii_lowercase()
    } else {
        normalized.trim_end_matches('/').to_owned()
    }
}

pub fn repo_relative_path(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

pub fn utc_now() -> String {
    Utc::now().to_rfc3339_opts(SecondsFormat::Nanos, true)
}

/// GitHub Actions secrets that must be configured before a dispatch in the given mode is allowed to
/// run, keyed by dispatch mode. This is the single source of truth shared by the cutover dispatcher
/// and the secret configurator. `SupplyChainReleaseGates` intentionally requires none.
pub const REQUIRED_SECRETS: &[(&str, &[&str])] = &[
    (
        "FOUNDATION_PLATFORM_DATABASE_URL",
        &["ProductionOrchestrator"],
    ),
    (
        foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_URI,
        &["ProductionOrchestrator"],
    ),
    (
        foundation_shared_kernel::settings::names::LAKEHOUSE_WAREHOUSE,
        &["ProductionOrchestrator"],
    ),
    (
        foundation_shared_kernel::settings::names::LAKEHOUSE_CATALOG_WRITER_TOKEN,
        &["ProductionOrchestrator"],
    ),
    (
        foundation_shared_kernel::settings::names::R2_LAKEHOUSE_BUCKET,
        &["ProductionOrchestrator"],
    ),
    (
        foundation_shared_kernel::settings::names::R2_LAKEHOUSE_ENDPOINT,
        &["ProductionOrchestrator"],
    ),
    (
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_ACCESS_KEY_ID,
        &["ProductionOrchestrator"],
    ),
    (
        foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SECRET_ACCESS_KEY,
        &["ProductionOrchestrator"],
    ),
    (
        foundation_shared_kernel::settings::names::OUTBOX_WEBHOOK_SECRET,
        &["ConsumerReceiverE2E"],
    ),
];

/// Resolve the secrets required for a dispatch `mode` from [`REQUIRED_SECRETS`]. `mode == "All"`
/// returns every managed secret name.
pub fn required_secrets_for_mode(mode: &str) -> Vec<&'static str> {
    REQUIRED_SECRETS
        .iter()
        .filter(|(_, modes)| mode == "All" || modes.contains(&mode))
        .map(|(name, _)| *name)
        .collect()
}

pub fn git_head(root: &Path) -> String {
    Command::new("git")
        .args(["-C", &root.to_string_lossy(), "rev-parse", "HEAD"])
        .output()
        .ok()
        .and_then(|output| {
            if output.status.success() {
                Some(String::from_utf8_lossy(&output.stdout).trim().to_owned())
            } else {
                None
            }
        })
        .unwrap_or_default()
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

#[cfg(test)]
mod resolve_canonical_source_slug_tests {
    use super::resolve_canonical_source_slug;

    #[test]
    fn matching_override_is_accepted() -> anyhow::Result<()> {
        let resolved = resolve_canonical_source_slug(
            "FOUNDATION_PLATFORM_BUILDING_REGISTER_SOURCE_SLUG",
            Some("datagokr__building_register_main".to_owned()),
            "data.go.kr",
            "building_register_main",
        )?;
        assert_eq!(resolved, "datagokr__building_register_main");
        Ok(())
    }

    #[test]
    fn unset_override_returns_generated_canonical_slug() -> anyhow::Result<()> {
        let resolved = resolve_canonical_source_slug(
            "FOUNDATION_PLATFORM_VWORLD_CADASTRAL_SOURCE_SLUG",
            None,
            "vworld.kr",
            "cadastral",
        )?;
        assert_eq!(resolved, "vworldkr__cadastral");
        Ok(())
    }

    #[test]
    fn mismatched_old_override_bails_with_actionable_message() {
        let error = resolve_canonical_source_slug(
            "FOUNDATION_PLATFORM_BUILDING_REGISTER_SOURCE_SLUG",
            // Old, pre-rename slug a human might still have in their env.
            Some("molit-building-register".to_owned()),
            "data.go.kr",
            "building_register_main",
        )
        .expect_err("a mismatched override must fail fast at config time");
        let message = error.to_string();
        assert!(
            message.contains(
                "FOUNDATION_PLATFORM_BUILDING_REGISTER_SOURCE_SLUG=molit-building-register"
            ),
            "message must name the offending env=value: {message}"
        );
        assert!(
            message.contains("expected datagokr__building_register_main"),
            "message must name the canonical expected slug: {message}"
        );
        assert!(
            message.contains("Unset it to let the generator derive it"),
            "message must tell the operator how to recover: {message}"
        );
    }

    #[test]
    fn invalid_provider_dataset_pair_is_a_hard_error() {
        // Unknown provider can never produce a canonical slug, so even an "unset" call fails loudly
        // rather than silently inventing a slug.
        assert!(resolve_canonical_source_slug(
            "FOUNDATION_PLATFORM_SOME_SOURCE_SLUG",
            None,
            "not-a-provider",
            "cadastral",
        )
        .is_err());
    }
}
