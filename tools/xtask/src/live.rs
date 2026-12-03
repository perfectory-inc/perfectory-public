//! `cargo xtask live r2-lakehouse`: Foundation's live-resource harness (formerly
//! `scripts/verify/foundation-r2-lakehouse-live.sh`; shell inventory, root ADR-0270).
//!
//! The lanes own WHICH targets run (`cargo xtask integration foundation <lane>`, root ADR-0011); this
//! command owns what the lane runs against.
//!
//! - `r2-lakehouse`: the opt-in live Cloudflare R2 and R2 Data Catalog lanes. No emulator: R2 is the
//!   backend everywhere, so a missing setting is an error, never a skip. Settings come from the
//!   process, then from `FOUNDATION_PLATFORM_R2_LIVE_ENV_FILE` (default the area's `.env.local`), parsed
//!   without ever being executed; the process wins. The lane is admitted only for ci/ci, or
//!   production/developer with both production approvals, with the write confirmation and a
//!   smoke-bucket marker equal to the bucket. Not local/developer: its target, the dev bucket's R2 Data
//!   Catalog, is off since 2026-12-03; the bucket is the Lakekeeper canary's warehouse (root ADR-0633).

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

const USAGE: &str = "usage: cargo xtask live r2-lakehouse";

pub(crate) fn run(root: &Path, args: &[String]) -> Result<(), String> {
    match args
        .iter()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .as_slice()
    {
        ["r2-lakehouse"] => r2_lakehouse(root),
        _ => Err(USAGE.to_owned()),
    }
}

fn r2_lakehouse(root: &Path) -> Result<(), String> {
    let process: BTreeMap<String, String> = std::env::vars().collect();
    let named_file = process
        .get("FOUNDATION_PLATFORM_R2_LIVE_ENV_FILE")
        .filter(|v| !v.is_empty())
        .cloned();
    let file = named_file
        .clone()
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| root.join("platforms/foundation-platform/.env.local"));
    let dotenv = match std::fs::read_to_string(&file) {
        Ok(text) => parse_dotenv(&text),
        Err(_) if named_file.is_some() => {
            return Err(format!("env file does not exist: {}", file.display()))
        }
        Err(_) => Vec::new(),
    };
    let settings = merged(&process, dotenv);
    admit_r2_lane(&settings)?;
    let smoke = [
        ("FOUNDATION_PLATFORM_R2_LIVE_SMOKE", "1"),
        ("FOUNDATION_PLATFORM_R2_INVENTORY_LIVE_SMOKE", "1"),
        ("FOUNDATION_PLATFORM_LAKEHOUSE_LIVE_SMOKE", "1"),
        ("FOUNDATION_PLATFORM_BRONZE_OBJECT_STORAGE_DRIVER", "r2"),
    ];
    println!("xtask live r2-lakehouse: validating governed R2 runtime target");
    succeed(
        Command::new("cargo")
            .current_dir(root)
            .args([
                "run",
                "--locked",
                "--manifest-path",
                "platforms/foundation-platform/Cargo.toml",
            ])
            .args([
                "-p",
                "foundation-outbox-publisher",
                "--",
                "check-r2-runtime-target",
            ])
            .envs(&settings)
            .envs(smoke),
        "check-r2-runtime-target",
    )?;
    for lane in ["r2", "lakehouse"] {
        println!("xtask live r2-lakehouse: running the foundation {lane} lane");
        succeed(
            lane_command(root, lane)?.envs(&settings).envs(smoke),
            &format!("the foundation {lane} lane"),
        )?;
    }
    println!("xtask live r2-lakehouse: PASS (Cloudflare R2 and R2 Data Catalog)");
    Ok(())
}

/// `KEY=value` assignments of a dotenv file, never executed: comments and anything else skipped,
/// an optional `export`, whitespace trimmed, one pair of matching quotes removed.
fn parse_dotenv(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            if line.is_empty() || line.starts_with('#') {
                return None;
            }
            let line = line
                .strip_prefix("export")
                .filter(|rest| rest.starts_with(char::is_whitespace))
                .map_or(line, str::trim_start);
            let (name, value) = line.split_once('=')?;
            let name = name.trim_end();
            let valid = name
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
            if !valid {
                return None;
            }
            let value = value.trim();
            let unquoted = ['"', '\'']
                .iter()
                .find_map(|q| value.strip_prefix(*q).and_then(|v| v.strip_suffix(*q)))
                .unwrap_or(value);
            Some((name.to_owned(), unquoted.to_owned()))
        })
        .collect()
}

/// The process's variables, with the file's only where the process has none (CI's secrets win).
fn merged(
    process: &BTreeMap<String, String>,
    file: Vec<(String, String)>,
) -> BTreeMap<String, String> {
    let mut settings = process.clone();
    for (name, value) in file {
        settings.entry(name).or_insert(value);
    }
    settings
}

