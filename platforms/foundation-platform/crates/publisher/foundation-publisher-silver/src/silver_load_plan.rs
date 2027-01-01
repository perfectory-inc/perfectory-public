//! The plan `plan-silver-load-objects` writes, as every Silver stage reads it (amended
//! 2026-11-28).
//!
//! The planner takes each owed object from the Bronze ledger, so an entry carries what the ledger
//! knows of it: `collected_at`, when its collector's run collected it, and `landed_at`, when its row
//! was written. A stage reads a time from the entry, never from the key: a key names a provider file
//! and its bytes, and carries no run stamp (G5).

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use serde_json::Value;

/// The plan's format.
pub const PLAN_SCHEMA: &str = "foundation-platform.silver_load_objects.v1";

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

/// The day in Korea of a snapshot id ([`snapshot_id`]): what the rows of a source asked again and again are as of.
///
/// # Errors
/// Another text than a snapshot id.
pub fn day_of_snapshot(source_snapshot_id: &str) -> anyhow::Result<String> {
    let at = NaiveDateTime::parse_from_str(source_snapshot_id, SNAPSHOT_FORMAT)
        .with_context(|| format!("{source_snapshot_id:?} is no snapshot id"))?;
    Ok((at + TimeDelta::hours(9)).format("%Y-%m-%d").to_string())
}

/// When a planned object landed: its ledger row's creation, which a re-key keeps.
///
/// # Errors
/// An entry without a readable `landed_at`.
pub fn landed_at(entry: &Value) -> anyhow::Result<DateTime<Utc>> {
    instant(entry, "landed_at")
}

/// One Bronze object a plan fetched, and the table it loads into.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub struct PlannedObject {
    /// When the collector's run collected it ([`snapshot_id`]).
    pub source_snapshot_id: String,
    /// Its key in the lakehouse bucket.
    pub object_key: String,
    /// What the table records of it.
    pub landing: String,
    /// The table it loads into.
    pub table: String,
    /// The Bronze source it is of, by its ledger's slug.
    pub source: String,
    /// Where the plan put the object.
    pub path: PathBuf,
}

/// Every object the plans in `plan_dirs` fetched, oldest run first.
///
/// # Errors
/// Refuses another plan format, an entry without its key, source or time, a local path outside its plan, and an object
/// the plans name twice for one table.
pub fn planned_objects(plan_dirs: &[PathBuf]) -> anyhow::Result<Vec<PlannedObject>> {
    let mut objects = Vec::new();
    for plan_dir in plan_dirs {
        let plan: Value = serde_json::from_slice(
            &std::fs::read(plan_dir.join("plan.json"))
                .with_context(|| format!("cannot read the plan in {}", plan_dir.display()))?,
        )?;
        ensure!(
            plan["schema_version"] == PLAN_SCHEMA,
            "{}: not a {PLAN_SCHEMA} plan",
            plan_dir.display()
        );
        let table = plan["table"]
            .as_str()
            .with_context(|| format!("{}: the plan names no table", plan_dir.display()))?;
        for entry in plan["objects"]
            .as_array()
            .context("the plan lists no objects")?
        {
            let text = |field: &str| {
                entry[field]
                    .as_str()
                    .with_context(|| format!("a planned object of {table} has no {field}"))
            };
            let (key, local) = (text("object_key")?, text("local_path")?);
            ensure!(
                !local.starts_with('/') && !local.split('/').any(|part| part == ".."),
                "{key}: the local path {local:?} leaves the plan directory"
            );
            objects.push(PlannedObject {
                source_snapshot_id: snapshot_id(entry)?,
                object_key: key.to_owned(),
                landing: text("landing")?.to_owned(),
                table: table.to_owned(),
                source: text("source_slug")?.to_owned(),
                path: plan_dir.join(local),
            });
        }
    }
    objects.sort();
    let mut seen = BTreeSet::new();
    for object in &objects {
        ensure!(
            seen.insert((&object.table, &object.landing)),
            "the plans name {} twice for {}",
            object.landing,
            object.table
        );
    }
    Ok(objects)
}

