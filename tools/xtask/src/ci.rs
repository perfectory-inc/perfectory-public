//! `cargo xtask ci <command>`: CI steps that were `scripts/ci/*.sh` (shell inventory).
//!
//! - `install-cargo-deny` puts the cargo-deny release aqua.yaml pins on the GitHub Actions job's PATH;
//!   aqua downloads and checks it against aqua-checksums.json.
//! - `osv-gate [--report-path <path>] [repository]` scans every tracked lockfile (`OSV_LOCKFILES`: Cargo, pnpm, pip)
//!   with the pinned OSV-Scanner under the one allow list `osv-scanner.toml`: an advisory it does not
//!   list, or one whose `effectiveUntil` has passed, fails. Threat model: honest-mistake detection, not
//!   unpublished flaws or a compromised OSV. It speaks for main's whole tree, so only the runs that report
//!   (schedule, manual) call it; a pull request, a merge group and a push to main are judged by
//!   OSV-Scanner's own PR mode instead (`scripts/ci/osv-scan.sh`).
//! - `cargo-deny <workspace> [--locked] [check flags]` runs `cargo-deny check bans licenses sources` in
//!   that workspace, in every event, and then checks that every binary of it that reaches sqlx resolves it with a
//!   TLS feature (`postgres_tls`). cargo-deny cannot tell the advisories a change brings from those
//!   already on main, so advisories have two homes and this is neither: what a change brings is
//!   OSV-Scanner's PR mode above (RustSec is in OSV), what main has is the daily check
//!   (`scripts/ci/cargo-advisories.sh`), which pages #alerts and decides no deploy.
//! - `postgres-production-shape <database url> <base commit>`: when the change touches
//!   Foundation's migrations or this gate, a self-test (a planted nullable column applies onto seeded
//!   rows, a planted required one fails), then the change's new migrations onto main's schema holding
//!   production's rows, each in its own new database.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const USAGE: &str =
    "usage: cargo xtask ci <install-cargo-deny | osv-gate [--report-path <path>] [repository] | \
cargo-deny <workspace> [--locked] [check flags] | postgres-production-shape <database url> <base commit>>";

pub(crate) fn run(root: &Path, args: &[String]) -> Result<(), String> {
    match (args.first().map(String::as_str), &args[args.len().min(1)..]) {
        (Some("install-cargo-deny"), []) => install_cargo_deny(root),
        (Some("osv-gate"), rest) => {
            let (report, target) = match rest {
                [flag, report, target @ ..] if flag == "--report-path" => {
                    (Some(PathBuf::from(report)), target)
                }
                [flag] if flag == "--report-path" => return Err(USAGE.to_owned()),
                target => (None, target),
            };
            let target = match target {
                [] => root.to_path_buf(),
                [one] => PathBuf::from(one),
                _ => return Err(USAGE.to_owned()),
            };
            if osv_gate(root, &target, report.as_deref())? {
                Ok(())
            } else {
                Err("OSV findings that osv-scanner.toml does not allow (see above)".to_owned())
            }
        }
        (Some("cargo-deny"), [workspace, rest @ ..]) => {
            cargo_deny(root, workspace, rest)?;
            postgres_tls(root, workspace, rest.iter().any(|arg| arg == "--locked"))
        }
        (Some("postgres-production-shape"), [url, base]) => {
            postgres_production_shape(root, url, base)
        }
        (Some("postgres-production-shape"), [url]) => postgres_production_shape(root, url, ""),
        _ => Err(USAGE.to_owned()),
    }
}

fn install_cargo_deny(root: &Path) -> Result<(), String> {
    let github_path = std::env::var("GITHUB_PATH").map_err(|_| {
        "GITHUB_PATH is unset; this command configures a GitHub Actions job".to_owned()
    })?;
    let binary = crate::process::aqua_tool(root, "cargo-deny")?;
    let bin = binary
        .parent()
        .ok_or_else(|| format!("{} has no directory", binary.display()))?;
    let mut path_file = fs::OpenOptions::new()
        .append(true)
        .open(&github_path)
        .map_err(|error| format!("cannot open GITHUB_PATH: {error}"))?;
    std::io::Write::write_all(&mut path_file, format!("{}\n", bin.display()).as_bytes())
        .map_err(|error| error.to_string())?;
    succeed(
        Command::new(&binary).arg("--version"),
        "cargo-deny --version",
    )
}

