//! What runs where, read from the tree itself (SSOT item 26).
//!
//! A live test names its lane where it is written: `#[ignore = "live:<lane>: <why>"]` in a cargo
//! test target (`<crate>/tests/<target>.rs` or `tests/<target>/main.rs`, and the modules in
//! `tests/<target>/`) or beside the code it
//! tests, anywhere under `<crate>/src`. The lane table in `main.rs` keeps only each lane's name and
//! environment, so no list of targets exists to fall behind the tests.
//!
//! [`check`] reads the `Area` table: every live target belongs to one declared
//! lane, every Python test file to one suite (or a workflow), every Cargo workspace to an area,
//! and every test-shaped npm script to a workflow, an area suite or a local-only declaration.
//! `verify tooling` runs it once per CI run (`repository_coverage`).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::{Area, LOCAL_ONLY_SCRIPTS};

/// What `-p <package> <select>` names to cargo: a target of `tests/` (`--test <name>`), or the
/// tests a package keeps under `src`, in its library and its binaries.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct LaneTarget {
    pub(crate) package: String,
    pub(crate) select: Vec<String>,
}

/// Where the checks look: every tree that holds an area, a crate, a script or a workflow input.
const SCAN_ROOTS: &[&str] = &["platforms", "products", "consoles", "tools", "scripts"];
/// Directories no source lives under.
const PRUNED: &[&str] = &["target", "node_modules", ".git", ".venv", "__pycache__"];
const LIVE: &str = "live:";

/// Every file under `dir`, pruned dirs skipped, sorted.
fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(next) = todo.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let pruned = path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| PRUNED.contains(&name));
            if path.is_dir() {
                if !pruned {
                    todo.push(path);
                }
            } else {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

fn relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// `name` of a manifest's `[package]` table.
fn package_name(manifest: &str) -> Option<String> {
    let mut in_package = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            in_package = line == "[package]";
        } else if in_package {
            if let Some(value) = line.strip_prefix("name") {
                let value = value.trim_start().strip_prefix('=')?.trim();
                return Some(value.trim_matches('"').to_owned());
            }
        }
    }
    None
}

/// Each `#[ignore]` attribute of a source, as `Some(reason)` or `None` for a bare one. Only
/// attributes at the start of a line count, so one quoted in a comment is not a gate.
fn ignore_reasons(source: &str) -> Vec<Option<String>> {
    source
        .lines()
        .map(str::trim_start)
        .filter(|line| line.starts_with("#[ignore"))
        .map(|line| {
            let rest = line["#[ignore".len()..].trim_start();
            rest.strip_prefix('=')
                .and_then(|value| value.trim_start().strip_prefix('"'))
                .and_then(|value| value.split('"').next())
                .map(str::to_owned)
        })
        .collect()
}

/// The lane an ignore reason names: `live:<lane>: <why>` (or `live:<lane>` alone).
fn named_lane(reason: &str) -> Option<&str> {
    let rest = reason.strip_prefix(LIVE)?;
    let lane = rest.split(':').next().unwrap_or("").trim();
    (!lane.is_empty() && !lane.contains(char::is_whitespace)).then_some(lane)
}

/// The live tests a package keeps under `src`, as one target: where they are, their reasons, the target.
fn own_tests(root: &Path, manifest: &Path) -> Option<(String, Vec<Option<String>>, LaneTarget)> {
    let package = package_name(&std::fs::read_to_string(manifest).ok()?)?;
    let src = manifest.with_file_name("src");
    let reasons: Vec<_> = files_under(&src)
        .iter()
        .filter(|file| file.extension().is_some_and(|ext| ext == "rs"))
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .flat_map(|source| ignore_reasons(&source))
        .collect();
    // cargo refuses `--lib` for a package that has none.
    let library = src.join("lib.rs").is_file().then_some("--lib");
    let select = library.into_iter().chain(["--bins"]);
    let select = select.map(str::to_owned).collect();
    (!reasons.is_empty()).then(|| {
        (
            relative(root, &src),
            reasons,
            LaneTarget { package, select },
        )
    })
}

