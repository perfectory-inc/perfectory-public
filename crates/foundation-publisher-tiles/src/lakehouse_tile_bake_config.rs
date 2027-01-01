//! Where a lakehouse bake's settings come from: every name is a setting clap reads.

use std::{path::PathBuf, time::Duration};

use anyhow::{bail, ensure, Context as _};
use foundation_shared_kernel::ids::StaffId;
use foundation_shared_kernel::settings::{self, setting};
use uuid::Uuid;

use super::{Config, MAP_EDIT_GATEWAY_BASE_URL_ENV, MAP_EDIT_WRITE_TOKEN_ENV, PREFIX};
use crate::static_release_url::public_tiles_base_url;

impl Config {
    /// The settings every bake reads, with the handoff it reads and the idempotency keys of its
    /// build and promotion given (a tile asset's step names them from its own
    /// inputs).
    pub(super) fn from_env(
        served_handoff: PathBuf,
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
            maxzoom_detail: None,
            feature_min_zoom: None,
            low_zoom_generalization: None,
            tile_bytes_budget: None,
            tile_max_zoom: None,
        })
    }
}