/// The tracked lockfiles OSV-Scanner reads, as `git ls-files` patterns; `scripts/ci/osv-scan.sh` LOCKFILES is the same.
const OSV_LOCKFILES: [&str; 3] = ["*Cargo.lock", "*pnpm-lock.yaml", "*requirements*.txt"];

/// Runs the OSV ratchet over `target`'s tracked lockfiles; whether the findings are the baseline's.
pub(crate) fn osv_gate(root: &Path, target: &Path, report: Option<&Path>) -> Result<bool, String> {
    let target = std::path::absolute(target)
        .map_err(|error| format!("cannot resolve {}: {error}", target.display()))?;
    let listing = Command::new("git")
        .arg("-C")
        .arg(&target)
        .args(["ls-files", "-z", "--"])
        .args(OSV_LOCKFILES)
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if !listing.status.success() {
        return Err(format!(
            "target is not a Git repository: {}",
            target.display()
        ));
    }
    let lockfiles: Vec<String> = String::from_utf8_lossy(&listing.stdout)
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_owned)
        .collect();
    if lockfiles.is_empty() {
        return Err(format!("no tracked lockfile ({})", OSV_LOCKFILES.join(" ")));
    }
    let scan = std::env::temp_dir().join(format!("xtask-osv-{}", std::process::id()));
    fs::create_dir_all(&scan).map_err(|error| error.to_string())?;
    let result = scan_and_check(root, &target, report, &lockfiles, &scan);
    let _ = fs::remove_dir_all(&scan);
    result
}

fn scan_and_check(
    root: &Path,
    target: &Path,
    report: Option<&Path>,
    lockfiles: &[String],
    scan_dir: &Path,
) -> Result<bool, String> {
    // The scanner aqua.yaml pins, installed and checksum-verified by aqua (its aqua addendum).
    let binary = crate::process::aqua_tool(root, "osv-scanner")?;
    let report = match report {
        None => scan_dir.join("osv-report.json"),
        Some(path) if path.is_absolute() => path.to_path_buf(),
        Some(path) => target.join(path),
    };
    if let Some(parent) = report.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let mut scan = Command::new(&binary);
    scan.args([
        "scan",
        "--format",
        "json",
        "--verbosity",
        "error",
        "--output-file",
    ])
    .arg(&report)
    .arg("--config")
    .arg(root.join("osv-scanner.toml"));
    for lockfile in lockfiles {
        scan.arg("-L").arg(target.join(lockfile));
    }
    let status = scan
        .status()
        .map_err(|error| format!("cannot run OSV-Scanner: {error}"))?;
    // 0 = nothing outside the allow list; 1 = findings the allow list does not cover.
    if !matches!(status.code(), Some(0 | 1)) {
        return Err(format!("OSV-Scanner exited {status}"));
    }
    println!(
        "INFO osv-vulnerability-gate: scanner_rc={} lockfiles={} report={}",
        status.code().unwrap_or(-1),
        lockfiles.len(),
        report.display()
    );
    if status.code() == Some(0) {
        return Ok(true);
    }
    // One `advisory` annotation per finding. A refusing run on main is red for main-health.yml, and the
    // daily OSV scan files the same advisories as code scanning alerts, which security-alerts.yml
    // counts. The report holds only what the allow list does not.
    if std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true") {
        succeed(
            Command::new("python3").args(["-c", ANNOTATE]).arg(&report),
            "OSV advisory annotations",
        )?;
    }
    Ok(false)
}

const ANNOTATE: &str = "import json, sys
report = json.load(open(sys.argv[1], encoding='utf-8'))
seen = sorted({(','.join(sorted(set(g['ids']))), p['package']['ecosystem'] + '/' + p['package']['name'])
               for r in report['results'] for p in r['packages'] for g in p['groups']})
for ids, package in seen:
    print(f'::error title=advisory::{ids} {package}')
";