/// The fail-closed admission of the live R2 lanes.
fn admit_r2_lane(settings: &BTreeMap<String, String>) -> Result<(), String> {
    let get = |name: &str| {
        settings
            .get(name)
            .map(String::as_str)
            .filter(|value| !value.is_empty())
    };
    for name in [
        "FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET",
        "FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID",
        "FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY",
        "FOUNDATION_PLATFORM_RUNTIME_ENV",
        "FOUNDATION_PLATFORM_EXECUTION_CONTEXT",
        "FOUNDATION_PLATFORM_R2_LIVE_SMOKE_BUCKET",
        "FOUNDATION_PLATFORM_R2_LIVE_WRITE_CONFIRM",
        "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER",
        "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_URI",
        "FOUNDATION_PLATFORM_LAKEHOUSE_WAREHOUSE",
        "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_WRITER_TOKEN",
    ] {
        get(name).ok_or_else(|| format!("{name} is required"))?;
    }
    if get("FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT").is_none()
        && get("FOUNDATION_PLATFORM_R2_LAKEHOUSE_ACCOUNT_ID").is_none()
    {
        return Err("FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT or FOUNDATION_PLATFORM_R2_LAKEHOUSE_ACCOUNT_ID is required".to_owned());
    }
    match (
        get("FOUNDATION_PLATFORM_RUNTIME_ENV"),
        get("FOUNDATION_PLATFORM_EXECUTION_CONTEXT"),
    ) {
        (Some("ci"), Some("ci")) => {}
        (Some("local"), Some("developer")) => {
            return Err(concat!(
                "local/developer has no R2 Data Catalog: the dev bucket's is off since 2026-12-03 ",
                "and the bucket is the Lakekeeper canary's warehouse (root ADR-0633)"
            )
            .to_owned())
        }
        (Some("production"), Some("developer")) => {
            if get("FOUNDATION_PLATFORM_R2_LIVE_ALLOW_PRODUCTION") != Some("1") {
                return Err(
                    "production requires FOUNDATION_PLATFORM_R2_LIVE_ALLOW_PRODUCTION=1".to_owned(),
                );
            }
            if get("FOUNDATION_PLATFORM_PRELAUNCH_SHARED") != Some("1") {
                return Err("production requires FOUNDATION_PLATFORM_PRELAUNCH_SHARED=1".to_owned());
            }
        }
        _ => {
            return Err(
                "runtime/context must be ci/ci or explicitly approved production/developer"
                    .to_owned(),
            )
        }
    }
    if get("FOUNDATION_PLATFORM_R2_LIVE_WRITE_CONFIRM") != Some("1") {
        return Err("FOUNDATION_PLATFORM_R2_LIVE_WRITE_CONFIRM=1 is required".to_owned());
    }
    if get("FOUNDATION_PLATFORM_R2_LIVE_SMOKE_BUCKET")
        != get("FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET")
    {
        return Err("smoke bucket marker does not match R2 lakehouse bucket".to_owned());
    }
    if get("FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER") != Some("r2_data_catalog") {
        return Err(
            "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER must be r2_data_catalog".to_owned(),
        );
    }
    Ok(())
}

