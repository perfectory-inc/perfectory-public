//! Stop only the one-off containers owned by one systemd invocation of a registered job.
//!
//! A job that runs Spark through `docker compose run` names its Compose project after its
//! systemd `INVOCATION_ID`. Killing the caller leaves the daemon-owned container running (root
//! ADR-0128), so the unit's `ExecStopPost` removes that project's one-off containers and networks.
//! Nothing outside the project is listed, so another job's or another invocation's containers are
//! never touched.
use foundation_shared_kernel::settings;
use std::{
    io::Read as _,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{ensure, Context};

const MAX_LIST_BYTES: u64 = 4096;
pub use foundation_publisher_core::compose_labels::{ONEOFF_LABEL, PROJECT_LABEL};

/// A registered job whose Spark runs in a per-invocation Compose project.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Job {
    /// `building-register-floor-cycle.sh` (root ADR-0128).
    Floor,
    /// `gold-panel-rebuild.sh`, which passes `-p` with the same prefix (root ADR-0139).
    GoldPanelRebuild,
    /// `lakehouse-maintenance.sh`, which passes `-p` with the same prefix (root ADR-0238).
    LakehouseMaintenance,
    /// `silver-refresh.sh`: the publisher passes `-p` with this prefix (root ADR-0169).
    SilverRefresh,
    /// `parcel-tile-bake.sh`, which passes `-p` with the same prefix (root ADR-0133 §7).
    ParcelTileBake,
    /// `unit-price-versions-migrate.sh`, which passes `-p` with the same prefix (root ADR-0317 §5.2).
    UnitPriceVersions,
}

impl Job {
    const fn prefix(self) -> &'static str {
        match self {
            Self::Floor => "foundation-floor",
            Self::GoldPanelRebuild => "foundation-gold-rebuild",
            Self::LakehouseMaintenance => "foundation-lakehouse-maintenance",
            Self::SilverRefresh => "foundation-silver-refresh",
            Self::ParcelTileBake => "foundation-parcel-tile-bake",
            Self::UnitPriceVersions => "foundation-unit-price-versions",
        }
    }
}

pub(super) fn project_id(
    job: Job,
    lookup: &mut impl FnMut(&str) -> Option<String>,
) -> anyhow::Result<String> {
    let invocation =
        lookup("INVOCATION_ID").context("job cleanup requires systemd INVOCATION_ID")?;
    ensure!(
        invocation.len() == 32
            && invocation
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
        "invalid systemd INVOCATION_ID"
    );
    Ok(format!("{}-{invocation}", job.prefix()))
}

pub(super) fn run(job: Job) -> anyhow::Result<()> {
    let project = project_id(job, &mut |name| settings::one(name).ok().flatten())?;
    cleanup_with(Path::new("docker"), &project, REMOVAL_WAIT)
}

/// How long the cleanup waits for a container Docker is already removing. A timed-out job's
/// `compose run --rm` client dies while the daemon removes the container; `docker rm` then answers
/// "removal ... already in progress". From 2026-10-20 to 10-28 the cleanup failed right there, ten
/// times, before it reached the project's network, and left ten of the 31 networks Docker's address
/// pools hold. Inside the units' 120-second stop bound, after `docker stop --time 30`.
const REMOVAL_WAIT: Duration = Duration::from_secs(60);
const REMOVAL_POLL: Duration = Duration::from_secs(1);

fn container_ids(raw: &[u8]) -> anyhow::Result<Vec<String>> {
    ensure!(
        raw.len() as u64 <= MAX_LIST_BYTES,
        "job container list exceeds its bound"
    );
    let text = std::str::from_utf8(raw).context("invalid Docker container list")?;
    text.lines()
        .map(|line| {
            ensure!(
                (line.len() == 12 || line.len() == 64)
                    && line
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)),
                "invalid Docker container ID"
            );
            Ok(line.to_owned())
        })
        .collect()
}

fn list(docker: &Path, project: &str) -> anyhow::Result<Vec<String>> {
    list_ids(
        docker,
        &[
            "ps",
            "--all",
            "--quiet",
            "--no-trunc",
            "--filter",
            &format!("label={PROJECT_LABEL}={project}"),
            "--filter",
            &format!("label={ONEOFF_LABEL}"),
        ],
    )
}

