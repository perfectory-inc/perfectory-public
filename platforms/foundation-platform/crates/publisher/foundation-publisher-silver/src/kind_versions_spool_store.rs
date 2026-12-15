//! The spool a restarted run takes back (W129, coordinator 2026-12-12).
//!
//! A restarted run takes the spool back from the work store instead of reading every input again.
//!
//! [`spool`](crate::kind_versions_stage::spool) reads every input of a kind once, which on AWS took
//! 25 to 50 minutes of the real-transaction build before its first 시도. A run cut short (a Spot
//! reclaim, a killed task) kept the 시도 it committed, but its retry read every input again, and on
//! Fargate Spot ten runs in a row were reclaimed before the next 시도 could commit (2026-12-11 15:36
//! to 2026-12-12 00:20 UTC). What a spool leaves is the session's database and the spool directory's
//! files; both are a function of the run's identity (`run_id`: the table, its input pins, the code
//! and the served edition) and the instant it is built as of, so a run of the same identity can take
//! them back as they were.
//!
//! The database goes by `DuckDB`'s own `EXPORT DATABASE` / `IMPORT DATABASE` (tables with their
//! rows, views and macros, defaults and overloads included), the session's temporary tables as copies
//! in the exported database, its temporary views by their own SQL; a session that holds a temporary
//! macro is not kept (no catalog function gives its definition whole). The files go as they are. The
//! manifest is written last: a store with no manifest holds nothing a run takes back. The bucket's
//! lifecycle expires what a run left (contract `collect.work_store.expire_days`).

use std::path::{Path, PathBuf};

use anyhow::{ensure, Context};
use duckdb::Connection;
use foundation_outbox::object_storage::{R2ObjectStorage, WorkStoreSettings, WORK_BUCKET_ENV};
use foundation_shared_kernel::settings;
use serde::{Deserialize, Serialize};

use crate::kind_versions_stage::{sql_dir, Spooled};

/// The shape of what this module keeps: a manifest of another shape is not taken back.
pub const FORMAT: u32 = 1;
/// The name a temporary table's copy carries in the exported database.
const KEPT_TEMP_PREFIX: &str = "kept_temp__";
/// The manifest's object, under the store's prefix.
const MANIFEST: &str = "manifest.json";

/// What a kept spool holds.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct Manifest {
    /// [`FORMAT`].
    pub format: u32,
    /// What the spool reported when it was read.
    pub spooled: Spooled,
    /// The session's temporary tables, kept as `kept_temp__<name>` in the exported database.
    pub temp_tables: Vec<String>,
    /// The SQL of the session's temporary views, in the order they were made.
    pub temp_views: Vec<String>,
    /// The exported database's files, relative to its directory.
    pub session_files: Vec<String>,
    /// The spool directory's files, relative to it.
    pub spool_files: Vec<String>,
    /// The bytes of every file kept.
    pub bytes: u64,
}

/// The objects of one run identity's spool: `work/<job>/spool/<key>/` in the work store.
pub struct SpoolStore {
    storage: R2ObjectStorage,
    prefix: String,
}

impl SpoolStore {
    /// The store of `job`'s spool of the run identity `key`.
    ///
    /// `None` when the lane has no work store (`collect_lane` names it for a lane that declares a
    /// `work/` prefix).
    ///
    /// # Errors
    /// The job or the key is not a plain name, or the work store's settings are unusable.
    pub async fn from_env(job: &str, key: &str) -> anyhow::Result<Option<Self>> {
        if settings::one(WORK_BUCKET_ENV)?.is_none_or(|bucket| bucket.trim().is_empty()) {
            return Ok(None);
        }
        Ok(Some(Self {
            storage: R2ObjectStorage::work_store(&WorkStoreSettings::from_env()?).await?,
            prefix: prefix(job, key)?,
        }))
    }

    /// The manifest the store holds, when a run kept a spool of this shape.
    ///
    /// # Errors
    /// The work store refuses the read or the manifest is not one.
    pub async fn manifest(&self) -> anyhow::Result<Option<Manifest>> {
        let key = format!("{}{MANIFEST}", self.prefix);
        if !self.storage.object_exists(&key).await? {
            return Ok(None);
        }
        let manifest: Manifest =
            serde_json::from_slice(&self.storage.get_object_bytes(&key).await?)
                .with_context(|| format!("{key} is not a spool manifest"))?;
        Ok((manifest.format == FORMAT).then_some(manifest))
    }

