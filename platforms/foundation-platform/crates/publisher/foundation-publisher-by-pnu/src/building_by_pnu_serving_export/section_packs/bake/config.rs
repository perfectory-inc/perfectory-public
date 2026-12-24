//! The export's settings, read from its environment.

use std::path::PathBuf;

use anyhow::{ensure, Context as _};
use foundation_shared_kernel::settings;

use super::super::super::{parse_max_concurrency, read_pnu_allowlist};
use super::{BakeConfig, DongProgress, DEFAULT_MAX_CONCURRENCY};
use crate::by_pnu_gateway_contract::ByPnuLane;
use crate::by_pnu_serving_patch_export as patch_export;
use crate::by_pnu_serving_store::local_root;
use crate::industrial_complex_gold_profile_store::ProfileStoreConfig;

impl BakeConfig {
    pub(super) fn from_env(lane: ByPnuLane) -> anyhow::Result<Self> {
        let env =
            |name: &str| -> anyhow::Result<Option<String>> { Ok(settings::one(&lane.env(name))?) };
        ensure!(
            env("CONFIRM_PACK_EXPORT")?.is_some_and(|value| value.eq_ignore_ascii_case("true")),
            "{} must be true",
            lane.env("CONFIRM_PACK_EXPORT")
        );
        let generation = env("PACK_GENERATION")?
            .map(|raw| {
                raw.parse::<u64>()
                    .ok()
                    .filter(|generation| *generation >= 1)
                    .with_context(|| {
                        format!("{} must be a positive integer", lane.env("PACK_GENERATION"))
                    })
            })
            .transpose()?;
        let contract = &lane.section_packs()?.sections;
        let sections = match env("PACK_SECTIONS")? {
            None => contract.clone(),
            Some(raw) => raw
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(ToOwned::to_owned)
                .collect(),
        };
        ensure!(
            !sections.is_empty() && sections.iter().all(|name| contract.contains(name)),
            "{} names sections outside the contract's {contract:?}",
            lane.env("PACK_SECTIONS")
        );
        let patch = patch_export::from_env(lane, |name| Ok(settings::one(name)?))?;
        ensure!(
            patch.is_some() != generation.is_some(),
            "a base names its generation as {}; a patch names none, each section's patch goes \
             under the generation the lane serves it from",
            lane.env("PACK_GENERATION")
        );
        let upserts = env("PNU_ALLOWLIST_PATH")?
            .map(|raw| {
                let path = std::path::Path::new(raw.as_str());
                if patch.is_some() {
                    patch_export::read_pnu_list(lane, path)
                } else {
                    read_pnu_allowlist(path)
                }
            })
            .transpose()?;
        ensure!(
            patch.is_none() || (upserts.is_some() && sections == *contract),
            "a patch names its upserts as {} and writes every section",
            lane.env("PNU_ALLOWLIST_PATH")
        );
        let unit_length = crate::by_pnu_gateway_contract::section_pack_policy()?.unit_prefix_length;
        let progress = match (env("PACK_PROGRESS_DIR")?, env("PACK_PROGRESS_BUILD")?) {
            (Some(dir), Some(build)) if !build.trim().is_empty() => Some(DongProgress {
                dir: PathBuf::from(dir),
                build,
            }),
            (None, None) => None,
            _ => anyhow::bail!(
                "{} and {} are set together",
                lane.env("PACK_PROGRESS_DIR"),
                lane.env("PACK_PROGRESS_BUILD")
            ),
        };
        let pnu_prefix = env("PNU_PREFIX")?;
        if let Some(prefix) = &pnu_prefix {
            ensure!(
                (1..=unit_length).contains(&prefix.len())
                    && prefix.bytes().all(|byte| byte.is_ascii_digit()),
                "{} must be 1 to {unit_length} digits: a pack is one whole legal dong",
                lane.env("PNU_PREFIX")
            );
        }
        Ok(Self {
            lane,
            output: ProfileStoreConfig::parse(
                env("OUTPUT_STORAGE_DRIVER")?
                    .unwrap_or_else(|| "local".to_owned())
                    .as_str(),
                local_root(env("OUTPUT_ROOT")?),
            )?,
            generation,
            sections,
            patch,
            upserts,
            pnu_prefix,
            expected_gold_snapshot: env("EXPECTED_GOLD_ICEBERG_SNAPSHOT_ID")?,
            max_concurrency: env("MAX_CONCURRENCY")?
                .map(|raw| parse_max_concurrency(&raw))
                .transpose()?
                .unwrap_or(DEFAULT_MAX_CONCURRENCY),
            summary_path: PathBuf::from(
                env("PACK_SUMMARY_PATH")?
                    .with_context(|| format!("{} is required", lane.env("PACK_SUMMARY_PATH")))?,
            ),
            // Set from the Gold's record count once the scan has read it (`run`).
            sample_candidates_per_million: None,
            progress,
        })
    }
}
