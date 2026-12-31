//! perfectory monorepo verification SSOT.
//!
//! ONE definition of "how each area is verified", run by CI (`.github/workflows/
//! *-ci.yml` rust jobs) and by hand. Dependency-free (std only).
//!
//! Usage (from the repository root):
//!   cargo xtask verify <area|all>   # area slugs: tools/areas.contract.json, plus `tooling`
//!   cargo xtask verify <area> --affected   # a pull request: only the crates it reaches, and every suite
//!   cargo xtask docs   # monorepo-wide lychee internal-link check (offline)
//!   cargo xtask ci <command>    # CI steps: install-cargo-deny, cargo-deny (src/ci.rs)

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::{exit, Command};

mod cargo_verify;
mod ci;
mod coverage;
mod process;
mod python_node;
mod selection;

use cargo_verify::*;
use coverage::LaneTarget;
use process::*;
use python_node::*;
use selection::*;

/// One monorepo area and its verification requirements.
struct Area {
    /// Short name used on the CLI.
    slug: &'static str,
    /// Path from the repository root.
    dir: &'static str,
    /// Non-Rust tests owned by this area and required by the same authoritative
    /// verification entrypoint. Empty means the area has no such suite.
    python_tests: &'static [PythonTests],
    /// Node package suites owned by this area and run by the same verification SSOT.
    node_tests: &'static [NodeTests],
    /// Live-resource lanes: each names a backend, the variables it needs and how its targets are
    /// gated. The targets name their lane themselves (`coverage`), so an empty list is a checkable
    /// claim: a target naming a lane the area lacks is refused.
    live_lanes: &'static [LiveLane],
}

/// One external resource and the exact test targets that need it.
///
/// The existing `Integration` runs `--workspace --all-features -- --ignored`,
/// which sweeps up every ignored test regardless of what it depends on. In the
/// Postgres job that means the R2/lakehouse/public-API tests also run,
/// find no such backend, take their "resource absent" branch, and are counted as
/// passes. A lane fixes that by running its own targets instead of sweeping: a test is
/// only ever run by the lane that provisions what it needs.
///
/// Each target names its lane where it is written (`#[ignore = "live:<lane>: <why>"]`) and
/// `coverage::discover` reads them, so no list of targets can miss one.
struct LiveLane {
    /// Lane selector: `cargo xtask integration <area> <lane>`.
    name: &'static str,
    /// Env var(s) the provisioner must set. xtask refuses to run the lane
    /// without them, so a lane can never "pass" against a missing backend.
    required_env: &'static [&'static str],
}

/// A test-shaped npm script that no workflow invokes ON PURPOSE.
///
/// `LiveLane.required_env` lets a Rust suite say "I need a backend CI does not
/// have" instead of quietly not running. TypeScript needed the same sentence.
/// Without it the completeness check has only two answers — invoked, or a
/// failure — and a script that legitimately cannot run on a GitHub-hosted runner
/// would force either a red CI or an exception list. Exception lists widen in
/// silence; a declaration carrying its own reason does not.
///
/// `requires` is prose on purpose: it is read by a human deciding whether the
/// constraint still holds, and its presence is what makes adding an entry a
/// visible, arguable change rather than a one-word suppression.
struct LocalOnlyScript {
    /// Repository-relative path of the declaring `package.json`.
    manifest: &'static str,
    /// The `scripts` key.
    script: &'static str,
    /// The resource a GitHub-hosted runner cannot provide.
    requires: &'static str,
}

/// Scripts deliberately outside CI, with the resource that keeps them out.
///
/// `coverage::check` accepts a test-shaped script when a workflow invokes it, an area's
/// `node_tests` owns it OR it appears here. Anything else fails.
const LOCAL_ONLY_SCRIPTS: &[LocalOnlyScript] = &[LocalOnlyScript {
    manifest: "products/gongzzang/apps/web/package.json",
    script: "probe:naver",
    // The vector-source reload probe launches Chromium with `--enable-gpu
    // --disable-software-rasterizer` (tests/probes/naver-sdk.probe.ts) and drives
    // the real Naver SDK. A GitHub-hosted runner has no GPU, so the probe is a
    // local capability check whose evidence is attached to the run, not a gate.
    requires: "hardware GL and the live Naver Maps SDK",
}];

