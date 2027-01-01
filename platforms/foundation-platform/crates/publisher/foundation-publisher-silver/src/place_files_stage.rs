//! Where the data API finds the lands of a release: the section `place` of their documents, by the 시도 each was born in,
//! and the two ways to one, by any number it has had and by an id it no longer goes by.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{ensure, Context};
use duckdb::Connection;
use foundation_shared_kernel::pnu::sido_range;
use lakehouse_domain::{
    GOLD_PARCEL_MARKER, PLACE_ID_BRIDGE_UNKNOWN_START, REFERENCE_LEGAL_DONG_CODE_SNAPSHOT,
};

use crate::{
    dataset_stage::ROWS_A_GROUP,
    duckdb_parquet_stage::in_any_order,
    input_source::Source,
    kind_versions_stage::{contract, fill, is_plain, spool_by, spool_sidos, sql_dir},
    parcel_registry_stage::sql_step,
    place_door::{parts_of, spooled},
    place_id_join::{
        born_in_sql, current_lines_sql, newest_line_sql, BRIDGE_SOURCE, PLACES_SOURCE,
    },
};

/// The version of the rows this module shapes: raise it in the change that changes a row here.
pub const CODE_VERSION: &str = "1";

/// The marker point of each land.
const MARKER_SOURCE: lakehouse_domain::TableName = GOLD_PARCEL_MARKER.table_name;

/// The tables the files are made of: what a run writes down as read.
pub const SOURCES: [lakehouse_domain::TableName; 3] = [PLACES_SOURCE, BRIDGE_SOURCE, MARKER_SOURCE];

/// The names of the 동, those no longer in force among them.
pub const NAMES_SOURCE: lakehouse_domain::TableName = REFERENCE_LEGAL_DONG_CODE_SNAPSHOT.table_name;

const STEP_SQL: &str = include_str!("place_files_stage/step.sql");

/// The first digits of an id: the lands of a region are put together, and their ids written, by one at a time.
const DIGITS: [&str; 16] = [
    "0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "b", "c", "d", "e", "f",
];

/// The spools of what the regions say, by the 시도 a land was born in and by the first two digits of a number.
const PLACES: &str = "places";
const NUMBERS: &str = "numbers";
/// The ids of the lands, a directory for each first digit.
const IDS: &str = "ids";

/// What the documents of the edition say already.
#[derive(Clone, Debug, Default)]
pub struct Said {
    /// The 시도 whose documents say where their lands are, which are among the regions read.
    pub sidos: BTreeSet<String>,
    /// Up to which version of each of [`SOURCES`] they do.
    pub versions: BTreeMap<String, i64>,
    /// The first two digits of the numbers that are listed.
    pub numbers: BTreeSet<String>,
}

/// The files of one run, each sorted by its `key`.
#[derive(Debug, Default)]
pub struct PlaceFiles {
    /// The section `place`, by the 시도 its lands were born in.
    pub places: BTreeMap<String, Places>,
    /// Every number a land has had, by its first two digits.
    pub numbers: BTreeMap<String, Rows>,
    /// Every land by its id, by the id's first digit.
    pub ids: BTreeMap<String, Rows>,
    /// The lands no day of is known, which lie nowhere.
    pub unborn: u64,
}

/// The lands of one 시도.
#[derive(Debug, Default)]
pub struct Places {
    /// `key`, `value`, `other_source`: a land without a value has no document any more, or has it elsewhere.
    pub path: PathBuf,
    /// The rows with a value.
    pub given: u64,
    /// The rows without one.
    pub gone: u64,
    /// The lands of the 시도 that stand today, those not given among them.
    pub standing: u64,
    /// The standing lands given without a point.
    pub unplaced: u64,
}

/// Some rows in one file.
#[derive(Debug, Default)]
pub struct Rows {
    /// The file.
    pub path: PathBuf,
    /// How many.
    pub count: u64,
}

