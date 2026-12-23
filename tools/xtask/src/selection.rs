//! What a `--affected` run verifies: the crates a change reaches. Moved out of `main.rs` unchanged.

use super::*;

/// Runs `side` on its own thread while `main` runs on this one, and puts both sides' failures in
/// `log`. A side that panics is itself a failure, never a silent pass.
pub(crate) fn run_beside(
    log: &mut FailureLog,
    side_name: &str,
    main: impl FnOnce(&mut FailureLog),
    side: impl FnOnce(&mut FailureLog) + Send,
) {
    let joined = std::thread::scope(|scope| {
        let handle = scope.spawn(|| {
            let mut side_log = FailureLog::default();
            side(&mut side_log);
            side_log
        });
        main(log);
        handle.join()
    });
    match joined {
        Ok(side_log) => log.failures.extend(side_log.failures),
        Err(_) => log.record(format!(
            "{side_name} thread panicked; its suites did not report"
        )),
    }
}

/// The crates `--affected` verifies, as `scripts/ci/change_scope.py crates` answers.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Selection {
    /// Every crate: no `--affected`, not a pull request, or a run-all input changed.
    All,
    Some {
        /// Changed members: their tests and every dependent's run (nextest `rdeps()`).
        changed: Vec<String>,
        /// Members whose tests read a changed member's sources: their own tests run (`package()`).
        readers: Vec<String>,
        /// Every member built, linted and tested; empty when the change reaches no crate.
        affected: Vec<String>,
    },
}

impl Selection {
    pub(crate) fn verifies(&self, package: &str) -> bool {
        match self {
            Self::All => true,
            Self::Some { affected, .. } => affected.iter().any(|name| name == package),
        }
    }
}

/// Reads the selector's tab-separated answer: `all|some <why>`, then `changed|reader|affected <name>`.
pub(crate) fn parse_selection(stdout: &str) -> Result<Selection, String> {
    let mut lines = stdout.lines();
    let head = lines.next().unwrap_or_default();
    let (kind, reason) = head.split_once('\t').unwrap_or((head, ""));
    let (mut changed, mut readers, mut affected) = (Vec::new(), Vec::new(), Vec::new());
    for line in lines {
        match line.split_once('\t') {
            Some(("changed", name)) => changed.push(name.to_owned()),
            Some(("reader", name)) => readers.push(name.to_owned()),
            Some(("affected", name)) => affected.push(name.to_owned()),
            _ => return Err(format!("unreadable crate selection line {line:?}")),
        }
    }
    let selection = match kind {
        "all" if changed.is_empty() && readers.is_empty() && affected.is_empty() => Selection::All,
        "some" => Selection::Some {
            changed,
            readers,
            affected,
        },
        _ => return Err(format!("unreadable crate selection {head:?}")),
    };
    eprintln!("xtask: crate selection: {kind} ({reason})");
    Ok(selection)
}

/// Asks the one change scope which of the area's crates a pull request reaches.
/// The comparison comes from `CHANGE_SCOPE_EVENT`, `CHANGE_SCOPE_BASE` and `CHANGE_SCOPE_HEAD`.
pub(crate) fn crate_selection(area: &Area) -> Result<Selection, String> {
    let mut command = Command::new("python3");
    command.current_dir(repo_root()).args([
        "scripts/ci/change_scope.py",
        "crates",
        "--workspace",
        area.dir,
    ]);
    let rendered = format!("{command:?}");
    let output = command
        .stderr(std::process::Stdio::inherit())
        .output()
        .map_err(|error| format!("could not spawn {rendered}: {error}"))?;
    if !output.status.success() {
        return Err(format!("({}) {rendered}", output.status));
    }
    parse_selection(&String::from_utf8_lossy(&output.stdout))
}