fn networks(docker: &Path, project: &str) -> anyhow::Result<Vec<String>> {
    list_ids(
        docker,
        &[
            "network",
            "ls",
            "--quiet",
            "--no-trunc",
            "--filter",
            &format!("label=com.docker.compose.project={project}"),
        ],
    )
}

fn list_ids(docker: &Path, arguments: &[&str]) -> anyhow::Result<Vec<String>> {
    let mut child = Command::new(docker)
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .context("cannot list job containers")?;
    let mut bytes = Vec::new();
    let read = child
        .stdout
        .take()
        .context("missing Docker stdout")?
        .take(MAX_LIST_BYTES + 1)
        .read_to_end(&mut bytes);
    if read.is_err() || bytes.len() as u64 > MAX_LIST_BYTES {
        let _ = child.kill();
    }
    let status = child
        .wait()
        .context("cannot wait for Docker container list")?;
    read.context("cannot read Docker container list")?;
    ensure!(status.success(), "Docker container listing failed");
    container_ids(&bytes)
}

fn cleanup_with(docker: &Path, project: &str, wait: Duration) -> anyhow::Result<()> {
    let containers = cleanup_containers(docker, project, wait);
    // The network even when a container could not be removed: one that is gone by now frees its
    // address pool, and one still attached is refused by Docker and reported below.
    let networks = cleanup_networks(docker, project);
    containers.and(networks)
}

fn cleanup_networks(docker: &Path, project: &str) -> anyhow::Result<()> {
    let ids = networks(docker, project)?;
    if ids.is_empty() {
        return Ok(());
    }
    let removed = Command::new(docker)
        .args(["network", "rm"])
        .args(&ids)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .status()
        .context("cannot remove job networks")?;
    ensure!(
        networks(docker, project)?.is_empty(),
        "job networks remain after cleanup (rm success={})",
        removed.success()
    );
    Ok(())
}

/// The project's one-off containers once none is left or `wait` has passed, whichever is first.
fn settled(docker: &Path, project: &str, wait: Duration) -> anyhow::Result<Vec<String>> {
    let deadline = Instant::now() + wait;
    loop {
        let ids = list(docker, project)?;
        if ids.is_empty() || Instant::now() >= deadline {
            return Ok(ids);
        }
        std::thread::sleep(REMOVAL_POLL);
    }
}