/// The paths among `pathspecs` that differ between `base` and HEAD; fetches the base when a shallow
/// checkout lacks it. An empty or all-zero base cannot be told apart and is an error.
fn changed_paths(root: &Path, base: &str, pathspecs: &[&str]) -> Result<String, String> {
    if base.is_empty() || base.bytes().all(|b| b == b'0') {
        return Err("no base commit".to_owned());
    }
    let present = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(["cat-file", "-e", &format!("{base}^{{commit}}")])
        .status();
    if !present.map(|status| status.success()).unwrap_or(false) {
        succeed(
            Command::new("git").arg("-C").arg(root).args([
                "fetch",
                "-q",
                "--no-tags",
                "--depth=1",
                "origin",
                base,
            ]),
            "git fetch (base)",
        )?;
    }
    stdout(
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args(["diff", "--name-only", base, "HEAD", "--"])
            .args(pathspecs),
    )
}

/// What `cargo-deny check` judges in an area's CI, in every event: everything but advisories. An
/// advisory published today changes no commit; judged here it turned main's push runs red and the
/// host refused every deploy (2026-12-01, RUSTSEC-2026-0620 in consoles/dawneer).
const SECTIONS: [&str; 3] = ["bans", "licenses", "sources"];

fn cargo_deny(root: &Path, workspace: &str, rest: &[String]) -> Result<(), String> {
    let (global, flags): (Vec<&String>, Vec<&String>) =
        rest.iter().partition(|arg| arg.as_str() == "--locked");
    succeed(
        Command::new("cargo-deny")
            .current_dir(root.join(workspace))
            .args(global)
            .arg("check")
            .args(flags)
            .args(SECTIONS),
        "cargo-deny check",
    )
}

/// Every binary the workspace builds that reaches sqlx resolves it with a TLS feature (W130c, 2026-12-10).
///
/// The AWS databases require TLS (`sslmode=require`); a binary whose sqlx was built without it exits at its first
/// connection ("TLS upgrade required by connect options but SQLx was built without TLS support enabled"), as
/// Dawneer's console did: it reached sqlx only through tower-sessions-sqlx-store's `postgres` feature. A binary is a
/// member with `src/main.rs`, `src/bin` or a `[[bin]]`; its features are those `cargo tree -p` resolves for it
/// alone, as its own build does.
fn postgres_tls(root: &Path, workspace: &str, locked: bool) -> Result<(), String> {
    let dir = root.join(workspace);
    let lock = fs::read_to_string(dir.join("Cargo.lock")).map_err(|error| error.to_string())?;
    if !lock.contains("\nname = \"sqlx-core\"\n") {
        println!("postgres-tls: {workspace} does not use sqlx");
        return Ok(());
    }
    let members = cargo_tree(
        &dir,
        &[
            "--workspace",
            "--depth",
            "0",
            "--prefix",
            "none",
            "-e",
            "normal",
        ],
        locked,
    )?;
    let mut binaries = std::collections::BTreeSet::new();
    for line in members.lines() {
        let Some((name, rest)) = line.split_once(' ') else {
            continue;
        };
        let Some((_, path)) = rest.split_once(" (") else {
            continue;
        };
        if is_binary(Path::new(path.trim_end_matches(')'))) {
            binaries.insert(name.to_owned());
        }
    }
    let mut without = Vec::new();
    let mut checked = 0;
    for name in &binaries {
        let features = cargo_tree(
            &dir,
            &[
                "-p",
                name,
                "-e",
                "features,normal",
                "-i",
                "sqlx-core",
                "--prefix",
                "none",
            ],
            locked,
        )?;
        if features.trim().is_empty() {
            continue;
        }
        checked += 1;
        if !features
            .lines()
            .any(|line| line.starts_with("sqlx-core feature \"_tls-"))
        {
            without.push(name.as_str());
        }
    }
    if without.is_empty() {
        println!(
            "postgres-tls: {workspace}: {checked} binaries reach sqlx, each with a TLS feature"
        );
        Ok(())
    } else {
        Err(format!(
            "postgres-tls: {workspace}: sqlx without a TLS feature in {}: name sqlx with one (sqlx 0.9: \
tls-rustls-ring-webpki) so Cargo unifies it in",
            without.join(", ")
        ))
    }
}