/// The plan directories of `root`: `root` itself when it holds the plan, else one per table under it.
///
/// # Errors
/// Returns an error when `root` cannot be listed.
pub fn plan_dirs(root: &Path) -> anyhow::Result<Vec<PathBuf>> {
    // A lane of one source plans into its work directory itself, a lane of several into a directory of it per
    // table (`silver_load_lane::run_passes`). Incident: B3's real-transaction lane, of one source, read none of
    // the six objects its plan fetched and stopped on owing them again (2026-12-04 02:05Z).
    if root.join("plan.json").is_file() {
        return Ok(vec![root.to_path_buf()]);
    }
    let mut dirs = std::fs::read_dir(root)
        .with_context(|| format!("cannot list {}", root.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.join("plan.json").is_file())
        .collect::<Vec<_>>();
    dirs.sort();
    Ok(dirs)
}

#[cfg(test)]
mod tests {
    use super::{day_of_snapshot, landed_at, plan_dirs, planned_objects, snapshot_id, PLAN_SCHEMA};
    use serde_json::json;

    #[test]
    fn a_plan_names_its_table_and_each_object_once_oldest_first() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let entry = |key: &str, day: &str| {
            json!({"object_key": key, "landing": key, "source_slug": "synthetic", "local_path": "objects/a.gz",
                   "collected_at": format!("{day}T03:04:05.9Z")})
        };
        let write = |objects: serde_json::Value, schema: &str| {
            std::fs::write(
                directory.path().join("plan.json"),
                json!({"schema_version": schema, "table": "silver.synthetic", "objects": objects})
                    .to_string(),
            )
        };
        let plans = [directory.path().to_path_buf()];
        write(
            json!([entry("a", "2099-01-03"), entry("b", "2099-01-02")]),
            PLAN_SCHEMA,
        )?;
        let found = planned_objects(&plans)?;
        // The run is the ledger's collected_at the plan carries, never a part of the key.
        assert_eq!(
            found
                .iter()
                .map(|object| (
                    object.object_key.as_str(),
                    object.source_snapshot_id.as_str(),
                    object.table.as_str(),
                    object.source.as_str()
                ))
                .collect::<Vec<_>>(),
            [
                ("b", "20990102T030405Z", "silver.synthetic", "synthetic"),
                ("a", "20990103T030405Z", "silver.synthetic", "synthetic")
            ]
        );
        write(
            json!([entry("a", "2099-01-02"), entry("a", "2099-01-03")]),
            PLAN_SCHEMA,
        )?;
        assert!(planned_objects(&plans).is_err(), "one object twice");
        // One that came back after another had taken its place is loaded once more.
        let mut back = entry("a", "2099-01-03");
        back["landing"] = json!("a#20990103T030405000000Z-run");
        write(json!([entry("a", "2099-01-02"), back]), PLAN_SCHEMA)?;
        assert_eq!(planned_objects(&plans)?.len(), 2);
        write(json!([entry("a", "2099-01-02")]), "another")?;
        assert!(planned_objects(&plans).is_err(), "another format");
        let mut outside = entry("a", "2099-01-02");
        outside["local_path"] = json!("../a.gz");
        write(json!([outside]), PLAN_SCHEMA)?;
        assert!(planned_objects(&plans).is_err(), "a path outside the plan");
        Ok(())
    }

    /// A lane of one source plans into its work directory itself, a lane of several into a directory per table; both
    /// are read (incident: B3's real-transaction lane read none of its six planned objects, 2026-12-04).
    #[test]
    fn a_plan_in_the_work_directory_itself_is_read_and_plans_per_table_too() -> anyhow::Result<()> {
        let one = tempfile::tempdir()?;
        std::fs::write(one.path().join("plan.json"), "{}")?;
        assert_eq!(plan_dirs(one.path())?, [one.path().to_path_buf()]);
        let several = tempfile::tempdir()?;
        for table in ["silver.b", "silver.a"] {
            std::fs::create_dir_all(several.path().join(table))?;
            std::fs::write(several.path().join(table).join("plan.json"), "{}")?;
        }
        std::fs::create_dir_all(several.path().join("not-a-plan"))?;
        assert_eq!(
            plan_dirs(several.path())?,
            [
                several.path().join("silver.a"),
                several.path().join("silver.b")
            ]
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

    #[test]
    fn a_snapshots_day_is_the_day_in_korea() -> anyhow::Result<()> {
        assert_eq!(day_of_snapshot("20990102T145959Z")?, "2099-01-02");
        assert_eq!(day_of_snapshot("20990102T150000Z")?, "2099-01-03");
        assert!(day_of_snapshot("price:1|exclusive:2|vintage:209901").is_err());
        Ok(())
    }
}
