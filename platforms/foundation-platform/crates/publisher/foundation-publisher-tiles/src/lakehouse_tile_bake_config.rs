//! Where a lakehouse bake's settings come from: every name is a setting clap reads (root ADR-0410 R1).

use std::{path::PathBuf, time::Duration};

use anyhow::{bail, ensure, Context as _};
use foundation_shared_kernel::ids::StaffId;
use foundation_shared_kernel::settings::{self, setting};
use uuid::Uuid;

use super::{
    container_project, rehearsal_flag, tool_place, Config, MAP_EDIT_GATEWAY_BASE_URL_ENV,
    MAP_EDIT_WRITE_TOKEN_ENV, PREFIX,
};
use crate::static_release_url::public_tiles_base_url;

/// The release's tippecanoe image, when the unit names one.
pub(super) fn tippecanoe_image() -> anyhow::Result<Option<String>> {
    let name = format!("{PREFIX}_TIPPECANOE_IMAGE");
    Ok(settings::load_args([setting(&name)])?.optional(&name))
}

impl Config {
    pub(super) fn from_env() -> anyhow::Result<Self> {
        let name = |suffix: &str| format!("{PREFIX}_{suffix}");
        let given = settings::load_args(
            [
                "SERVED_HANDOFF",
                "SERVED_SUMMARY",
                "BUILD_IDEMPOTENCY_KEY",
                "PROMOTE_IDEMPOTENCY_KEY",
            ]
            .map(|suffix| setting(&name(suffix)).required(true)),
        )?;
        let var = |suffix: &str| given.required(&name(suffix));
        Self::from_env_parts(
            (
                PathBuf::from(var("SERVED_HANDOFF")?),
                PathBuf::from(var("SERVED_SUMMARY")?),
            ),
            (
                var("BUILD_IDEMPOTENCY_KEY")?,
                var("PROMOTE_IDEMPOTENCY_KEY")?,
            ),
        )
    }

    /// The settings every bake reads, with the handoff it reads and the idempotency keys of its
    /// build and promotion given (root ADR-0618 §2: a tile asset's step names them from its own
    /// inputs).
    pub(super) fn from_env_parts(
        (served_handoff, served_summary): (PathBuf, PathBuf),
        (build_idempotency_key, promote_idempotency_key): (String, String),
    ) -> anyhow::Result<Self> {
        let name = |suffix: &str| format!("{PREFIX}_{suffix}");
        let required = [
            "CONFIRM",
            "TOOL_TIMEOUT_SECONDS",
            "UNIT",
            "WORK_ROOT",
            "PUBLIC_TILES_BASE_URL",
            "OPERATOR_STAFF_ID",
        ]
        .map(|suffix| setting(&name(suffix)).required(true));
        let optional = [
            name("CONTAINER_PROJECT"),
            name("TOOLS"),
            name("REHEARSAL"),
            MAP_EDIT_GATEWAY_BASE_URL_ENV.to_owned(),
            MAP_EDIT_WRITE_TOKEN_ENV.to_owned(),
        ]
        .map(|full| setting(&full));
        let given = settings::load_args(required.into_iter().chain(optional))?;
        let var = |suffix: &str| given.required(&name(suffix));
        let confirm = name("CONFIRM");
        ensure!(
            var("CONFIRM")? == "1",
            "{confirm}=1 is required; a lakehouse bake moves the serving pointer"
        );
        let timeout: u64 = var("TOOL_TIMEOUT_SECONDS")?
            .parse()
            .context("TOOL_TIMEOUT_SECONDS")?;
        ensure!(
            (1..=43_200).contains(&timeout),
            "TOOL_TIMEOUT_SECONDS must be in 1..=43200"
        );
        let edit_store = match (
            given.optional(MAP_EDIT_GATEWAY_BASE_URL_ENV),
            given.optional(MAP_EDIT_WRITE_TOKEN_ENV),
        ) {
            (Some(url), Some(token)) => Some((url, token)),
            (None, None) => None,
            _ => {
                bail!("{MAP_EDIT_GATEWAY_BASE_URL_ENV} and {MAP_EDIT_WRITE_TOKEN_ENV} go together")
            }
        };
        let unit_key = var("UNIT")?;
        ensure!(
            unit_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "UNIT {unit_key:?} names the work directory and may hold only letters, digits, _ and -"
        );
        Ok(Self {
            unit_key,
            served_handoff,
            served_summary,
            work_root: PathBuf::from(var("WORK_ROOT")?),
            public_tiles_base_url: public_tiles_base_url(&var("PUBLIC_TILES_BASE_URL")?)
                .context("PUBLIC_TILES_BASE_URL is not a public tile address")?,
            operator_staff_id: StaffId::new(
                Uuid::parse_str(&var("OPERATOR_STAFF_ID")?).context("OPERATOR_STAFF_ID")?,
            ),
            build_idempotency_key,
            promote_idempotency_key,
            tool_timeout: Duration::from_secs(timeout),
            edit_store,
            container_project: container_project(given.optional(&name("CONTAINER_PROJECT")))?,
            tools: tool_place(given.optional(&name("TOOLS")))?,
            rehearsal: rehearsal_flag(given.optional(&name("REHEARSAL")))?,
            maxzoom_detail: None,
            partition_prefix: None,
            feature_min_zoom: None,
            low_zoom_generalization: None,
            tile_bytes_budget: None,
            tile_max_zoom: None,
            partition_deadline: None,
            join_deadline: None,
        })
    }
}
