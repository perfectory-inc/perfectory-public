//! The plan `plan-silver-load-objects` writes, as every Silver stage reads it (root ADR-0280, amended
//! 2026-11-28 by root ADR-0626 §4).
//!
//! The planner takes each owed object from the Bronze ledger, so an entry carries what the ledger
//! knows of it: `collected_at`, when its collector's run collected it, and `landed_at`, when its row
//! was written. A stage reads a time from the entry, never from the key: a key names a provider file
//! and its bytes, and carries no run stamp (root ADR-0626 rule 5, G5).

use anyhow::Context;
use chrono::{DateTime, Utc};
use serde_json::Value;

/// The plan's format.
pub const PLAN_SCHEMA: &str = "foundation-platform.silver_load_objects.v1";

/// The environment name of a re-derivation's code version (root ADR-0120, 2026-12-10 addendum).
///
/// Dagster gives a Silver load lane's run its code version (the digest of the texts the lane derives
/// rows with) while no run of the lane succeeded under it (`collect_lane.derivation_environment`).
/// Set, the plan owes besides what is new the newest object of each provider file that no commit
/// records under it, and a load records each object it reads as [`recorded_as`].
pub const DERIVATION_ENV: &str = foundation_shared_kernel::settings::names::SILVER_LOAD_DERIVATION;
/// The snapshot summary field a re-derivation's commit names its code version in, so a reader sees
/// why the versions were appended.
pub const DERIVATION_SUMMARY: &str = "foundation.derivation";

/// A Silver load's re-derivation setting (root ADR-0410 R1: a setting is a clap argument).
#[derive(clap::Args, Clone, Debug, Default)]
struct Derivation {
    /// The code version this run re-derives under; unset for a load of what is new.
    #[arg(id = "silver_load_derivation", long = "silver-load-derivation", env = DERIVATION_ENV, value_parser = code_version_setting)]
    version: Option<String>,
}

fn code_version_setting(value: &str) -> Result<String, String> {
    code_version(value.trim()).map_err(|error| error.to_string())
}

/// The code version this run re-derives under ([`DERIVATION_ENV`]), or `None` for a load of what is
/// new.
///
/// # Errors
/// A value that is not a code version (64 lowercase hexadecimal digits): it is recorded after each
/// object's key, which an `@` or a `,` would break (root ADR-0120 §1).
pub fn derivation() -> anyhow::Result<Option<String>> {
    Ok(foundation_shared_kernel::settings::load::<Derivation>()?.version)
}

/// `version` when it is a code version (see [`derivation`]).
///
/// # Errors
/// As [`derivation`].
pub fn code_version(version: &str) -> anyhow::Result<String> {
    anyhow::ensure!(
        version.len() == 64
            && version
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)),
        "{DERIVATION_ENV}={version:?} is not a code version: 64 lowercase hexadecimal digits"
    );
    Ok(version.to_owned())
}

/// What a commit records object `key` as: the key, or `{key}@{version}` under a re-derivation, so the
/// object is loaded once more under each code version and once only under each (root ADR-0120 §1).
#[must_use]
pub fn recorded_as(key: &str, derivation: Option<&str>) -> String {
    derivation.map_or_else(|| key.to_owned(), |version| format!("{key}@{version}"))
}

/// The format of a `source_snapshot_id`: the run's start to the second, in UTC.
const SNAPSHOT_FORMAT: &str = "%Y%m%dT%H%M%SZ";

fn instant(entry: &Value, field: &str) -> anyhow::Result<DateTime<Utc>> {
    let key = entry["object_key"].as_str().unwrap_or("a planned object");
    let text = entry[field]
        .as_str()
        .with_context(|| format!("{key}: the plan carries no {field}"))?;
    DateTime::parse_from_rfc3339(text)
        .map(|at| at.with_timezone(&Utc))
        .with_context(|| format!("{key}: {field} {text:?} is not an instant"))
}

/// The `source_snapshot_id` of a planned object: its ledger row's `collected_at`, the run's start
/// (`20990102T030405Z`). A collector's run gives all of its objects this one value.
///
/// # Errors
/// An entry without a readable `collected_at`.
pub fn snapshot_id(entry: &Value) -> anyhow::Result<String> {
    Ok(instant(entry, "collected_at")?
        .format(SNAPSHOT_FORMAT)
        .to_string())
}

/// When a planned object landed: its ledger row's creation, which a re-key keeps (root ADR-0626 §4).
///
/// # Errors
/// An entry without a readable `landed_at`.
pub fn landed_at(entry: &Value) -> anyhow::Result<DateTime<Utc>> {
    instant(entry, "landed_at")
}

#[cfg(test)]
mod tests {
    use super::{code_version, landed_at, recorded_as, snapshot_id};
    use serde_json::json;

    /// A re-derivation records its objects under the lane's code version; a value that is none, which
    /// could break the record, is refused (root ADR-0120 §1).
    #[test]
    fn a_re_derivation_records_its_objects_under_the_code_version() -> anyhow::Result<()> {
        let version = "0123456789abcdef".repeat(4);
        assert_eq!(code_version(&version)?, version);
        for refused in [
            "",
            "rt_address_key@2214",
            "a,b",
            &version.to_uppercase(),
            &version[1..],
        ] {
            assert!(code_version(refused).is_err(), "{refused:?}");
        }
        assert_eq!(recorded_as("bronze/a.gz", None), "bronze/a.gz");
        assert_eq!(
            recorded_as("bronze/a.gz", Some(&version)),
            format!("bronze/a.gz@{version}")
        );
        Ok(())
    }

    #[test]
    fn the_snapshot_is_the_ledgers_collected_at_never_the_key() -> anyhow::Result<()> {
        let entry = json!({
            "object_key": "bronze/source=datagokr__onbid_real_estate_item/item-list--sha256-00.gz",
            "collected_at": "2099-01-02T03:04:05.678+00:00",
            "landed_at": "2099-01-02T03:09:00Z",
        });
        assert_eq!(snapshot_id(&entry)?, "20990102T030405Z");
        assert_eq!(landed_at(&entry)?.to_rfc3339(), "2099-01-02T03:09:00+00:00");
        assert!(snapshot_id(&json!({"object_key": "x"})).is_err());
        assert!(snapshot_id(&json!({"collected_at": "yesterday"})).is_err());
        Ok(())
    }
}