    /// Downloads what `manifest` names: the exported database into `session`, the spool's files
    /// into `spool`.
    ///
    /// # Errors
    /// A file name is not plain, the work store refuses a read, or a file cannot be written.
    pub async fn fetch(
        &self,
        manifest: &Manifest,
        session: &Path,
        spool: &Path,
    ) -> anyhow::Result<()> {
        for (part, dir, files) in [
            ("session", session, &manifest.session_files),
            ("spool", spool, &manifest.spool_files),
        ] {
            for name in files {
                let path = local(dir, name)?;
                if let Some(parent) = path.parent() {
                    std::fs::create_dir_all(parent)?;
                }
                self.storage
                    .get_file(&format!("{}{part}/{name}", self.prefix), &path)
                    .await?;
            }
        }
        Ok(())
    }

    /// Uploads the exported database in `session` and the spool's files in `spool`, then
    /// `manifest`, which says the store is whole.
    ///
    /// # Errors
    /// A file cannot be read or the work store refuses a write.
    pub async fn keep(
        &self,
        manifest: &Manifest,
        session: &Path,
        spool: &Path,
    ) -> anyhow::Result<()> {
        for (part, dir, files) in [
            ("session", session, &manifest.session_files),
            ("spool", spool, &manifest.spool_files),
        ] {
            for name in files {
                self.storage
                    .put_file(&format!("{}{part}/{name}", self.prefix), &local(dir, name)?)
                    .await?;
            }
        }
        let written = tempfile::NamedTempFile::new_in(session.parent().unwrap_or(session))?;
        std::fs::write(written.path(), serde_json::to_vec(manifest)?)?;
        self.storage
            .put_file(&format!("{}{MANIFEST}", self.prefix), written.path())
            .await?;
        Ok(())
    }
}

/// `work/<job>/spool/<key>/`: the job's own prefix of the work store (its lane declares
/// `work/<job>/`), one folder a run identity.
fn prefix(job: &str, key: &str) -> anyhow::Result<String> {
    let plain = |name: &str| {
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_')
    };
    ensure!(
        plain(job) && plain(key),
        "the job {job:?} or the spool key {key:?} is not a plain name"
    );
    Ok(format!("work/{job}/spool/{key}/"))
}

/// The path of the kept file `name` under `dir`: a relative path of plain parts.
fn local(dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    ensure!(
        !name.is_empty()
            && name.split('/').all(|part| {
                !part.is_empty() && part != "." && part != ".." && !part.contains('\\')
            }),
        "the kept file {name:?} is not a plain relative path"
    );
    Ok(name
        .split('/')
        .fold(dir.to_path_buf(), |path, part| path.join(part)))
}

/// Every file under `dir`, relative to it with `/` between parts, in order, and their bytes.
///
/// # Errors
/// A directory cannot be read or a name is not UTF-8.
pub fn files_under(dir: &Path) -> anyhow::Result<(Vec<String>, u64)> {
    let mut files = Vec::new();
    let mut bytes = 0;
    let mut pending = vec![dir.to_path_buf()];
    while let Some(next) = pending.pop() {
        for entry in std::fs::read_dir(&next)? {
            let entry = entry?;
            let kind = entry.file_type()?;
            if kind.is_dir() {
                pending.push(entry.path());
            } else if kind.is_file() {
                bytes += entry.metadata()?.len();
                let relative = entry.path();
                let relative = relative.strip_prefix(dir)?;
                files.push(
                    relative
                        .components()
                        .map(|part| {
                            part.as_os_str()
                                .to_str()
                                .map(str::to_owned)
                                .context("a spool file name is not UTF-8")
                        })
                        .collect::<anyhow::Result<Vec<_>>>()?
                        .join("/"),
                );
            }
        }
    }
    files.sort();
    Ok((files, bytes))
}

/// What [`export_session`] kept of the session beside its database.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Exported {
    /// The temporary tables, kept as copies in the database.
    pub temp_tables: Vec<String>,
    /// The temporary views' SQL, in the order they were made.
    pub temp_views: Vec<String>,
}

/// Exports the session's database into `dir` (`EXPORT DATABASE`).
///
/// Its temporary tables go as `kept_temp__<name>` copies in it. `None`, with nothing exported,
/// when the session holds a temporary macro.
///
/// # Errors
/// A name is not plain or `DuckDB` refuses a statement.
pub fn export_session(connection: &Connection, dir: &Path) -> anyhow::Result<Option<Exported>> {
    let temp_macros: i64 = connection.query_row(
        "SELECT count(*) FROM duckdb_functions() WHERE database_name = 'temp' AND NOT internal \
         AND function_type IN ('macro', 'table_macro')",
        [],
        |row| row.get(0),
    )?;
    if temp_macros > 0 {
        return Ok(None);
    }
    let names = |sql: &str| -> anyhow::Result<Vec<String>> {
        Ok(connection
            .prepare(sql)?
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?)
    };
    let temp_tables = names(
        "SELECT table_name FROM duckdb_tables() WHERE database_name = 'temp' ORDER BY table_name",
    )?;
    let temp_views = names(
        "SELECT sql FROM duckdb_views() WHERE database_name = 'temp' AND NOT internal ORDER BY view_oid",
    )?;
    for name in &temp_tables {
        ensure!(
            !name.contains('"'),
            "the temporary table {name:?} is not a plain name"
        );
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE \"{KEPT_TEMP_PREFIX}{name}\" AS FROM temp.main.\"{name}\";"
        ))?;
    }
    let exported = connection.execute_batch(&format!(
        "EXPORT DATABASE '{}' (FORMAT parquet, COMPRESSION zstd);",
        sql_dir(dir)?
    ));
    for name in &temp_tables {
        connection.execute_batch(&format!("DROP TABLE \"{KEPT_TEMP_PREFIX}{name}\";"))?;
    }
    exported.context("DuckDB did not export the session")?;
    Ok(Some(Exported {
        temp_tables,
        temp_views,
    }))
}