/// Every live target of an area, by lane, and what keeps a target from one lane.
pub(crate) fn discover(root: &Path, area: &Area) -> (Vec<(&'static str, LaneTarget)>, Vec<String>) {
    let mut targets = Vec::new();
    let mut problems = Vec::new();
    let lane_named = |name: &str| area.live_lanes.iter().find(|lane| lane.name == name);
    let known = || {
        let names: Vec<&str> = area.live_lanes.iter().map(|lane| lane.name).collect();
        if names.is_empty() {
            "(none)".to_owned()
        } else {
            names.join(", ")
        }
    };
    let mut found = Vec::new();
    let mut held: BTreeSet<PathBuf> = BTreeSet::new();
    let files = files_under(&root.join(area.dir));
    for file in files.clone() {
        if file.file_name().is_some_and(|name| name == "Cargo.toml") {
            found.extend(own_tests(root, &file));
            held.extend(files_under(&file.with_file_name("src")));
        }
        // A target is `tests/<target>.rs` or `tests/<target>/main.rs`, as cargo finds them.
        let folder_target = file.parent().filter(|folder| {
            file.file_name().is_some_and(|name| name == "main.rs")
                && folder.file_name().is_some_and(|name| name != "tests")
        });
        let named = folder_target.unwrap_or(&file);
        let Some(tests_dir) = named.parent() else {
            continue;
        };
        let crate_dir = tests_dir.parent().unwrap_or(tests_dir);
        let Some(test) = named.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        // `tests/common.rs` is a helper module (`mod common;`), not a target `--test` can name.
        if tests_dir.file_name().and_then(|name| name.to_str()) != Some("tests")
            || file.extension().and_then(|ext| ext.to_str()) != Some("rs")
        {
            continue;
        }
        if test == "common" {
            held.insert(file);
            continue;
        }
        let Some(package) = std::fs::read_to_string(crate_dir.join("Cargo.toml"))
            .ok()
            .and_then(|manifest| package_name(&manifest))
        else {
            continue;
        };
        let Ok(main) = std::fs::read_to_string(&file) else {
            continue;
        };
        let at = relative(root, &file);
        let target = LaneTarget {
            package,
            select: vec!["--test".to_owned(), test.to_owned()],
        };
        let mut reasons = ignore_reasons(&main);
        held.insert(file.clone());
        for module in files_under(&tests_dir.join(test)) {
            held.insert(module.clone());
            if module == file {
                continue;
            }
            if let Ok(source) = std::fs::read_to_string(&module) {
                reasons.extend(ignore_reasons(&source));
            }
        }
        found.push((at, reasons, target));
    }
    for file in files {
        let live = file.extension().is_some_and(|ext| ext == "rs")
            && !held.contains(&file)
            && std::fs::read_to_string(&file).is_ok_and(|text| !ignore_reasons(&text).is_empty());
        if live {
            problems.push(format!(
                "{}: its #[ignore] tests are in no target a lane runs. Put them under the crate's \
                 src, or in tests/<target>.rs, tests/<target>/main.rs or a module beside it",
                relative(root, &file)
            ));
        }
    }
    for (at, reasons, target) in found {
        let mut lanes = BTreeSet::new();
        for reason in &reasons {
            match reason.as_deref().and_then(named_lane) {
                Some(lane) => {
                    lanes.insert(lane.to_owned());
                }
                None => problems.push(format!(
                    "{at}: #[ignore{}] names no lane, so no lane would run it. \
                     Write #[ignore = \"live:<lane>: <why>\"] with one of {}'s lanes: {}",
                    reason
                        .as_ref()
                        .map(|r| format!(" = \"{r}\""))
                        .unwrap_or_default(),
                    area.slug,
                    known()
                )),
            }
        }
        match lanes.len() {
            0 => {}
            1 => {
                let name = lanes.pop_first().unwrap_or_default();
                match lane_named(&name) {
                    Some(lane) => targets.push((lane.name, target)),
                    None => problems.push(format!(
                        "{at}: names lane '{name}', which {} does not declare (lanes: {})",
                        area.slug,
                        known()
                    )),
                }
            }
            _ => problems.push(format!(
                "{at}: its tests name lanes {lanes:?}; a target runs in one lane (which \
                 runs all its ignored tests), so split it into one target per backend"
            )),
        }
    }
    targets.sort();
    (targets, problems)
}

/// The targets of one lane.
pub(crate) fn lane_targets(root: &Path, area: &Area, lane: &str) -> (Vec<LaneTarget>, Vec<String>) {
    let (targets, problems) = discover(root, area);
    let mine = targets
        .into_iter()
        .filter(|(name, _)| *name == lane)
        .map(|(_, target)| target)
        .collect();
    (mine, problems)
}

/// Every problem of the tree, empty when each test runs somewhere.
pub(crate) fn check(root: &Path, areas: &[Area], workflows: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    for area in areas {
        problems.extend(discover(root, area).1);
        problems.extend(target_problems(root, area));
    }
    let workflow_texts: Vec<String> = files_under(workflows)
        .iter()
        .filter_map(|file| std::fs::read_to_string(file).ok())
        .collect();
    let scanned: Vec<PathBuf> = SCAN_ROOTS
        .iter()
        .flat_map(|scan| files_under(&root.join(scan)))
        .collect();
    problems.extend(python_problems(root, areas, &scanned, &workflow_texts));
    problems.extend(workspace_problems(root, areas, &scanned));
    problems.extend(script_problems(root, areas, &scanned, &workflow_texts));
    problems
}

/// A crate's `tests/` is one target, since each target is a binary of its own to build and link, and its `main.rs` names
/// every file beside it: one it does not name is never compiled.
fn target_problems(root: &Path, area: &Area) -> Vec<String> {
    let is_rust = |file: &PathBuf| file.extension().is_some_and(|ext| ext == "rs");
    let mut problems = Vec::new();
    for manifest in files_under(&root.join(area.dir)) {
        if manifest.file_name().is_none_or(|name| name != "Cargo.toml") {
            continue;
        }
        let tests = manifest.with_file_name("tests");
        let entries = || std::fs::read_dir(&tests).into_iter().flatten().flatten();
        let mut targets: Vec<PathBuf> = entries()
            .map(|entry| entry.path())
            .filter(|path| is_rust(path) || path.join("main.rs").is_file())
            .collect();
        targets.sort();
        if targets.len() > 1 {
            let names: Vec<String> = targets.iter().map(|path| relative(root, path)).collect();
            problems.push(format!(
                "{}: a crate's tests are one target, tests/<name>/main.rs with a `mod` for each file; it has {}",
                relative(root, &tests),
                names.join(", ")
            ));
        }
        for target in targets {
            let Ok(main) = std::fs::read_to_string(target.join("main.rs")) else {
                continue;
            };
            for file in files_under(&target).iter().filter(|file| is_rust(file)) {
                let stem = file.file_stem().and_then(|stem| stem.to_str());
                let beside = file.parent() == Some(target.as_path());
                if let Some(stem) = stem.filter(|stem| beside && *stem != "main") {
                    if !main.lines().any(|line| line == format!("mod {stem};")) {
                        problems.push(format!(
                            "{}: main.rs beside it has no `mod {stem};`, so it is never compiled",
                            relative(root, file)
                        ));
                    }
                }
            }
        }
    }
    problems
}

/// A Python file with tests in it (found by content, not name) sits under exactly one area
/// suite's `covers` root, or a workflow names it or discovers its folder.
fn python_problems(
    root: &Path,
    areas: &[Area],
    files: &[PathBuf],
    workflows: &[String],
) -> Vec<String> {
    let mut problems = Vec::new();
    for file in files
        .iter()
        .filter(|file| file.extension().is_some_and(|ext| ext == "py"))
    {
        let Ok(text) = std::fs::read_to_string(file) else {
            continue;
        };
        let has_tests = text.lines().map(str::trim_start).any(|line| {
            line.starts_with("def test_")
                || (line.starts_with("class ") && line.contains('(') && line.contains("TestCase"))
        });
        if !has_tests {
            continue;
        }
        let at = relative(root, file);
        let name = file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("");
        if !(name.starts_with("test_") || name.ends_with("_test.py")) {
            problems.push(format!(
                "{at}: holds tests but is named outside test_*.py / *_test.py, so no runner discovers it"
            ));
            continue;
        }
        let folder = at.rsplit_once('/').map_or("", |(folder, _)| folder);
        let discovered = format!("unittest discover -s {folder} ");
        let owners = areas
            .iter()
            .flat_map(|area| {
                area.python_tests.iter().flat_map(move |suite| {
                    suite.covers.iter().map(move |covers| (area.dir, *covers))
                })
            })
            .filter(|(dir, covers)| at.starts_with(&format!("{dir}/{covers}/")))
            .count();
        match owners {
            1 => {}
            0 if workflows
                .iter()
                .any(|text| text.contains(&at) || text.contains(&discovered)) => {}
            0 => problems.push(format!(
                "{at}: claimed by no area's python_tests covers root and named by no workflow"
            )),
            many => problems.push(format!(
                "{at}: claimed by {many} covers roots; exactly one is required"
            )),
        }
    }
    problems
}

/// Every Cargo workspace is an area's directory, or `verify` never enters it.
fn workspace_problems(root: &Path, areas: &[Area], files: &[PathBuf]) -> Vec<String> {
    files
        .iter()
        .filter(|file| file.file_name().is_some_and(|name| name == "Cargo.toml"))
        .filter(|file| {
            std::fs::read_to_string(file)
                .is_ok_and(|text| text.lines().any(|line| line.trim() == "[workspace]"))
        })
        .filter_map(|file| {
            let dir = relative(root, file.parent()?);
            (!areas.iter().any(|area| area.dir == dir))
                .then(|| format!("{dir}: a Cargo workspace no Area declares, so `cargo xtask verify` never enters it"))
        })
        .collect()
}

/// A test-shaped npm script (its name holds `test` or `probe`) is invoked by a workflow, owned by
/// an area's `node_tests`, or declared local-only with its reason.
fn script_problems(
    root: &Path,
    areas: &[Area],
    files: &[PathBuf],
    workflows: &[String],
) -> Vec<String> {
    let manifests: Vec<&PathBuf> = files
        .iter()
        .filter(|file| file.file_name().is_some_and(|name| name == "package.json"))
        .collect();
    let scripts = match scripts_of(&manifests) {
        Ok(scripts) => scripts,
        Err(problem) => return vec![problem],
    };
    let mut problems = Vec::new();
    for (file, script) in scripts {
        if !(script.contains("test") || script.contains("probe")) {
            continue;
        }
        let manifest = relative(root, Path::new(&file));
        let invoked = workflows
            .iter()
            .any(|workflow| invokes(workflow, &format!("run {script}")));
        let owned = areas.iter().any(|area| {
            area.node_tests.iter().any(|suite| {
                format!("{}/{}/package.json", area.dir, suite.dir) == manifest
                    && suite.scripts.contains(&script.as_str())
            })
        });
        let local_only = LOCAL_ONLY_SCRIPTS
            .iter()
            .any(|entry| entry.manifest == manifest && entry.script == script);
        if !(invoked || owned || local_only) {
            problems.push(format!(
                "{manifest} script '{script}': no workflow invokes it, no area suite owns it and \
                 it is not declared local-only"
            ));
        }
    }
    problems
}

/// Each manifest's top-level `scripts` keys as (manifest, script), read by Python's json module
/// (xtask has no dependencies; the Python suites it runs already need python3).
fn scripts_of(manifests: &[&PathBuf]) -> Result<Vec<(String, String)>, String> {
    if manifests.is_empty() {
        return Ok(Vec::new());
    }
    const READ: &str = "import json, sys\n\
        for path in sys.argv[1:]:\n\
        \x20   with open(path, encoding='utf-8') as handle:\n\
        \x20       data = json.load(handle)\n\
        \x20   for name in (data.get('scripts') or {}) if isinstance(data, dict) else ():\n\
        \x20       print(f'{path}\\t{name}')\n";
    let output = std::process::Command::new("python3")
        .arg("-I")
        .arg("-c")
        .arg(READ)
        .args(manifests)
        .output()
        .map_err(|error| format!("cannot run python3 to read package.json scripts: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "python3 could not read the package.json scripts: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| line.trim_end_matches('\r').split_once('\t'))
        .map(|(path, name)| (path.to_owned(), name.to_owned()))
        .collect())
}

/// `text` holds `call` followed by no word character.
fn invokes(text: &str, call: &str) -> bool {
    text.match_indices(call).any(|(at, _)| {
        !text[at + call.len()..]
            .chars()
            .next()
            .is_some_and(|next| next.is_alphanumeric() || next == '_')
    })
}

#[cfg(test)]
#[path = "coverage_tests.rs"]
mod tests;