/// Writes under `dir`, an empty directory, the files of the lands the registry keeps under `regions`.
///
/// # Errors
/// Returns an error when `source` does not pin a table, a land was merged into one that is not among those read, or
/// `DuckDB` fails.
pub fn write(
    connection: &Connection,
    source: &Source<'_>,
    regions: &[String],
    said: &Said,
    dir: &Path,
) -> anyhow::Result<PlaceFiles> {
    let run = Run {
        connection,
        source,
        dir,
        dir_text: sql_dir(dir)?,
        born_in: born_in_sql()?,
    };
    run.read(regions, said)?;
    run.follow_merged()?;
    let mut files = PlaceFiles::default();
    let newest = newest_line_sql("pnu");
    let mut starts = spool_sidos(dir, NUMBERS)?;
    starts.extend(said.numbers.iter().cloned());
    for start in starts {
        let numbers = run.spool(NUMBERS, &start);
        let values = [("numbers", numbers.as_str()), ("newest", newest.as_str())];
        let rows = run.rows("write numbers", &values, &format!("number-{start}"))?;
        run.forget(NUMBERS, &format!("sido={start}"))?;
        files.numbers.insert(start, rows);
    }
    for digit in DIGITS {
        let ids = format!("read_parquet('{}/{IDS}/{digit}/*.parquet')", run.dir_text);
        let rows = run.rows("write ids", &[("ids", &ids)], &format!("id-{digit}"))?;
        run.forget(IDS, digit)?;
        files.ids.insert(digit.to_owned(), rows);
    }
    let mut standing = run.standing()?;
    files.unborn = standing.remove(&None).map_or(0, |(_, lands)| lands);
    let mut sidos = spool_sidos(dir, PLACES)?;
    sidos.extend(regions.iter().cloned());
    for sido in sidos {
        let (standing, _) = standing.remove(&Some(sido.clone())).unwrap_or_default();
        let places = run.places(&sido, standing)?;
        files.places.insert(sido, places);
    }
    Ok(files)
}

/// One writing of the files.
struct Run<'a> {
    connection: &'a Connection,
    source: &'a Source<'a>,
    dir: &'a Path,
    dir_text: String,
    born_in: String,
}

