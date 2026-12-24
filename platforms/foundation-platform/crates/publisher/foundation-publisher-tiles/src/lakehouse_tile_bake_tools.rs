//! The tile bake's two pinned tools, GDAL and tippecanoe, as the tiles task's image installs them.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use anyhow::{ensure, Context as _};
use tokio::process::Command;

/// The two pinned tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Tool {
    Ogr2ogr,
    Tippecanoe,
}

impl Tool {
    fn program(self) -> &'static str {
        match self {
            Self::Ogr2ogr => "ogr2ogr",
            Self::Tippecanoe => "tippecanoe",
        }
    }
}

/// The program and argv of one tool run. `args` name the work directory as `/w`: the recipe an
/// archive is named after (`bake_inputs`) holds them, so they do not name the run's own directory.
pub(super) fn tool_command(
    tool: Tool,
    work: &Path,
    args: &[OsString],
) -> (OsString, Vec<OsString>) {
    (
        tool.program().into(),
        args.iter()
            .map(
                |arg| match arg.to_str().and_then(|text| text.strip_prefix("/w/")) {
                    Some(rest) => work.join(rest).into_os_string(),
                    None => arg.clone(),
                },
            )
            .collect(),
    )
}

pub(super) async fn run_tool(
    (program, args): (OsString, Vec<OsString>),
    timeout: Duration,
    label: &str,
) -> anyhow::Result<std::process::Output> {
    let output = tokio::time::timeout(
        timeout,
        Command::new(program).args(args).kill_on_drop(true).output(),
    )
    .await
    .with_context(|| format!("{label} exceeded its time bound"))?
    .with_context(|| format!("failed to start {label}"))?;
    ensure!(
        output.status.success(),
        "{label} failed with status {}: {}",
        output.status,
        String::from_utf8_lossy(&output.stderr).trim()
    );
    Ok(output)
}

/// A tool's `--version` output holds the contract's banner (W135: installed tools are pinned by the
/// image build, so the bake checks what it runs, as it always did for tippecanoe).
pub(super) fn ensure_banner(
    name: &str,
    output: &std::process::Output,
    expected: Option<&str>,
) -> anyhow::Result<()> {
    let expected = expected.with_context(|| format!("{name} version_banner"))?;
    let reported = String::from_utf8_lossy(&output.stderr).trim().to_owned()
        + String::from_utf8_lossy(&output.stdout).trim();
    ensure!(
        reported.contains(expected),
        "{name} reports {reported:?}, the contract pins {expected:?}"
    );
    Ok(())
}

#[cfg(test)]
#[path = "lakehouse_tile_bake_tools_tests.rs"]
mod tests;
