//! The small datasets of the customers' edition (`foundation_serving_files`): each is told by a lane's engine, whole,
//! once one of the tables it is read from moved.

use std::{collections::BTreeMap, path::Path};

use anyhow::{ensure, Context as _};
use chrono::Utc;
use flate2::{write::GzEncoder, Compression};
use foundation_publisher_core::serving_store::ServingStore;
use foundation_publisher_silver::duckdb::Connection;
use foundation_serving_files::{
    shape::{Built, Section},
    write::{Cut, Held, Part, Store, Writer},
};
use serde::Serialize;
use serde_json::{json, Value};
use tempfile::TempDir;

/// What the queries of a lane call the `DuckDB` file it wrote ([`Behind::spool_of`]).
pub(crate) const FILE: &str = "lane_file";

/// How the rows lie of a table that is read whole.
pub(crate) const WHOLE: Cut = Cut {
    group: 0,
    rows_a_block: 4_096,
};

/// One such dataset.
pub(crate) struct Table<'a> {
    /// Its name.
    pub(crate) dataset: &'static str,
    /// The edition it is of: the one in service, or of what holds a parcel's number the registry's.
    pub(crate) edition: &'a str,
    /// The tables it is read from.
    pub(crate) of: Vec<&'a str>,
    /// The official sources its answers are said to be from, and the query of the day or the month whose state each tells,
    /// which is none while it is not read; no source of what only helps to answer.
    pub(crate) from: Vec<(&'static str, String)>,
    /// What it is made of.
    pub(crate) says: Says,
}

/// What a lane's engine tells of a dataset.
pub(crate) enum Says {
    /// The rows of a query, in their order: the `key`, then what the service reads; and how they are cut into files.
    Rows(Cut, String),
    /// Finished answers, which the service hands on as they are: this leaves each in the folder it is given, called by its
    /// key.
    Answers(fn(&Connection, &Path) -> anyhow::Result<()>),
}

/// The tables an edition has of other snapshots or of other code than a run reads, or has not at all.
pub(crate) struct Behind<'a>(Vec<(Table<'a>, Held, Built)>);

/// What is told of them, on the disk as long as this is.
pub(crate) struct Spooled {
    given: Vec<Given>,
    _files: TempDir,
}

struct Given {
    held: Held,
    section: Section,
    /// How its rows are cut; none of finished answers.
    cut: Option<Cut>,
    part: Part,
    /// How many rows, or answers.
    rows: u64,
}

/// What a run writes the editions by.
///
/// # Errors
/// A setting is missing, or the store does not answer.
pub(crate) async fn writer() -> anyhow::Result<Writer<ServingStore>> {
    let run = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    Ok(Writer::new(ServingStore::from_env().await?, run))
}

impl<'a> Behind<'a> {
    /// Those of `tables`, for a run of the code `version` that reads each table at its head.
    ///
    /// # Errors
    /// The store does not answer, or `heads` names no head of a table one of them is read from.
    pub(crate) async fn of<S: Store>(
        writer: &Writer<S>,
        tables: Vec<Table<'a>>,
        heads: &BTreeMap<String, i64>,
        version: &str,
    ) -> anyhow::Result<Self> {
        let mut behind = Vec::new();
        for table in tables {
            let head = |name: &&str| {
                let head = heads.get(*name);
                let head = head.with_context(|| format!("{name} is not pinned"))?;
                Ok(((*name).to_owned(), *head))
            };
            let built = Built {
                tables: table.of.iter().map(head).collect::<anyhow::Result<_>>()?,
                version: version.to_owned(),
                ..Built::default()
            };
            let held = writer.held(table.edition, table.dataset).await?;
            let is_so = held
                .every_built(table.dataset)
                .any(|(_, there)| there.tables == built.tables && there.version == built.version);
            if !is_so {
                behind.push((table, held, built));
            }
        }
        Ok(Self(behind))
    }

    /// Whether the editions have every one of them as it is.
    pub(crate) const fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether any of `datasets` is among them.
    pub(crate) fn has(&self, datasets: &[&str]) -> bool {
        let mut behind = self.0.iter();
        behind.any(|(table, ..)| datasets.contains(&table.dataset))
    }

    /// Leaves `dataset` as its edition has it, or has it not: nothing can be told of it yet.
    pub(crate) fn leave(&mut self, dataset: &str) {
        self.0.retain(|(table, ..)| table.dataset != dataset);
    }

