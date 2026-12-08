//! Where the tile bake's two pinned tools run (W135, root ADR-0618 §4 and its 2026-12-09 addendum): the host's
//! `docker run` of the contract's images, or the AWS tiles task's installed GDAL and tippecanoe.

use std::ffi::OsString;
use std::path::Path;
use std::time::Duration;

use anyhow::{bail, ensure, Context as _};
use tokio::process::Command;

use super::{Image, PREFIX};
use crate::boundary_static_release_publish::ensure_tool_success;

/// Where GDAL and tippecanoe run (W135, root ADR-0618 §4). `container` (unset too) is the host's:
/// `docker run` of the contract's pinned images under their memory caps (`run_args`). `installed` is
/// the AWS tiles task (Fargate runs no Docker): its image is built on the same pinned GDAL image and
/// the same tippecanoe source commit and holds both on its PATH; the task's memory is the cap. The
/// recipe (`bake_inputs`) names the images and the `/w` arguments either way, so a partition baked
/// in one place is the same archive name in the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolPlace {
    Container,
    Installed,
}

/// `{PREFIX}_TOOLS`: unset or `container`, or `installed`; anything else is refused.
pub fn tool_place(value: Option<String>) -> anyhow::Result<ToolPlace> {
    match value.as_deref() {
        None | Some("container") => Ok(ToolPlace::Container),
        Some("installed") => Ok(ToolPlace::Installed),
        Some(other) => bail!("{PREFIX}_TOOLS is {other:?}; it is container or installed"),
    }
}

/// The two pinned tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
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

/// The program and argv of one tool run. `args` name the work directory as `/w` (the container's
/// mount); installed, those paths are the work directory's own. GDAL's image takes the program as
/// its command; tippecanoe's image runs it as its entry point.
pub fn tool_command(
    place: ToolPlace,
    tool: Tool,
    work: &Path,
    image: &Image,
    project: Option<&str>,
    args: &[OsString],
) -> (OsString, Vec<OsString>) {
    match place {
        ToolPlace::Container => {
            let mut argv = run_args(work, image, project);
            if tool == Tool::Ogr2ogr {
                argv.push(tool.program().into());
            }
            argv.extend(args.iter().cloned());
            ("docker".into(), argv)
        }
        ToolPlace::Installed => (
            tool.program().into(),
            args.iter()
                .map(
                    |arg| match arg.to_str().and_then(|text| text.strip_prefix("/w/")) {
                        Some(rest) => work.join(rest).into_os_string(),
                        None => arg.clone(),
                    },
                )
                .collect(),
        ),
    }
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
    ensure_tool_success(label, &output)?;
    Ok(output)
}

/// A Compose project name: lowercase letters, digits, `_` and `-`, starting with a letter or digit.
pub(crate) fn container_project(value: Option<String>) -> anyhow::Result<Option<String>> {
    if let Some(project) = &value {
        ensure!(
            project
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
                && project.bytes().all(|b| b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || b == b'_'
                    || b == b'-'),
            "CONTAINER_PROJECT {project:?} is not a Compose project name"
        );
    }
    Ok(value)
}

/// `docker run` for one pinned tool: no network, the contract's memory cap with no swap beyond
/// it, the work directory at `/w`. With a job's Compose project, the container carries the labels
/// the job's cleanup removes by (`invocation_cleanup`): killing the bake leaves the tool running,
/// and the timeout must not leave it holding its memory.
pub fn run_args(work: &Path, image: &Image, project: Option<&str>) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec![
        "run".into(),
        "--rm".into(),
        "--network".into(),
        "none".into(),
        "--memory".into(),
        image.memory_limit.clone().into(),
        "--memory-swap".into(),
        image.memory_limit.clone().into(),
    ];
    if let Some(project) = project {
        use foundation_publisher_core::compose_labels::{ONEOFF_LABEL, PROJECT_LABEL};
        args.extend([
            "--label".into(),
            format!("{PROJECT_LABEL}={project}").into(),
            "--label".into(),
            ONEOFF_LABEL.into(),
        ]);
    }
    // Run as the owner of the work directory, so the tools' outputs stay removable afterwards.
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if let Ok(meta) = std::fs::metadata(work) {
            args.push("-u".into());
            args.push(format!("{}:{}", meta.uid(), meta.gid()).into());
        }
    }
    args.push("-v".into());
    args.push(format!("{}:/w", work.display()).into());
    args.push(image.image.clone().into());
    args
}

/// A tool's `--version` output holds the contract's banner (W135: installed tools are pinned by the
/// image build, so the bake checks what it runs, as it always did for tippecanoe).
pub fn ensure_banner(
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