/// This binary's own `integration foundation <lane>` (the lane owns its targets).
fn lane_command(root: &Path, lane: &str) -> Result<Command, String> {
    let xtask = std::env::current_exe().map_err(|error| format!("cannot locate xtask: {error}"))?;
    let mut command = Command::new(xtask);
    command
        .current_dir(root)
        .args(["integration", "foundation", lane]);
    Ok(command)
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

    fn ready() -> BTreeMap<String, String> {
        [
            (
                "FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET",
                "foundation-platform-lakehouse-ci",
            ),
            (
                "FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT",
                "https://r2.example.invalid",
            ),
            (
                "FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID",
                "test-access",
            ),
            (
                "FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_SECRET_ACCESS_KEY",
                "test-secret",
            ),
            ("FOUNDATION_PLATFORM_RUNTIME_ENV", "ci"),
            ("FOUNDATION_PLATFORM_EXECUTION_CONTEXT", "ci"),
            (
                "FOUNDATION_PLATFORM_R2_LIVE_SMOKE_BUCKET",
                "foundation-platform-lakehouse-ci",
            ),
            ("FOUNDATION_PLATFORM_R2_LIVE_WRITE_CONFIRM", "1"),
            (
                "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER",
                "r2_data_catalog",
            ),
            (
                "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_URI",
                "https://catalog.example.invalid",
            ),
            ("FOUNDATION_PLATFORM_LAKEHOUSE_WAREHOUSE", "test-warehouse"),
            (
                "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_WRITER_TOKEN",
                "test-token",
            ),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
    }

    fn refused(edit: impl FnOnce(&mut BTreeMap<String, String>)) -> String {
        let mut settings = ready();
        edit(&mut settings);
        admit_r2_lane(&settings).expect_err("admitted")
    }

    #[test]
    fn complete_ci_settings_are_admitted() {
        assert_eq!(admit_r2_lane(&ready()), Ok(()));
    }

    #[test]
    fn local_developer_has_no_catalog_to_run_against() {
        assert!(refused(|s| {
            s.insert("FOUNDATION_PLATFORM_RUNTIME_ENV".into(), "local".into());
            s.insert(
                "FOUNDATION_PLATFORM_EXECUTION_CONTEXT".into(),
                "developer".into(),
            );
        })
        .contains("Lakekeeper canary"));
    }

    #[test]
    fn nothing_set_names_the_first_missing_setting() {
        assert!(admit_r2_lane(&BTreeMap::new())
            .unwrap_err()
            .contains("FOUNDATION_PLATFORM_R2_LAKEHOUSE_BUCKET"));
    }

    #[test]
    fn production_needs_both_approvals() {
        let production = |s: &mut BTreeMap<String, String>| {
            s.insert(
                "FOUNDATION_PLATFORM_RUNTIME_ENV".into(),
                "production".into(),
            );
            s.insert(
                "FOUNDATION_PLATFORM_EXECUTION_CONTEXT".into(),
                "developer".into(),
            );
            s.insert("FOUNDATION_PLATFORM_PRELAUNCH_SHARED".into(), "1".into());
        };
        assert!(refused(production).contains("FOUNDATION_PLATFORM_R2_LIVE_ALLOW_PRODUCTION=1"));
        let mut approved = ready();
        production(&mut approved);
        approved.insert(
            "FOUNDATION_PLATFORM_R2_LIVE_ALLOW_PRODUCTION".into(),
            "1".into(),
        );
        assert_eq!(admit_r2_lane(&approved), Ok(()));
        approved.remove("FOUNDATION_PLATFORM_PRELAUNCH_SHARED");
        assert!(admit_r2_lane(&approved)
            .unwrap_err()
            .contains("PRELAUNCH_SHARED=1"));
        assert!(refused(|s| {
            s.insert(
                "FOUNDATION_PLATFORM_EXECUTION_CONTEXT".into(),
                "developer".into(),
            );
        })
        .contains("runtime/context"));
    }

    #[test]
    fn each_fence_fails_closed_and_names_itself() {
        assert!(refused(|s| {
            s.remove("FOUNDATION_PLATFORM_R2_LAKEHOUSE_ENDPOINT");
        })
        .contains("ENDPOINT or FOUNDATION_PLATFORM_R2_LAKEHOUSE_ACCOUNT_ID"));
        assert!(refused(|s| {
            s.remove("FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID");
        })
        .contains("FOUNDATION_PLATFORM_LAKEHOUSE_WRITER_ACCESS_KEY_ID"));
        assert!(refused(|s| {
            s.insert(
                "FOUNDATION_PLATFORM_LAKEHOUSE_CATALOG_PROVIDER".into(),
                "iceberg_rest".into(),
            );
        })
        .contains("must be r2_data_catalog"));
        assert!(refused(|s| {
            s.insert(
                "FOUNDATION_PLATFORM_R2_LIVE_WRITE_CONFIRM".into(),
                "yes".into(),
            );
        })
        .contains("WRITE_CONFIRM=1"));
        assert!(refused(|s| {
            s.insert(
                "FOUNDATION_PLATFORM_R2_LIVE_SMOKE_BUCKET".into(),
                "other".into(),
            );
        })
        .contains("smoke bucket marker"));
        // An empty value is missing, as `[ -n "$X" ]` treated it.
        assert!(refused(|s| {
            s.insert(
                "FOUNDATION_PLATFORM_LAKEHOUSE_WAREHOUSE".into(),
                String::new(),
            );
        })
        .contains("FOUNDATION_PLATFORM_LAKEHOUSE_WAREHOUSE"));
    }

    #[test]
    fn a_dotenv_file_is_read_never_executed_and_the_process_wins() {
        let file = parse_dotenv(
            "# comment\n  export A=1\nB = \"two words\"\nC='$(rm -rf /)'\nD=plain # not a comment\n1BAD=x\nnot an assignment\nexporter=kept\n",
        );
        assert_eq!(
            file,
            vec![
                ("A".to_owned(), "1".to_owned()),
                ("B".to_owned(), "two words".to_owned()),
                ("C".to_owned(), "$(rm -rf /)".to_owned()),
                ("D".to_owned(), "plain # not a comment".to_owned()),
                ("exporter".to_owned(), "kept".to_owned()),
            ]
        );
        let process = BTreeMap::from([("A".to_owned(), "from-ci".to_owned())]);
        let settings = merged(&process, file);
        assert_eq!(settings["A"], "from-ci");
        assert_eq!(settings["B"], "two words");
    }

    #[test]
    fn an_unknown_command_prints_the_usage() {
        assert_eq!(run(Path::new("."), &[]), Err(USAGE.to_owned()));
        assert_eq!(
            run(Path::new("."), &["kafka".to_owned()]),
            Err(USAGE.to_owned())
        );
    }
}