impl Run<'_> {
    fn step(&self, name: &str, values: &[(&str, &str)]) -> anyhow::Result<()> {
        self.connection
            .execute_batch(&fill(sql_step(STEP_SQL, name)?, values))
            .with_context(|| format!("the step {name} of the lands' files"))
    }

    /// Leaves what the lands of `regions` say in the spools, those of the `said` 시도 only where something was written since.
    fn read(&self, regions: &[String], said: &Said) -> anyhow::Result<()> {
        self.connection.execute_batch(
            "CREATE OR REPLACE TEMP TABLE changed (place_id VARCHAR, anew BOOLEAN); \
             CREATE OR REPLACE TEMP TABLE born_before (place_id VARCHAR, born_in VARCHAR); \
             CREATE OR REPLACE TEMP TABLE counted (sido VARCHAR, standing UBIGINT, lands UBIGINT); \
             CREATE OR REPLACE TEMP TABLE merged (place_id VARCHAR, redirect_to VARCHAR);",
        )?;
        let scopes = format!("scope IN ({})", quoted(regions)?);
        let sidos = quoted(&said.sidos)?;
        if !said.sidos.is_empty() {
            self.changed(&scopes, &sidos, &said.versions)?;
        }
        for region in regions {
            let within = format!("unit = 'parcel' AND scope = '{region}'");
            let current = |table, columns: &[&str]| {
                current_lines_sql(self.connection, self.source, table, columns, &within)
            };
            let lands = [
                "place_id",
                "status",
                "current_code",
                "redirect_to",
                "now_at",
            ];
            let lines = ["place_id", "code", "valid_from", "valid_to"];
            self.step(
                "region",
                &[
                    ("lands", &current(PLACES_SOURCE, &lands)?),
                    ("lines", &current(BRIDGE_SOURCE, &lines)?),
                ],
            )?;
            for digit in DIGITS {
                self.told(region, digit, &sidos)?;
            }
        }
        self.connection
            .execute_batch("DROP TABLE lands; DROP TABLE lines; DROP TABLE told;")?;
        Ok(())
    }

    /// Leaves the lands of which something was written after the `versions` of the documents of `sidos`.
    fn changed(
        &self,
        scopes: &str,
        sidos: &str,
        versions: &BTreeMap<String, i64>,
    ) -> anyhow::Result<()> {
        let said = |table: lakehouse_domain::TableName| -> anyhow::Result<String> {
            let version = versions
                .get(table.as_str())
                .with_context(|| format!("the documents name no version of {table}"))?;
            Ok(version.to_string())
        };
        let bridge = self.source.of(BRIDGE_SOURCE.as_str())?;
        let lines_said = contract(BRIDGE_SOURCE.as_str())?
            .rows_as_of_sql(
                &format!(
                    "(SELECT * FROM {bridge} WHERE unit = 'parcel' AND {scopes} \
                      AND place_id IN (SELECT place_id FROM changed WHERE anew))"
                ),
                &["place_id", "code", "valid_from"],
                &said(BRIDGE_SOURCE)?,
            )
            .context("the bridge keeps no versions")?;
        self.step(
            "changed",
            &[
                ("registry_all", &self.source.of(PLACES_SOURCE.as_str())?),
                ("bridge_all", &bridge),
                ("marker_all", &self.source.of(MARKER_SOURCE.as_str())?),
                ("regions", scopes),
                ("registry_said", &said(PLACES_SOURCE)?),
                ("bridge_said", &said(BRIDGE_SOURCE)?),
                ("marker_said", &said(MARKER_SOURCE)?),
                ("lines_said", &lines_said),
                ("born_in", &self.born_in),
                ("said", sidos),
            ],
        )
    }

    /// Spools the lands of `region` whose id begins with `digit`.
    fn told(&self, region: &str, digit: &str, sidos: &str) -> anyhow::Result<()> {
        self.step(
            "told",
            &[
                ("digit", digit),
                ("born_in", &self.born_in),
                ("unknown", PLACE_ID_BRIDGE_UNKNOWN_START),
            ],
        )?;
        let ids = self.dir.join(IDS).join(digit);
        std::fs::create_dir_all(&ids)
            .with_context(|| format!("cannot create {}", ids.display()))?;
        let file = format!("{region}_{digit}");
        in_any_order(self.connection, || {
            for (name, column) in [(PLACES, "key"), (NUMBERS, "pnu")] {
                let query = fill(
                    sql_step(STEP_SQL, name)?,
                    &[("digit", digit), ("said", sidos)],
                );
                spool_by(self.connection, &query, column, &self.dir_text, name, &file)?;
            }
            Ok(self.connection.execute_batch(&format!(
                "COPY (SELECT place_id, born_in FROM told WHERE born_in IS NOT NULL) \
                 TO '{}/{IDS}/{digit}/{file}.parquet' (FORMAT parquet, COMPRESSION zstd);",
                self.dir_text
            ))?)
        })
    }

    /// Leaves the land each merged one went into.
    fn follow_merged(&self) -> anyhow::Result<()> {
        self.step("targets", &[("numbers", &spooled(&self.dir_text, NUMBERS))])?;
        let lost: u64 = self.connection.query_row(
            "SELECT count(*)::UBIGINT FROM targets WHERE place_id IS NULL",
            [],
            |row| row.get(0),
        )?;
        ensure!(
            lost == 0,
            "{lost} lands were merged into one that is not among those read, or that was merged itself"
        );
        Ok(())
    }

    /// The rows of the part `of` of the spool `name`: none, of the same columns, where it has no such part.
    fn spool(&self, name: &str, of: &str) -> String {
        let of = BTreeSet::from([of.to_owned()]);
        parts_of(self.dir, &self.dir_text, name, &of)
            .unwrap_or_else(|| format!("(SELECT * FROM {} LIMIT 0)", spooled(&self.dir_text, name)))
    }

    /// Writes the rows of the query `step` by their key.
    fn rows(&self, step: &str, values: &[(&str, &str)], name: &str) -> anyhow::Result<Rows> {
        let query = fill(sql_step(STEP_SQL, step)?, values);
        let file = format!("{}/{name}.parquet", self.dir_text);
        self.connection
            .execute_batch(&format!(
                "COPY (SELECT * FROM ({query}) ORDER BY key) TO '{file}' \
                 (FORMAT parquet, COMPRESSION zstd, ROW_GROUP_SIZE {ROWS_A_GROUP});"
            ))
            .with_context(|| format!("writing the lands' file {name}"))?;
        let count = self.connection.query_row(
            &format!("SELECT count(*)::UBIGINT FROM read_parquet('{file}')"),
            [],
            |row| row.get(0),
        )?;
        Ok(Rows {
            path: PathBuf::from(file),
            count,
        })
    }

    /// Removes a part of a spool, if there is one, once its file is written, so the disk holds a nation once. The last
    /// one stays: a part without a row takes its columns from those that are there.
    fn forget(&self, name: &str, part: &str) -> anyhow::Result<()> {
        let spool = self.dir.join(name);
        let part = spool.join(part);
        let parts = std::fs::read_dir(&spool)
            .with_context(|| format!("cannot read {}", spool.display()))?
            .count();
        if parts == 1 || !part.is_dir() {
            return Ok(());
        }
        std::fs::remove_dir_all(&part).with_context(|| format!("cannot remove {}", part.display()))
    }

    /// The lands that stand and all those read, by the 시도 they were born in.
    fn standing(&self) -> anyhow::Result<BTreeMap<Option<String>, (u64, u64)>> {
        Ok(self
            .connection
            .prepare(
                "SELECT sido, sum(standing)::UBIGINT, sum(lands)::UBIGINT FROM counted GROUP BY 1",
            )?
            .query_map([], |row| Ok((row.get(0)?, (row.get(1)?, row.get(2)?))))?
            .collect::<Result<_, _>>()?)
    }

    /// Writes where the lands born in `sido` are, `standing` of which stand.
    fn places(&self, sido: &str, standing: u64) -> anyhow::Result<Places> {
        let born_here =
            sido_range("place_unit", sido).with_context(|| format!("{sido:?} is no 시도"))?;
        let markers = current_lines_sql(
            self.connection,
            self.source,
            MARKER_SOURCE,
            &["place_id", "marker_lon", "marker_lat"],
            &born_here,
        )?;
        self.step("points", &[("markers", &markers)])?;
        let spool = self.spool(PLACES, sido);
        let rows = self.rows(
            "write places",
            &[("places", &spool), ("sido", sido)],
            &format!("place-{sido}"),
        )?;
        self.forget(PLACES, &format!("sido={sido}"))?;
        let (given, unplaced) = self.connection.query_row(
            &format!(
                "SELECT count(value)::UBIGINT, count(*) FILTER (json_extract_string(value, '$.status') = 'standing' \
                   AND json_extract_string(value, '$.lon') IS NULL)::UBIGINT FROM read_parquet('{}')",
                sql_dir(&rows.path)?
            ),
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        Ok(Places {
            gone: rows.count - given,
            path: rows.path,
            given,
            standing,
            unplaced,
        })
    }
}