/// What nextest is told of a lane: one selection for the targets of `tests/` and one for the tests under `src`, so that
/// neither builds what only the other runs. Each selection is one build, however many targets it holds.
fn lane_selections(targets: &[&LaneTarget]) -> Vec<Vec<String>> {
    let (of_tests, of_src): (Vec<&LaneTarget>, Vec<&LaneTarget>) = targets
        .iter()
        .partition(|target| target.select[0] == "--test");
    [of_tests, of_src]
        .into_iter()
        .filter(|targets| !targets.is_empty())
        .map(|targets| {
            let packages: BTreeSet<&str> = targets.iter().map(|t| t.package.as_str()).collect();
            let kinds: BTreeSet<&[String]> = targets.iter().map(|t| &t.select[..]).collect();
            let mut args = ["--locked", "--run-ignored", "only"]
                .map(str::to_owned)
                .to_vec();
            for package in packages {
                args.extend(["-p".to_owned(), package.to_owned()]);
            }
            // A library that two crates have is asked for once.
            let mut asked = BTreeSet::new();
            for kind in kinds {
                if kind[0] == "--test" {
                    args.extend_from_slice(kind);
                } else {
                    args.extend(kind.iter().filter(|flag| asked.insert(*flag)).cloned());
                }
            }
            args
        })
        .collect()
}

/// The `cargo test` invocation `verify` runs for an area (every live test is `#[ignore]`d in it).
const VERIFY_TESTS: [&str; 4] = ["test", "--locked", "--workspace", "--all-features"];

/// How many tests of `target` nextest is about to run, read from `cargo nextest list --message-format oneline`: a line is
/// the binary's id and the test's name, and the id is `<package>::<target>` for a target of `tests/`, `<package>` for a
/// library and `<package>::bin/<name>` for a binary.
fn listed_tests(listing: &str, target: &LaneTarget) -> usize {
    let own = |id: &str| match (id.strip_prefix(target.package.as_str()), &target.select[..]) {
        (Some(rest), [flag, test]) if flag == "--test" => rest.strip_prefix("::") == Some(test),
        (Some(rest), _) => rest.is_empty() || rest.starts_with("::bin/"),
        (None, _) => false,
    };
    listing
        .lines()
        .filter_map(|line| line.split_once(' '))
        .filter(|(id, _)| own(id))
        .count()
}

/// A lane target that runs nothing verified nothing. nextest fails a run that has no test at all; this fails a target
/// that has none while the others beside it do.
fn lane_target_verdict(
    area: &str,
    lane: &str,
    target: &LaneTarget,
    listing: &str,
) -> Result<usize, String> {
    match listed_tests(listing, target) {
        0 => Err(format!(
            "{area} lane '{lane}': `-p {} {}` runs 0 tests, and would have been recorded as a pass. \
             A lane runs the target's `#[ignore]` tests alone.",
            target.package,
            target.select.join(" ")
        )),
        count => Ok(count),
    }
}

struct PythonTests {
    /// Working directory relative to the area root.
    dir: &'static str,
    /// Optional Python module search path relative to `dir`.
    python_path: Option<&'static str>,
    /// Arguments following `python3`.
    args: &'static [&'static str],
    /// Discovery roots (area-relative) this suite is responsible for.
    ///
    /// `dir`/`args` say HOW the suite runs; `covers` says WHAT it claims. Without
    /// the second statement there is nothing to check the first against, and that
    /// silence is where four Python files (26 tests) sat unrun while CI stayed
    /// green — one of them asserting `assertIn(X)` and `assertNotIn(S)` with
    /// `S ⊂ X`, so it could never have passed had it ever run.
    ///
    /// `coverage::check` proves every Python file holding tests sits beneath exactly
    /// one of these roots (or a workflow names it). Zero means the file runs nowhere; more than one means
    /// ownership is ambiguous.
    covers: &'static [&'static str],
}

struct NodeTests {
    /// Working directory relative to the area root and containing the lockfile.
    dir: &'static str,
    /// Package scripts that collectively define verification for this package.
    scripts: &'static [&'static str],
    /// Script whose Vitest summary must prove that at least one test executed.
    test_script: &'static str,
}