    /// Leaves what is told of each on the disk, under `work`.
    ///
    /// # Errors
    /// The engine fails, or nothing is told of one: who reads it would take that for there being none of its kind.
    pub(crate) fn spool(self, connection: &Connection, work: &Path) -> anyhow::Result<Spooled> {
        let files = tempfile::tempdir_in(work)?;
        let spooled = self.0.into_iter().map(|(table, held, mut built)| {
            let dataset = table.dataset;
            let (at, writing) = (files.path().join(dataset), || format!("writing {dataset}"));
            let (cut, rows) = match table.says {
                Says::Rows(cut, query) => {
                    let rows = rows_into(connection, &query, &at).with_context(writing)?;
                    (Some(cut), rows)
                }
                Says::Answers(write) => {
                    std::fs::create_dir(&at)?;
                    write(connection, &at).with_context(writing)?;
                    (None, u64::try_from(std::fs::read_dir(&at)?.count())?)
                }
            };
            ensure!(rows > 0, "{dataset} has no row");
            let mut section = Section::default();
            for (source, day) in table.from {
                let day = connection.query_row(&day, [], |row| row.get::<_, Option<String>>(0));
                let day = day.with_context(writing)?;
                built.as_of.extend(day.map(|day| (source.to_owned(), day)));
                section.sources.push(source.to_owned());
            }
            let part = Part {
                section: dataset.to_owned(),
                whole: true,
                rows: at,
                built,
                least: 0,
            };
            Ok(Given {
                held,
                section,
                cut,
                part,
                rows,
            })
        });
        let given = spooled.collect::<anyhow::Result<_>>()?;
        Ok(Spooled {
            given,
            _files: files,
        })
    }

    /// [`Self::spool`] of what is told of the `DuckDB` file `path` a lane wrote, which the queries call [`FILE`].
    ///
    /// # Errors
    /// As there.
    pub(crate) fn spool_of(
        self,
        connection: &Connection,
        path: &Path,
        work: &Path,
    ) -> anyhow::Result<Spooled> {
        let path = path.to_string_lossy().replace('\'', "''");
        connection.execute_batch(&format!("ATTACH '{path}' AS {FILE} (READ_ONLY);"))?;
        let spooled = self.spool(connection, work)?;
        connection.execute_batch(&format!("DETACH {FILE};"))?;
        Ok(spooled)
    }
}

/// Leaves in `folder` the finished answer `key`, gzipped as it is handed on.
pub(crate) fn finish(folder: &Path, key: &str, answer: &impl Serialize) -> anyhow::Result<()> {
    let file = std::fs::File::create(folder.join(key))?;
    let mut file = GzEncoder::new(file, Compression::best());
    serde_json::to_writer(&mut file, answer)?;
    file.finish()?;
    Ok(())
}

/// Writes the rows of `query` to the file `at`, and says how many they are.
fn rows_into(connection: &Connection, query: &str, at: &Path) -> anyhow::Result<u64> {
    let file = at.to_string_lossy().replace('\'', "''");
    connection.execute_batch(&format!(
        "COPY ({query}) TO '{file}' (FORMAT parquet, COMPRESSION zstd, ROW_GROUP_SIZE 10240);"
    ))?;
    let count = format!("SELECT count(*)::UBIGINT FROM read_parquet('{file}')");
    Ok(connection.query_row(&count, [], |row| row.get(0))?)
}

impl Spooled {
    /// Puts each in the place of what its edition has, and says what that came to.
    ///
    /// # Errors
    /// The store fails, or another run gave one meanwhile. Those before it are put.
    pub(crate) async fn put<S: Store>(self, writer: &Writer<S>) -> anyhow::Result<Value> {
        let mut said = BTreeMap::new();
        for given in self.given {
            let Given {
                held,
                section,
                part,
                ..
            } = given;
            let dataset = part.section.clone();
            let written = match given.cut {
                Some(cut) => writer.rows(&held, "", cut, &section, part).await?,
                None => writer.files(&held, "", &section, part).await?,
            };
            said.insert(
                dataset,
                json!({"rows": given.rows, "files": written.files, "bytes": written.bytes}),
            );
        }
        Ok(json!(said))
    }
}

#[cfg(test)]
pub(crate) mod tests;