/// `texts` as a list of SQL, which has no empty one.
fn quoted<'a>(texts: impl IntoIterator<Item = &'a String>) -> anyhow::Result<String> {
    let texts = texts
        .into_iter()
        .map(|text| {
            ensure!(is_plain(text), "{text:?} is no region");
            Ok(format!("'{text}'"))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(if texts.is_empty() {
        "''".to_owned()
    } else {
        texts.join(", ")
    })
}

/// How many numbers tie the lands the registry keeps under `regions` to those it keeps elsewhere.
///
/// Such a number was given on a known day in another 시도 to a land of theirs, or in one of theirs to another's land.
/// Without any, the lands born there are those kept there, and a run may read them alone.
///
/// # Errors
/// Returns an error when `source` does not pin a table, a region is no plain name or `DuckDB` fails.
pub fn tied(
    connection: &Connection,
    source: &Source<'_>,
    regions: &[String],
) -> anyhow::Result<u64> {
    let regions = quoted(regions)?;
    let across = current_lines_sql(
        connection,
        source,
        BRIDGE_SOURCE,
        &["code"],
        &format!(
            "unit = 'parcel' AND valid_from <> '{PLACE_ID_BRIDGE_UNKNOWN_START}' \
             AND (scope IN ({regions})) <> (substr(code, 1, 2) IN ({regions}))"
        ),
    )?;
    Ok(connection.query_row(
        &format!("SELECT count(*)::UBIGINT FROM ({across})"),
        [],
        |row| row.get(0),
    )?)
}

/// How many lands stand in each 시도, by the first two digits of the numbers they go by today.
///
/// # Errors
/// Returns an error when `source` does not pin the registry or `DuckDB` fails.
pub fn standing(
    connection: &Connection,
    source: &Source<'_>,
) -> anyhow::Result<BTreeMap<String, u64>> {
    counted(connection, &standing_sql(connection, source, 2)?)
}

/// How many lands stand under each `code` of so many `digits`, by the numbers they go by today.
fn standing_sql(
    connection: &Connection,
    source: &Source<'_>,
    digits: u8,
) -> anyhow::Result<String> {
    let lands = current_lines_sql(
        connection,
        source,
        PLACES_SOURCE,
        &["status", "current_code"],
        "unit = 'parcel'",
    )?;
    Ok(format!(
        "SELECT substr(current_code, 1, {digits}) AS code, count(*)::UBIGINT AS lands FROM ({lands}) \
         WHERE status = 'current' AND current_code IS NOT NULL GROUP BY code"
    ))
}

/// What `query` counts under each code.
fn counted(connection: &Connection, query: &str) -> anyhow::Result<BTreeMap<String, u64>> {
    let mut statement = connection.prepare(query)?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// How many standing lands are shown in a 동 no name is known of, by its code.
///
/// # Errors
/// Returns an error when `source` does not pin a table or `DuckDB` fails.
pub fn nameless(
    connection: &Connection,
    source: &Source<'_>,
) -> anyhow::Result<BTreeMap<String, u64>> {
    let lands = standing_sql(connection, source, 10)?;
    let names = REFERENCE_LEGAL_DONG_CODE_SNAPSHOT
        .newest_edition_sql(
            &source.of(NAMES_SOURCE.as_str())?,
            &["region_cd", "full_name"],
            "TRUE",
        )
        .context("the names of the 동 come in no editions")?;
    let unnamed = format!(
        "SELECT code, lands FROM ({lands}) \
         ANTI JOIN (SELECT region_cd AS code FROM ({names}) WHERE trim(full_name) <> '') USING (code)"
    );
    counted(connection, &unnamed)
}

#[cfg(test)]
mod tests;