#[derive(Debug, PartialEq, Eq)]
struct PythonCommandPlan {
    current_dir: PathBuf,
    python_path: Option<&'static str>,
    args: &'static [&'static str],
}

#[derive(Debug, PartialEq, Eq)]
struct NodeCommandPlan {
    current_dir: PathBuf,
    scripts: &'static [&'static str],
    test_script: &'static str,
}

const AREAS: &[Area] = &[
    Area {
        slug: "foundation",
        dir: "platforms/foundation-platform",
        python_tests: &[
            PythonTests {
                dir: "services/foundation-provider-acquisition-worker",
                python_path: Some("src"),
                args: &["-m", "pytest", "tests", "-q"],
                covers: &["services/foundation-provider-acquisition-worker/tests"],
            },
            PythonTests {
                dir: ".",
                python_path: None,
                args: &[
                    "-m",
                    "unittest",
                    "discover",
                    "-s",
                    "scripts/lakehouse/tests",
                    "-p",
                    "test_*.py",
                ],
                covers: &["scripts/lakehouse/tests"],
            },
            // The orchestration tests; the code location's package is on the path (orchestration/foundation_dagster).
            PythonTests {
                dir: ".",
                python_path: Some("orchestration"),
                args: &[
                    "-m",
                    "unittest",
                    "discover",
                    "-s",
                    "orchestration/tests",
                    "-p",
                    "test_*.py",
                ],
                covers: &["orchestration/tests"],
            },
            PythonTests {
                dir: ".",
                python_path: None,
                args: &[
                    "-m",
                    "unittest",
                    "discover",
                    "-s",
                    "tests/release_admission",
                    "-p",
                    "test_*.py",
                ],
                covers: &["tests/release_admission"],
            },
        ],
        node_tests: &[
            NodeTests {
                dir: "services/foundation-profile-gateway",
                scripts: &["lint", "config:check", "typecheck", "test", "build:check"],
                test_script: "test",
            },
            NodeTests {
                dir: "services/foundation-by-pnu-gateway",
                scripts: &["lint", "config:check", "typecheck", "test", "build:check"],
                test_script: "test",
            },
            NodeTests {
                dir: "services/foundation-tile-gateway",
                scripts: &["lint", "config:check", "typecheck", "test", "build:check"],
                test_script: "test",
            },
            NodeTests {
                dir: "services/foundation-map-edit-gateway",
                scripts: &["lint", "config:check", "typecheck", "test", "build:check"],
                test_script: "test",
            },
        ],
        // Foundation's DB-backed reads tests (catalog_*_reads, …) are `#[ignore]`
        // and need a migrated + seeded Postgres: CI's postgres-integration job provides it.
        live_lanes: &[LiveLane {
            name: "postgres",
            required_env: &["DATABASE_URL"],
        }],
    },
    Area {
        slug: "identity",
        dir: "platforms/identity-platform",
        python_tests: &[],
        node_tests: &[],

        // One variable per target, each the one that target actually reads. The
        // first table required IDENTITY_TEST_DATABASE_URL — which no test in the
        // repository has ever read — and omitted the provisioner URL that
        // `live_provisioning` does read, so the lane's promised refusal could
        // not fire for the target that needed it most.
        live_lanes: &[LiveLane {
            name: "postgres",
            required_env: &[
                "IDENTITY_ROLE_GRANT_TEST_DATABASE_URL",
                "IDENTITY_PROVISIONER_TEST_DATABASE_URL",
            ],
        }],
    },
    // The harness itself. Of this repository's Cargo workspaces this
    // was the one no area declared, so `verify` never entered it and its ten unit
    // tests ran nowhere — among them the tests proving that a lane which selects
    // zero tests is a failure, and that the count of a lane's tests is of what
    // actually ran. The mechanism guaranteeing every other suite runs was the one
    // suite nothing guaranteed.
    //
    // The neighbouring half of this was already found: an xtask change
    // retriggered no area CI, fixed in the workflows' paths.
    // That made the workflows *rerun* on an xtask change; it did not make any of
    // them *test* xtask. A path filter is not coverage.
    Area {
        slug: "tooling",
        dir: "tools/xtask",
        python_tests: &[],
        node_tests: &[],
        live_lanes: &[],
    },
];