fn is_binary(member: &Path) -> bool {
    member.join("src/main.rs").is_file()
        || member.join("src/bin").is_dir()
        || fs::read_to_string(member.join("Cargo.toml"))
            .is_ok_and(|manifest| manifest.contains("[[bin]]"))
}

fn cargo_tree(dir: &Path, args: &[&str], locked: bool) -> Result<String, String> {
    let mut command = Command::new("cargo");
    command.current_dir(dir).arg("tree").args(args);
    if locked {
        command.arg("--locked");
    }
    let output = command
        .output()
        .map_err(|error| format!("could not spawn cargo tree: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo tree {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn postgres_production_shape(root: &Path, url: &str, base: &str) -> Result<(), String> {
    let gate = root.join("scripts/ci/foundation_postgres_production_shape.py");
    succeed(
        Command::new("python3")
            .arg(root.join("scripts/ci/test_foundation_postgres_production_shape.py")),
        "the gate's unit tests",
    )?;
    let touched = if base.is_empty() || base.bytes().all(|b| b == b'0') {
        println!("postgres-production-shape: no base commit (a manual run); the change cannot be told apart");
        "all".to_owned()
    } else {
        changed_paths(root, base, SHAPE_INPUTS)?
    };
    let base = if touched == "all" { "HEAD" } else { base };
    if touched.trim().is_empty() {
        println!(
            "postgres-production-shape: no migration or seed change; nothing to apply onto rows"
        );
        return Ok(());
    }
    let server = url
        .rsplit_once('/')
        .map(|(server, _)| server)
        .ok_or("the database url has no database")?;
    succeed(
        Command::new("psql")
            .args([
                url,
                "-X",
                "-q",
                "-v",
                "ON_ERROR_STOP=1",
                "-c",
                "create database shape_self_test",
                "-c",
            ])
            .arg("create database shape_change"),
        "psql create database",
    )?;
    let work = std::env::temp_dir().join(format!("xtask-shape-{}", std::process::id()));
    fs::create_dir_all(&work).map_err(|error| error.to_string())?;
    let result = (|| {
        let nullable = work.join("planted_nullable.sql");
        let required = work.join("planted_required.sql");
        fs::write(
            &nullable,
            "ALTER TABLE catalog.industrial_complex ADD COLUMN planted_note text;\n",
        )
        .map_err(|error| error.to_string())?;
        fs::write(
            &required,
            "ALTER TABLE catalog.industrial_complex ADD COLUMN planted_required text NOT NULL;\n",
        )
        .map_err(|error| error.to_string())?;
        let self_test = Command::new("python3")
            .arg(&gate)
            .args([
                "--database-url",
                &format!("{server}/shape_self_test"),
                "--base",
                "HEAD",
                "--try",
            ])
            .arg(&nullable)
            .arg("--try")
            .arg(&required)
            .output()
            .map_err(|error| format!("cannot run the gate: {error}"))?;
        let log = format!(
            "{}{}",
            String::from_utf8_lossy(&self_test.stdout),
            String::from_utf8_lossy(&self_test.stderr)
        );
        print!("{log}");
        if !self_test_refused_the_planted_column(self_test.status.success(), &log) {
            return Err(
                "FAILED: the self-test's required column did not fail on the seeded rows"
                    .to_owned(),
            );
        }
        println!("postgres-production-shape: self-test OK");
        succeed(
            Command::new("python3").arg(&gate).args([
                "--database-url",
                &format!("{server}/shape_change"),
                "--base",
                base,
            ]),
            "the production-shape gate",
        )
    })();
    let _ = fs::remove_dir_all(&work);
    result
}

/// What a change must touch for the production-shape step to apply anything onto rows.
const SHAPE_INPUTS: &[&str] = &[
    "platforms/foundation-platform/migrations",
    "platforms/foundation-platform/config/postgres-production-shape.json",
    "platforms/foundation-platform/config/postgres-seed-hints.json",
    "scripts/ci/foundation_postgres_production_shape.py",
    "tools/xtask/src/ci.rs",
];

/// The self-test passed only when the gate failed as a whole and its log shows the nullable column
/// applied and the required one refused: a seed that filled nothing cannot pass.
fn self_test_refused_the_planted_column(gate_succeeded: bool, log: &str) -> bool {
    !gate_succeeded
        && log.contains("planted_nullable.sql applied onto rows")
        && log.contains("planted_required.sql fails on tables that hold rows")
}

fn stdout(command: &mut Command) -> Result<String, String> {
    let output = command
        .output()
        .map_err(|error| format!("cannot run {command:?}: {error}"))?;
    if !output.status.success() {
        return Err(format!("{command:?} failed ({})", output.status));
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn succeed(command: &mut Command, what: &str) -> Result<(), String> {
    let status = command
        .status()
        .map_err(|error| format!("cannot run {what}: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{what} failed: {status}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shape_self_test_passes_only_when_the_required_column_was_refused_on_rows() {
        let both = "planted_nullable.sql applied onto rows\nplanted_required.sql fails on tables that hold rows\n";
        assert!(self_test_refused_the_planted_column(false, both));
        assert!(
            !self_test_refused_the_planted_column(true, both),
            "a gate that passed refused nothing"
        );
        assert!(!self_test_refused_the_planted_column(
            false,
            "planted_nullable.sql applied onto rows\n"
        ));
        assert!(!self_test_refused_the_planted_column(
            false,
            "planted_required.sql fails on tables that hold rows\n"
        ));
    }

    #[test]
    fn the_full_scan_and_the_change_scan_read_the_same_lockfiles() {
        let script = fs::read_to_string(crate::process::repo_root().join("scripts/ci/osv-scan.sh"))
            .expect("scripts/ci/osv-scan.sh");
        let quoted: Vec<String> = OSV_LOCKFILES
            .iter()
            .map(|glob| format!("'{glob}'"))
            .collect();
        assert!(
            script.contains(&format!("LOCKFILES=({})", quoted.join(" "))),
            "osv-scan.sh LOCKFILES is not OSV_LOCKFILES"
        );
    }

    #[test]
    fn the_allow_list_names_each_advisory_once_with_the_current_expiry_key() {
        let list = fs::read_to_string(crate::process::repo_root().join("osv-scanner.toml"))
            .expect("osv-scanner.toml");
        // OSV-Scanner uses only the first entry of an id, and warns on the deprecated key.
        assert!(!list.contains("ignoreUntil"), "use effectiveUntil");
        let mut ids: Vec<&str> = list
            .lines()
            .filter_map(|line| line.strip_prefix("id = "))
            .collect();
        let named = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), named, "an advisory is listed twice");
    }

    #[test]
    fn an_area_judges_bans_licenses_and_sources_never_advisories() {
        assert_eq!(SECTIONS, ["bans", "licenses", "sources"]);
    }

    #[test]
    fn a_change_with_no_base_cannot_be_told_apart() {
        assert!(changed_paths(Path::new("."), "", &["Cargo.lock"]).is_err());
        assert!(changed_paths(Path::new("."), "0000000000", &["Cargo.lock"]).is_err());
    }

    #[test]
    fn the_shape_step_reruns_when_its_own_code_changes() {
        assert!(SHAPE_INPUTS.contains(&"tools/xtask/src/ci.rs"));
        assert!(SHAPE_INPUTS.contains(&"platforms/foundation-platform/migrations"));
    }

    #[test]
    fn an_unknown_or_incomplete_command_prints_the_usage() {
        let run = |args: &[&str]| {
            run(
                Path::new("."),
                &args.iter().map(|a| (*a).to_owned()).collect::<Vec<_>>(),
            )
        };
        assert_eq!(run(&[]), Err(USAGE.to_owned()));
        assert_eq!(run(&["install-cargo-deny", "extra"]), Err(USAGE.to_owned()));
        assert_eq!(run(&["osv-gate", "--report-path"]), Err(USAGE.to_owned()));
        assert_eq!(run(&["osv-gate", "a", "b"]), Err(USAGE.to_owned()));
        assert_eq!(run(&["postgres-production-shape"]), Err(USAGE.to_owned()));
        assert_eq!(run(&["cargo-deny"]), Err(USAGE.to_owned()));
    }
}