fn cleanup_containers(docker: &Path, project: &str, wait: Duration) -> anyhow::Result<()> {
    let ids = list(docker, project)?;
    if ids.is_empty() {
        return Ok(());
    }
    let stopped = Command::new(docker)
        .args(["stop", "--time", "30"])
        .args(&ids)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .status()
        .context("cannot stop job containers")?;
    // A stopped `compose run --rm` container is removed by the daemon itself: wait for that before
    // `rm`, which raced it and printed "removal ... already in progress" on every timed-out gold
    // rebuild (2026-11-06..08, eight times in a row). Only a container still there is removed here.
    let remaining = settled(docker, project, wait)?;
    // --rm can remove a container between listing and stopping. A failed command is
    // harmless only when the exact invocation has no containers left.
    ensure!(
        stopped.success() || remaining.is_empty(),
        "job container stop failed"
    );
    if remaining.is_empty() {
        return Ok(());
    }
    let removed = Command::new(docker)
        .arg("rm")
        .args(&remaining)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit())
        .status()
        .context("cannot remove job containers")?;
    let after = list(docker, project)?;
    ensure!(
        after.is_empty(),
        "job containers remain after cleanup (rm success={})",
        removed.success()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invocation_is_an_exact_systemd_identity() -> anyhow::Result<()> {
        let id = "a".repeat(32);
        assert_eq!(
            project_id(Job::Floor, &mut |_| Some(id.clone()))?,
            format!("foundation-floor-{id}")
        );
        assert_eq!(
            project_id(Job::GoldPanelRebuild, &mut |_| Some(id.clone()))?,
            format!("foundation-gold-rebuild-{id}")
        );
        assert_eq!(
            project_id(Job::LakehouseMaintenance, &mut |_| Some(id.clone()))?,
            format!("foundation-lakehouse-maintenance-{id}")
        );
        assert_eq!(
            project_id(Job::ParcelTileBake, &mut |_| Some(id.clone()))?,
            format!("foundation-parcel-tile-bake-{id}")
        );
        assert_eq!(
            project_id(Job::UnitPriceVersions, &mut |_| Some(id.clone()))?,
            format!("foundation-unit-price-versions-{id}")
        );
        for invalid in ["", "../other", "ABCDEF", &"A".repeat(32), &"a".repeat(33)] {
            assert!(project_id(Job::Floor, &mut |_| Some(invalid.into())).is_err());
            assert!(project_id(Job::GoldPanelRebuild, &mut |_| Some(invalid.into())).is_err());
        }
        assert!(project_id(Job::GoldPanelRebuild, &mut |_| None).is_err());
        Ok(())
    }

    #[test]
    fn docker_ids_are_bounded_and_cannot_be_options() -> anyhow::Result<()> {
        assert!(container_ids(b"")?.is_empty());
        assert_eq!(container_ids(b"abcdef123456\n")?, ["abcdef123456"]);
        for invalid in [b"--all\n".as_slice(), b" \n", b"ABCDEF123456\n", b"123\n"] {
            assert!(container_ids(invalid).is_err());
        }
        assert!(container_ids(&vec![b'a'; 4097]).is_err());
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn leftover_network_is_removed_without_containers_and_failure_is_reported() -> anyhow::Result<()>
    {
        use std::os::unix::fs::PermissionsExt as _;
        let directory = tempfile::tempdir()?;
        let docker = directory.path().join("docker");
        let marker = directory.path().join("network");
        let quoted = super::super::shell_quote(&marker.to_string_lossy());
        let id = "a".repeat(64);
        for removable in [true, false] {
            std::fs::write(&marker, b"exists")?;
            let removal = if removable {
                format!("rm -- {quoted}")
            } else {
                "exit 1".into()
            };
            std::fs::write(&docker, format!(
                "#!/bin/sh\ncase \"$*\" in\n'ps --all --quiet --no-trunc --filter label=com.docker.compose.project=foundation-floor-test --filter label=com.docker.compose.oneoff=True') exit 0 ;;\n'network ls --quiet --no-trunc --filter label=com.docker.compose.project=foundation-floor-test') if [ -f {quoted} ]; then echo {id}; fi ;;\n'network rm {id}') {removal} ;;\n*) exit 99 ;;\nesac\n"
            ))?;
            std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755))?;
            assert_eq!(
                cleanup_with(&docker, "foundation-floor-test", Duration::ZERO).is_ok(),
                removable
            );
            assert_eq!(marker.exists(), !removable);
        }
        Ok(())
    }

    /// A fake Docker over a table of containers that filters `ps` by label as the daemon does.
    #[cfg(unix)]
    fn fake_docker(
        directory: &Path,
        containers: &[(&str, &str, &str)],
    ) -> anyhow::Result<std::path::PathBuf> {
        use std::os::unix::fs::PermissionsExt as _;
        let table = directory.join("containers");
        let rows: Vec<String> = containers
            .iter()
            .map(|(id, project, oneoff)| format!("{id} {project} {oneoff}\n"))
            .collect();
        std::fs::write(&table, rows.concat())?;
        let quoted = super::super::shell_quote(&table.to_string_lossy());
        let docker = directory.join("docker");
        std::fs::write(
            &docker,
            format!(
                "#!/bin/sh\ntable={quoted}\ncase \"$1\" in\n\
                 ps)\n  project=\"${{6#label=com.docker.compose.project=}}\"\n  \
                 oneoff=\"${{8#label=com.docker.compose.oneoff=}}\"\n  \
                 while read -r id p o; do\n    \
                 if [ \"$p\" = \"$project\" ] && [ \"$o\" = \"$oneoff\" ]; then echo \"$id\"; fi\n  \
                 done < \"$table\" ;;\n\
                 stop) ;;\n\
                 rm)\n  shift\n  for id in \"$@\"; do\n    \
                 grep -v \"^$id \" \"$table\" > \"$table.next\" || true\n    \
                 mv \"$table.next\" \"$table\"\n  done ;;\n\
                 network) ;;\n\
                 *) exit 99 ;;\nesac\n"
            ),
        )?;
        std::fs::set_permissions(&docker, std::fs::Permissions::from_mode(0o755))?;
        Ok(docker)
    }

    #[cfg(unix)]
    #[test]
    fn a_left_over_gold_rebuild_container_is_removed_and_no_other_is_touched() -> anyhow::Result<()>
    {
        let directory = tempfile::tempdir()?;
        let this = "a".repeat(32);
        let project = project_id(Job::GoldPanelRebuild, &mut |_| Some(this.clone()))?;
        let other_run = format!("foundation-gold-rebuild-{}", "b".repeat(32));
        let floor = format!("foundation-floor-{this}");
        let (leftover, init, sibling, floor_spark) = (
            "1".repeat(64),
            "2".repeat(64),
            "3".repeat(64),
            "4".repeat(64),
        );
        let docker = fake_docker(
            directory.path(),
            &[
                // The Spark container a timed-out client left running.
                (&leftover, &project, "True"),
                // The project's init container is not a one-off: Compose owns it.
                (&init, &project, "False"),
                // Another invocation of the same job, and another job with the same invocation.
                (&sibling, &other_run, "True"),
                (&floor_spark, &floor, "True"),
            ],
        )?;
        cleanup_with(&docker, &project, Duration::ZERO)?;
        let left = std::fs::read_to_string(directory.path().join("containers"))?;
        assert!(!left.contains(&leftover), "{left}");
        for kept in [&init, &sibling, &floor_spark] {
            assert!(left.contains(kept.as_str()), "{left}");
        }
        // A container that survives removal fails the cleanup instead of passing quietly, and the
        // project's networks are still asked for.
        let stuck = fake_docker(directory.path(), &[(&leftover, &project, "True")])?;
        let calls = directory.path().join("network-calls");
        let quoted = super::super::shell_quote(&calls.to_string_lossy());
        let script = std::fs::read_to_string(&stuck)?
            .replace("rm)\n  shift", "rm)\n  exit 1")
            .replace(
                "network) ;;",
                &format!("network) echo \"$2\" >> {quoted} ;;"),
            );
        std::fs::write(&stuck, script)?;
        assert!(cleanup_with(&stuck, &project, Duration::ZERO).is_err());
        assert_eq!(std::fs::read_to_string(&calls)?, "ls\n");
        Ok(())
    }

    #[cfg(unix)]
    #[test]
    fn a_container_docker_was_already_removing_does_not_keep_the_network() -> anyhow::Result<()> {
        // 2026-10-20..28: a timed-out run's `compose run --rm` container was being removed by the
        // daemon; `docker rm` failed with "removal ... already in progress", the cleanup stopped
        // there, and ten per-run networks were left of the 31 the address pools hold.
        let directory = tempfile::tempdir()?;
        let project = project_id(Job::GoldPanelRebuild, &mut |_| Some("c".repeat(32)))?;
        // 2026-11-06..08 the same race printed "removal ... already in progress" on every timeout:
        // the cleanup now waits for the daemon's own removal and never calls `rm` on such a container.
        let racing = fake_docker(directory.path(), &[(&"5".repeat(64), &project, "True")])?;
        let calls = directory.path().join("network-calls");
        let quoted = super::super::shell_quote(&calls.to_string_lossy());
        let rm_calls = directory.path().join("rm-calls");
        let rm_quoted = super::super::shell_quote(&rm_calls.to_string_lossy());
        // `stop` lets the daemon remove the container (`--rm`); a later `rm` would fail as it did.
        let script = std::fs::read_to_string(&racing)?
            .replace("stop) ;;", "stop) : > \"$table\" ;;")
            .replace(
                "rm)\n  shift",
                &format!("rm)\n  echo rm >> {rm_quoted}\n  exit 1\n  shift"),
            )
            .replace(
                "network) ;;",
                &format!("network) echo \"$2\" >> {quoted} ;;"),
            );
        assert!(script.contains("stop) : >"), "{script}");
        std::fs::write(&racing, script)?;
        cleanup_with(&racing, &project, Duration::from_secs(5))?;
        assert_eq!(std::fs::read_to_string(&calls)?, "ls\n");
        assert!(!rm_calls.exists(), "rm raced the daemon's removal");
        Ok(())
    }
}