fn main() {
    let github_actions = std::env::var("GITHUB_ACTIONS").ok();
    let rust_setup = std::env::var("PERFECTORY_RUST_SETUP").ok();
    if ci_rust_setup_missing(github_actions.as_deref(), rust_setup.as_deref()) {
        fail_usage(
            "this GitHub Actions job did not run `bash scripts/ci/rust-setup.sh` first; every CI              job that runs cargo goes through that one setup",
        );
    }
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    // A pull request verifies only the crates its change reaches.
    let affected = args.iter().any(|arg| arg == "--affected");
    args.retain(|arg| arg != "--affected");
    match args.first().map(String::as_str) {
        Some("verify") => {
            // One log for the whole gate. A failing repository check used to end the run before any
            // area was verified, and under `verify all` the first failing area hid every area after
            // it — the same rule-1 defect one level up from the stages inside `verify`.
            let mut log = FailureLog::default();
            let part = verify_part(
                args.get(2).map(String::as_str),
                args.get(3).map(String::as_str),
            )
            .unwrap_or_else(|| {
                fail_usage(
                    "usage: cargo xtask verify <area|all> [--part cargo|suites] [--affected]",
                )
            });
            // Whether every area's tests have a CI job is a fact of the whole repository, so it is read once.
            let target = args.get(1).map(String::as_str);
            if part != VerifyPart::Suites
                && matches!(target, Some("all" | "tooling" | "tools/xtask"))
            {
                repository_coverage(&mut log);
            }
            match args.get(1).map(String::as_str) {
                Some("all") => {
                    for area in AREAS {
                        eprintln!("\n=== xtask verify {} ===", area.slug);
                        verify(area, part, affected, &mut log);
                    }
                }
                Some(name) => match AREAS.iter().find(|a| a.slug == name || a.dir == name) {
                    Some(area) => verify(area, part, affected, &mut log),
                    None => fail_usage(&format!(
                        "unknown area '{name}'. known: {}, all",
                        AREAS.iter().map(|a| a.slug).collect::<Vec<_>>().join(", ")
                    )),
                },
                None => fail_usage("missing area: cargo xtask verify <area|all>"),
            }
            log.finish("verify");
        }
        Some("integration") => {
            // One log across every area and lane, for the same reason `verify` keeps one: under
            // `integration all` the first failing area used to hide every area after it.
            let mut log = FailureLog::default();
            match args.get(1).map(String::as_str) {
                Some("all") => {
                    for area in AREAS.iter().filter(|a| !a.live_lanes.is_empty()) {
                        eprintln!("\n=== xtask integration {} ===", area.slug);
                        integration(area, affected, &mut log);
                    }
                }
                Some(name) => match AREAS.iter().find(|a| a.slug == name || a.dir == name) {
                    // A third argument selects one live-resource lane; without it the
                    // area's Postgres suite runs as before.
                    Some(area) => match args.get(2).map(String::as_str) {
                        Some(lane) => integration_lane(area, lane, affected, &mut log),
                        None => integration(area, affected, &mut log),
                    },
                    None => fail_usage(&format!(
                        "unknown area '{name}'. known: {}, all",
                        AREAS.iter().map(|a| a.slug).collect::<Vec<_>>().join(", ")
                    )),
                },
                None => fail_usage(
                    "missing area: cargo xtask integration <area|all> [lane] [--affected]",
                ),
            }
            log.finish("integration");
        }
        Some("docs") => docs(),
        Some("ci") => {
            if let Err(message) = ci::run(&repo_root(), &args[1..]) {
                eprintln!("xtask ci: {message}");
                exit(1);
            }
        }
        _ => fail_usage(
            "usage: cargo xtask <verify <area|all> | integration <area|all> | docs | ci <command>>",
        ),
    }
}

/// The documentation link check: `scripts/ci/lychee-docs.sh`, the one lychee run CI's docs workflow
/// uses (the pinned image, `lychee.toml`, offline).
fn docs() {
    let root = repo_root();
    let mut command = Command::new("bash");
    command.current_dir(&root).arg("scripts/ci/lychee-docs.sh");
    run(&mut command);
}

/// Canonical verification for one area — the single policy.
/// Which half of `verify` to run.
///
/// Run whole, the Python/Node suites share the machine with cargo. On a 4-vCPU CI runner that is
/// the CPU cargo needs: measured, the suites beside cargo stretched the test build from 143 to
/// 209 s and the verify step stayed at about 12 minutes. CI therefore runs the two halves as two
/// jobs on two runners; locally `verify <area>` still runs everything as one command.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum VerifyPart {
    Whole,
    Cargo,
    Suites,
}

