//! Where a lakehouse bake's settings come from: every name is a setting clap reads.

use std::{path::PathBuf, time::Duration};

use anyhow::{ensure, Context as _};
use foundation_shared_kernel::settings::{self, setting};

use super::{Config, PREFIX};

impl Config {
    /// The settings every step reads.
    pub(super) fn from_env() -> anyhow::Result<Self> {
        let name = |suffix: &str| format!("{PREFIX}_{suffix}");
        let required = ["CONFIRM", "TOOL_TIMEOUT_SECONDS", "UNIT", "WORK_ROOT"]
            .map(|suffix| setting(&name(suffix)).required(true));
        let given = settings::load_args(required)?;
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
        let unit_key = var("UNIT")?;
        ensure!(
            unit_key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-'),
            "UNIT {unit_key:?} names the work directory and may hold only letters, digits, _ and -"
        );
        Ok(Self {
            unit_key,
            work_root: PathBuf::from(var("WORK_ROOT")?),
            tool_timeout: Duration::from_secs(timeout),
        })
    }
}
