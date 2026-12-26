//! A code change every lane's run follows (owner 10-31: all data follows code changes; made every
//! lane's on 2026-12-18).
//!
//! A lane's code version is its asset's Dagster code version (the digest of the texts the lane
//! derives rows with). While the lane's tables have not settled under it, Dagster gives each run of
//! the lane that version as [`REBUILD_ENV`] (`orchestration/foundation_dagster/code_change.py`). The
//! contract every command keeps, through the one decision of this module that fits it:
//!
//! - [`owed`]: a load of inputs it records (Bronze objects) owes, besides what is new, each input
//!   no commit records under the version, as if nothing were loaded under it; its commit records
//!   each input as [`recorded_as`], so a second run under the same version owes nothing;
//! - [`moved`]: an output that records the code version it was built under (a Gold versions build's
//!   base commit) is rebuilt whole when that version is not the run's;
//! - [`whole`]: an output that records no code version (a bake's generation, a tile set) is made
//!   whole again while the version is given;
//! - a load whose rows are what later rows were built on (a cadastral edition, a boundary round, a registration) goes
//!   forward only: new code owes what it holds nothing, and the run says so ([`settled`]).
//!
//! A run given the version that owed something commits. One that reports `unchanged` says that what
//! the version owes is done ([`settled`]: the same rows came of it, or an earlier run did it), or
//! Dagster settles nothing of it (`code_change.py` NOT_REBUILT): the lane stays on the owner's list
//! of code-changed lanes.

use std::collections::BTreeSet;

/// The environment name of the code version a run rebuilds under; unset, the run does what is new.
pub const REBUILD_ENV: &str = foundation_shared_kernel::settings::names::REBUILD_CODE_VERSION;
/// The snapshot summary field a commit under [`REBUILD_ENV`] names the version in, so a reader sees
/// why the rows were appended.
pub const COMMIT_SUMMARY: &str = "foundation.derivation";
/// The run summary field a command that read [`REBUILD_ENV`] and finished what the version owes
/// names it in, when that left it nothing to write (no edit to fold, an empty input, a first
/// publish an operator gates). Dagster settles such a run; one that wrote nothing without it did
/// not read the version (`code_change.outcome`, `not_rebuilt`).
pub const REBUILT_UNDER: &str = "rebuilt_under";

/// `summary`, naming the version it finished ([`REBUILT_UNDER`]) for a run under `rebuild` that leaves
/// nothing the version owes.
#[must_use]
pub fn settled(mut summary: serde_json::Value, rebuild: Option<&str>) -> serde_json::Value {
    if let Some(version) = rebuild {
        summary[REBUILT_UNDER] = version.into();
    }
    summary
}

/// The rebuild setting (a setting is a clap argument).
#[derive(clap::Args, Clone, Debug, Default)]
struct Rebuild {
    /// The code version this run rebuilds under; unset for a run of what is new.
    #[arg(id = "rebuild_code_version", long = "rebuild-code-version", env = REBUILD_ENV, value_parser = code_version_setting)]
    version: Option<String>,
}

fn code_version_setting(value: &str) -> Result<String, String> {
    code_version(value.trim()).map_err(|error| error.to_string())
}

/// The code version this run rebuilds under ([`REBUILD_ENV`]), or `None` for a run of what is new.
///
/// # Errors
/// A value that is not a code version (64 lowercase hexadecimal digits): it is recorded after each
/// input's key, which an `@` or a `,` would break.
pub fn rebuild() -> anyhow::Result<Option<String>> {
    Ok(foundation_shared_kernel::settings::load::<Rebuild>()?.version)
}

/// `version` when it is a code version (see [`rebuild`]).
///
/// # Errors
/// As [`rebuild`].
pub fn code_version(version: &str) -> anyhow::Result<String> {
    anyhow::ensure!(
        version.len() == 64
            && version
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{REBUILD_ENV}={version:?} is not a code version: 64 lowercase hexadecimal digits"
    );
    Ok(version.to_owned())
}

/// What a commit records input `key` as: the key, or `{key}@{version}` under a rebuild, so the input
/// is loaded once more under each code version and once only under each.
#[must_use]
pub fn recorded_as(key: &str, rebuild: Option<&str>) -> String {
    rebuild.map_or_else(|| key.to_owned(), |version| format!("{key}@{version}"))
}

/// Whether a load whose table records `recorded` still owes an input known by `keys` (its key and
/// the keys it had before with the same bytes): none of them recorded (as itself or under any
/// version), or, under a rebuild, none recorded under that version.
#[must_use]
pub fn owed<'a>(
    recorded: &BTreeSet<String>,
    mut keys: impl Iterator<Item = &'a str>,
    rebuild: Option<&str>,
) -> bool {
    !keys.any(|key| match rebuild {
        Some(_) => recorded.contains(&recorded_as(key, rebuild)),
        None => {
            recorded.contains(key)
                || recorded
                    .range(format!("{key}@")..)
                    .next()
                    .is_some_and(|found| found.starts_with(&format!("{key}@")))
        }
    })
}

/// Whether an output built under code version `built_under` (`None`: never built) is rebuilt whole
/// by a run of code version `code`.
#[must_use]
pub fn moved(built_under: Option<&str>, code: &str) -> bool {
    built_under != Some(code)
}

/// Whether an output that records no code version is made whole again: while a rebuild is given.
#[must_use]
pub const fn whole(rebuild: Option<&str>) -> bool {
    rebuild.is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    const V1: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    const V2: &str = "2222222222222222222222222222222222222222222222222222222222222222";

    #[test]
    fn an_input_is_owed_once_and_once_more_under_each_rebuild() {
        let recorded = BTreeSet::from(["a".to_owned(), recorded_as("b", Some(V1))]);
        assert!(!owed(&recorded, ["a"].into_iter(), None));
        assert!(
            !owed(&recorded, ["b"].into_iter(), None),
            "recorded under a version"
        );
        assert!(owed(&recorded, ["c"].into_iter(), None));
        assert!(
            owed(&recorded, ["a"].into_iter(), Some(V1)),
            "never under V1"
        );
        assert!(!owed(&recorded, ["b"].into_iter(), Some(V1)));
        assert!(owed(&recorded, ["b"].into_iter(), Some(V2)));
        assert!(
            !owed(&recorded, ["new", "b"].into_iter(), Some(V1)),
            "a former key counts"
        );
    }

    #[test]
    fn a_built_output_moves_with_its_code_and_an_unrecorded_one_with_the_rebuild() {
        assert!(moved(None, V1));
        assert!(moved(Some(V1), V2));
        assert!(!moved(Some(V1), V1));
        assert!(whole(Some(V1)));
        assert!(!whole(None));
    }

    #[test]
    fn a_settled_run_names_the_version_it_was_given_and_only_that() {
        let summary = serde_json::json!({"line": "x"});
        assert_eq!(settled(summary.clone(), None), summary);
        assert_eq!(
            settled(summary, Some(V1)),
            serde_json::json!({"line": "x", REBUILT_UNDER: V1})
        );
    }

    #[test]
    fn a_rebuild_is_a_code_version() {
        assert!(code_version(V1).is_ok());
        for bad in [
            "",
            "v2",
            &V1[1..],
            &"A".repeat(64),
            &format!("{}@", &V1[1..]),
        ] {
            assert!(code_version(bad).is_err(), "{bad:?} was taken");
        }
    }
}