fn verify_part(flag: Option<&str>, value: Option<&str>) -> Option<VerifyPart> {
    match (flag, value) {
        (None, None) => Some(VerifyPart::Whole),
        (Some("--part"), Some("cargo")) => Some(VerifyPart::Cargo),
        (Some("--part"), Some("suites")) => Some(VerifyPart::Suites),
        _ => None,
    }
}

/// The crates to verify: all of them, or with `--affected` what the change scope selects. A
/// selector that cannot answer is a failure, never a quiet narrowing.
fn selection_for(area: &Area, affected: bool, log: &mut FailureLog) -> Option<Selection> {
    if !affected {
        return Some(Selection::All);
    }
    log.absorb(crate_selection(area))
}

fn verify(area: &Area, part: VerifyPart, affected: bool, log: &mut FailureLog) {
    let dir = repo_root().join(area.dir);
    if part == VerifyPart::Suites {
        return verify_python_and_node(area, &dir, log);
    }
    let Some(selection) = selection_for(area, affected, log) else {
        return;
    };
    match part {
        VerifyPart::Cargo => return verify_cargo(area, &dir, &selection, log),
        VerifyPart::Suites => return verify_python_and_node(area, &dir, log),
        VerifyPart::Whole => {}
    }

    // The Python and Node suites build nothing cargo builds and read nothing it writes, so they run
    // on their own thread beside fmt, clippy and the Rust tests rather than after them. Measured on
    // Foundation CI (2026-10-12): cargo took about 7 minutes and the suites behind it 6.5 more, one
    // after the other. Each suite still prints its output as one block and every failure from
    // either side is in the one log the run is judged by.
    run_beside(
        log,
        &format!("{} python/node verification", area.slug),
        |log| verify_cargo(area, &dir, &selection, log),
        |log| verify_python_and_node(area, &dir, log),
    );
}

/// Run the fast repository-structure checks before any expensive area build.
/// This keeps publication, licensing, and workflow safety in the same authoritative
/// `cargo xtask verify <area>` entrypoint as compile/test policy.
/// A local-only declaration outlives the script it excuses unless something
/// checks. A stale entry is worse than no entry: it silently pre-approves a name
/// someone may reuse later for a script that genuinely belongs in CI.
fn validate_local_only_scripts() {
    let root = repo_root();
    for entry in LOCAL_ONLY_SCRIPTS {
        let manifest = root.join(entry.manifest);
        let Ok(text) = std::fs::read_to_string(&manifest) else {
            eprintln!(
                "xtask: FAILED: local-only declaration names {}, which cannot be read.",
                entry.manifest
            );
            exit(1);
        };
        if !text.contains(&format!("\"{}\"", entry.script)) {
            eprintln!(
                "xtask: FAILED: {} no longer declares a '{}' script. Remove the \
                 local-only entry rather than leaving it to pre-approve that name.",
                entry.manifest, entry.script
            );
            exit(1);
        }
        if entry.requires.trim().is_empty() {
            eprintln!(
                "xtask: FAILED: local-only script '{}' must state the resource that \
                 keeps it out of CI.",
                entry.script
            );
            exit(1);
        }
    }
}

fn repository_coverage(log: &mut FailureLog) {
    validate_local_only_scripts();
    let root = repo_root();
    for problem in coverage::check(&root, AREAS, &root.join(".github/workflows")) {
        log.record(format!("coverage: {problem}"));
    }
}