/// Imports the database [`export_session`] left in `dir` into a new session, then makes its
/// temporary tables and views again.
///
/// # Errors
/// `DuckDB` refuses a statement: the session may hold part of the import and is not to be used.
pub fn import_session(
    connection: &Connection,
    dir: &Path,
    manifest: &Manifest,
) -> anyhow::Result<()> {
    connection
        .execute_batch(&format!("IMPORT DATABASE '{}';", sql_dir(dir)?))
        .context("DuckDB did not import the kept session")?;
    for name in &manifest.temp_tables {
        ensure!(
            !name.contains('"'),
            "the temporary table {name:?} is not a plain name"
        );
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP TABLE \"{name}\" AS FROM \"{KEPT_TEMP_PREFIX}{name}\"; \
             DROP TABLE \"{KEPT_TEMP_PREFIX}{name}\";"
        ))?;
    }
    for view in &manifest.temp_views {
        connection.execute_batch(view)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_comes_back_whole_from_its_export() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let first = Connection::open(dir.path().join("first.duckdb"))?;
        first.execute_batch(
            "CREATE TABLE kept AS SELECT range AS x FROM range(5); \
             CREATE MACRO plus(v, w := 3) AS v + w; \
             CREATE VIEW seen AS SELECT plus(x) AS y FROM kept; \
             CREATE TEMP TABLE renumbering AS SELECT '1111010100' AS src, '1111010200' AS dst; \
             CREATE TEMP VIEW renamed AS SELECT dst FROM renumbering;",
        )?;
        let export = dir.path().join("export");
        let exported = export_session(&first, &export)?.context("no temporary macro: kept")?;
        assert_eq!(exported.temp_tables, ["renumbering"]);
        // The copies made for the export are gone from the session that made them.
        let left: i64 = first.query_row(
            "SELECT count(*) FROM duckdb_tables() WHERE table_name LIKE 'kept_temp__%'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(left, 0);
        let (files, bytes) = files_under(&export)?;
        assert!(files.contains(&"schema.sql".to_owned()) && bytes > 0);
        let manifest = Manifest {
            format: FORMAT,
            temp_tables: exported.temp_tables,
            temp_views: exported.temp_views,
            session_files: files,
            ..Manifest::default()
        };
        let second = Connection::open(dir.path().join("second.duckdb"))?;
        import_session(&second, &export, &manifest)?;
        let (sum, default, renamed): (i64, i64, String) = second.query_row(
            "SELECT (SELECT sum(y) FROM seen), plus(1), (SELECT dst FROM renamed)",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )?;
        assert_eq!((sum, default, renamed.as_str()), (25, 4, "1111010200"));
        let temporary: bool = second.query_row(
            "SELECT temporary FROM duckdb_tables() WHERE table_name = 'renumbering'",
            [],
            |row| row.get(0),
        )?;
        assert!(temporary, "a temporary table comes back temporary");
        Ok(())
    }

    #[test]
    fn a_session_with_a_temporary_macro_is_not_kept() -> anyhow::Result<()> {
        let dir = tempfile::tempdir()?;
        let session = Connection::open(dir.path().join("stage.duckdb"))?;
        session.execute_batch("CREATE TEMP MACRO twice(v) AS v * 2;")?;
        assert!(export_session(&session, &dir.path().join("export"))?.is_none());
        Ok(())
    }

    #[test]
    fn a_kept_file_name_is_a_plain_relative_path() {
        let dir = Path::new("spool");
        assert!(local(dir, "served/sido=11/data_0.parquet").is_ok());
        for name in ["", "../x", "a//b", "a/./b", "a\\b"] {
            assert!(local(dir, name).is_err(), "{name:?}");
        }
        assert_eq!(
            prefix("build-parcel-real-transaction-versions", "gold-parcel_real_transaction-ab12").ok(),
            Some("work/build-parcel-real-transaction-versions/spool/gold-parcel_real_transaction-ab12/".to_owned())
        );
        assert!(prefix("job/../x", "k").is_err());
    }
}