/// Run an area's live-DB integration tests against an ALREADY-provisioned database
/// — the SSOT for the *command*, so it can't drift across CI and local.
/// `verify` (offline, DB-less) skips these; the DB is supplied by the caller via
/// `url_vars` (CI's service container). xtask refuses to run without them, so a DB-less invocation can
/// never masquerade as a pass — closing the "locally green, only CI runs the DB
/// tests" gap.
/// Run one named live-resource lane: only the targets it declares, and only
/// after the backend it needs is actually present.
///
/// This is the half of `integration` that does not sweep. `--ignored` over the
/// whole workspace cannot tell an R2 test from a Postgres one, so the Postgres
/// job ran both and the R2 half quietly passed against no bucket. A lane runs
/// its own targets and refuses to start without its own env, so "did not run"
/// can never be recorded as "verified".
fn integration_lane(area: &Area, lane_name: &str, affected: bool, log: &mut FailureLog) {
    let Some(lane) = area.live_lanes.iter().find(|lane| lane.name == lane_name) else {
        fail_usage(&format!(
            "unknown lane '{lane_name}' for {}. known: {}",
            area.slug,
            area.live_lanes
                .iter()
                .map(|lane| lane.name)
                .collect::<Vec<_>>()
                .join(", ")
        ));
    };
    for var in lane.required_env {
        if std::env::var(var).is_err() {
            fail_usage(&format!(
                "{} lane '{}' needs a live backend: {var} is unset. Provision it and \
                 export {var}, or do not request this lane.",
                area.slug, lane.name
            ));
        }
    }
    let Some(selection) = selection_for(area, affected, log) else {
        return;
    };
    let root = repo_root();
    let (targets, problems) = coverage::lane_targets(&root, area, lane.name);
    if !problems.is_empty() {
        problems.into_iter().for_each(|problem| log.record(problem));
        return;
    }
    let chosen: Vec<&LaneTarget> = targets
        .iter()
        .filter(|target| selection.verifies(&target.package))
        .collect();
    let Some(nextest) = pinned_tool_dir("cargo-nextest", log) else {
        return;
    };
    let dir = root.join(area.dir);
    let command = |head: &[&str], selection: &[String]| {
        let args: Vec<&str> = head
            .iter()
            .copied()
            .chain(selection.iter().map(String::as_str))
            .collect();
        let mut cargo = cargo_command(&dir, &args);
        cargo.env("PATH", path_with(&nextest));
        cargo
    };
    // What will run is listed before any of it does. A listing that failed is a build that failed.
    let mut listing = String::new();
    let mut runs = Vec::new();
    for selection in lane_selections(&chosen) {
        let list = [
            "nextest",
            "list",
            "--color",
            "never",
            "--message-format",
            "oneline",
        ];
        if let Some(listed) = log.absorb(stdout_of(&mut command(&list, &selection))) {
            listing.push_str(&listed);
            runs.push(command(&["nextest", "run", "--no-fail-fast"], &selection));
        }
    }
    let mut lane_total = 0;
    if log.failures.is_empty() {
        for target in &chosen {
            lane_total += log
                .absorb(lane_target_verdict(area.slug, lane.name, target, &listing))
                .unwrap_or(0);
        }
    }
    // Every run is made, whatever came of the one before: a lane is an authoritative gate.
    for mut run in runs {
        log.absorb(run_reporting(&mut run));
    }
    eprintln!(
        "xtask: {} lane '{}' ran {lane_total} test(s) across {} of {} target(s).",
        area.slug,
        lane.name,
        chosen.len(),
        targets.len()
    );
}

/// The caller of the bare form, `.github/workflows/ci.yml` job `foundation-db`, provisions a
/// Postgres and nothing else, so the bare form means the Postgres lane.
///
/// It used to mean `--workspace --all-features -- --ignored`, which also ran the
/// R2, lakehouse and public-API tests in that Postgres-only job. Each
/// found no backend of its own, took its "resource absent" branch, and was
/// counted as a pass, so a green Postgres job silently asserted nothing about
/// the other backends. Delegating to the lane runs exactly the targets Postgres
/// actually covers.
fn integration(area: &Area, affected: bool, log: &mut FailureLog) {
    let has_postgres_lane = area.live_lanes.iter().any(|lane| lane.name == "postgres");
    if !has_postgres_lane {
        fail_usage(&format!(
            "{} declares no 'postgres' lane. Known lanes: {}. Name one explicitly: \
             `cargo xtask integration {} <lane>`.",
            area.slug,
            if area.live_lanes.is_empty() {
                "(none)".to_owned()
            } else {
                area.live_lanes
                    .iter()
                    .map(|lane| lane.name)
                    .collect::<Vec<_>>()
                    .join(", ")
            },
            area.slug
        ));
    }
    integration_lane(area, "postgres", affected, log);
}

#[cfg(test)]
mod tests;
