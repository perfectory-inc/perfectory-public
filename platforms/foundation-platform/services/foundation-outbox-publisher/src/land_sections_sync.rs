//! What the documents of the lands say (`sync-land-sections`): each section from the current rows of the tables its folder
//! reads, with no table of its own in between.
//!
//! A run is asked for some sections and some 시도, and brings them up to the tables as they are. Where the lands are it
//! reads once for all of them. What a section of a 시도 was built from stands in the list of its files, and by that alone a
//! run knows what it lacks: nothing; the day its sources are as of; the lands whose rows differ between then and now; or
//! all of it, when other code made it or a table no longer holds what it was read from.
//!
//! A section whose rows are refused stays as it was, with the day it was of, and the others go on without it. The run says
//! so, and the next one finds it lacking as before.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    time::Instant,
};

use anyhow::{ensure, Context as _};
use chrono::Utc;
use foundation_publisher_core::{
    code_change, lakehouse_catalog,
    lakehouse_data_commit::row_account::{AS_OF_PROPERTY, WHOLE},
    pipes,
    serving_store::{edition_of, ServingStore},
};
use foundation_publisher_silver::{
    dataset_folders,
    dataset_stage::{no_rows, DatasetStage, DocumentFile, SectionRows},
    duckdb::Connection,
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    input_source::{InputPins, Source},
    kind_versions_stage::{self as spools, KindVersionsStage as _},
    place_door::{self, shown_in},
    place_id_join::PLACES_SOURCE,
};
use foundation_serving_files::{
    datasets::PARCEL,
    shape::{Built, PLACE},
    write::{Held, Part, Store, TooFew, Writer, Written},
};
use foundation_shared_kernel::{pnu::sido_range, settings};
use lakehouse_domain::SILVER_PUBLIC_CLOSING;
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};
use tempfile::TempDir;

use crate::{
    gold_versions_commit::{self as versions, current_of},
    land_documents,
    public_closing_lane::last_sql,
    search_name_index_sync::scope_from,
    serving_inputs::{self, NotYet},
};

/// The sections to bring up, each with the version of what makes it: `energy=<version>,deals=<version>`.
const SECTIONS_ENV: &str = "FOUNDATION_PLATFORM_LAND_SECTIONS_SECTIONS";
/// The 시도 to bring them up in; every one where it is not given.
const PARTITIONS_ENV: &str = "FOUNDATION_PLATFORM_LAND_SECTIONS_PARTITIONS";

/// How many 시도 of what is built whole are made before they are put: until then their rows lie on the disk.
const AT_ONCE: usize = 5;

/// What each file of the documents holds of an edition.
type There = BTreeMap<DocumentFile, Held>;

/// A section a run is asked for.
struct Asked {
    name: &'static str,
    stage: &'static DatasetStage,
    /// The version of what makes it.
    version: String,
}

/// What a run reads.
struct Reading {
    /// The edition its files are of.
    edition: String,
    /// Each table at its snapshot, the current tables beside them.
    pins: InputPins,
    /// The day the rows of each table are as of, by the 시도 of their numbers or of them all.
    days: BTreeMap<String, BTreeMap<String, String>>,
    sections: Vec<Asked>,
    /// The 시도 it is asked for; none for every one.
    named: Vec<String>,
    /// The snapshots files were built from that their tables hold no more.
    lost: BTreeSet<(String, i64)>,
}

/// What a section of a 시도 lacks of what its tables say now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Lacks<'a> {
    /// The day they say it of, or the closing they say it after, alone.
    Day,
    /// The lands that changed since its files were built from these snapshots.
    Changes(&'a BTreeMap<String, i64>),
    /// All of it.
    Everything,
}

impl Lacks<'_> {
    const fn word(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Changes(_) => "changes",
            Self::Everything => "whole",
        }
    }
}

/// Where a run reads its tables.
trait Tables: Send {
    fn connection(&self) -> &Connection;
    /// The tables at `pins`.
    fn at<'a>(&self, pins: &'a InputPins) -> anyhow::Result<Source<'a>>;
}

struct Lakehouse(DuckDbParquetStage);

impl Tables for Lakehouse {
    fn connection(&self) -> &Connection {
        self.0.connection()
    }

    fn at<'a>(&self, pins: &'a InputPins) -> anyhow::Result<Source<'a>> {
        Ok(Source::Pinned {
            catalog: LAKEHOUSE_CATALOG,
            pins,
        })
    }
}

/// Brings the sections it is asked for up to their tables.
///
/// # Errors
/// A setting is missing or names no section; the lakehouse or the work store refuses. A section whose own rows are refused
/// is no error: the summary says it.
pub async fn run() -> anyhow::Result<()> {
    let sections = asked(&settings::required(SECTIONS_ENV)?)?;
    let named = scope_from(PARTITIONS_ENV, settings::one(PARTITIONS_ENV)?.as_deref())?;
    let catalog = lakehouse_catalog::catalog_from_env().await?;
    // The days are read before the snapshots: a section is never said to be of a newer day than its rows are.
    let days = days(&catalog, &sections).await?;
    let inputs = sections.iter().flat_map(|asked| asked.stage.inputs());
    let inputs: Vec<&str> = inputs.collect::<BTreeSet<_>>().into_iter().collect();
    let pins = match serving_inputs::pins(&catalog, &inputs).await? {
        Ok(pins) => pins,
        Err(not_yet) => {
            not_yet.say();
            return Ok(());
        }
    };
    let edition = edition_of(pins.of(PLACES_SOURCE.as_str())?);
    let run = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let writer = Writer::new(ServingStore::from_env().await?, run);
    let there = there(&writer, &edition).await?;
    let lost = lost(&catalog, &sections, &there, &pins).await?;
    let reading = Reading {
        edition,
        pins,
        days,
        sections,
        named,
        lost,
    };
    let reads = LakehouseRead::from_env()?;
    let duck = DuckDbParquetStage::open_reading_lakehouse(&std::env::temp_dir(), &reads)?;
    let brought = bring(&mut Lakehouse(duck), &writer, &there, &reading).await?;
    let (outcome, summary) = match brought {
        Ok(brought) => brought,
        Err(not_yet) => {
            not_yet.say();
            return Ok(());
        }
    };
    println!("land-sections {summary}");
    let rebuilt = code_change::rebuild()?.filter(|_| outcome == "unchanged");
    let summary = code_change::settled(summary, rebuilt.as_deref());
    pipes::outcome(outcome, Some(&summary));
    Ok(())
}

/// The sections `text` names ([`SECTIONS_ENV`]).
fn asked(text: &str) -> anyhow::Result<Vec<Asked>> {
    let folders: BTreeMap<_, _> = dataset_folders::sections(PARCEL)?.into_iter().collect();
    let mut sections = BTreeMap::new();
    for each in text.split(',') {
        let (name, version) = each
            .split_once('=')
            .with_context(|| format!("{SECTIONS_ENV}: {each:?} is no section with its version"))?;
        let (name, stage) = folders
            .get_key_value(name)
            .with_context(|| format!("{SECTIONS_ENV}: no section is called {name:?}"))?;
        let asked = Asked {
            name,
            stage,
            version: code_change::code_version(version)?,
        };
        ensure!(
            sections.insert(*name, asked).is_none(),
            "{SECTIONS_ENV} names {name} twice"
        );
    }
    Ok(sections.into_values().collect())
}

/// What each table that gives one of `sections` its day says it is as of.
async fn days(
    catalog: &IcebergRestCatalog,
    sections: &[Asked],
) -> anyhow::Result<BTreeMap<String, BTreeMap<String, String>>> {
    let sources = sections.iter().flat_map(Asked::sources);
    let tables: BTreeSet<&String> = sources.map(|(_, table)| table).collect();
    let mut days = BTreeMap::new();
    for table in tables {
        let named = lakehouse_catalog::contract_table(table)?;
        let said = catalog.load_properties_under(named, AS_OF_PROPERTY).await?;
        days.insert(table.clone(), said.unwrap_or_default());
    }
    Ok(days)
}

/// What every file of the documents holds of `edition`.
async fn there<S: Store>(writer: &Writer<S>, edition: &str) -> anyhow::Result<There> {
    let mut there = There::new();
    for file in DocumentFile::ALL {
        let held = writer.held(edition, land_documents::dataset(file)).await?;
        there.insert(file, held);
    }
    Ok(there)
}

/// Those of the snapshots the files of `sections` were built from that their tables hold no more.
async fn lost(
    catalog: &IcebergRestCatalog,
    sections: &[Asked],
    there: &There,
    pins: &InputPins,
) -> anyhow::Result<BTreeSet<(String, i64)>> {
    let (mut lost, mut seen) = (BTreeSet::new(), BTreeSet::new());
    for asked in sections {
        for (_, built) in there[&asked.file()].every_built(asked.name) {
            let moved = asked.moved(&built.tables, pins);
            if built.version == asked.version
                && !moved.is_empty()
                && seen.insert((&built.tables, moved.clone()))
            {
                lost.extend(versions::lost_pins(catalog, &built.tables, &moved).await?);
            }
        }
    }
    Ok(lost)
}

impl Asked {
    fn file(&self) -> DocumentFile {
        self.stage.section().file
    }

    /// Each source of its values with the table whose day is the source's.
    fn sources(&self) -> impl Iterator<Item = (&String, &String)> {
        let section = self.stage.section();
        section.sources.iter().chain(&section.other_sources)
    }

    fn reads(&self, table: &str) -> bool {
        self.stage.inputs().contains(&table)
    }

    /// The snapshots of `pins` it reads: of each of its tables, and of the current table one keeps.
    fn tables(&self, pins: &InputPins) -> BTreeMap<String, i64> {
        let inputs = self.stage.inputs().into_iter();
        inputs
            .flat_map(with_current)
            .filter_map(|table| {
                let at = *pins.0.get(&table)?;
                Some((table, at))
            })
            .collect()
    }

    /// Those of its tables that moved since they were `read`.
    fn moved(&self, read: &BTreeMap<String, i64>, pins: &InputPins) -> BTreeSet<String> {
        let heads = self.stage.inputs().into_iter().filter_map(|input| {
            let at = *pins.0.get(input)?;
            Some((input.to_owned(), at))
        });
        versions::moved(read, &heads.collect())
    }

    /// What it lacks where it was `built` so and would be `now`.
    fn lacks<'a>(
        &self,
        built: Option<&'a Built>,
        now: &Built,
        reading: &Reading,
    ) -> Option<Lacks<'a>> {
        let Some(built) = built.filter(|built| built.version == now.version) else {
            return Some(Lacks::Everything);
        };
        let moved = self.moved(&built.tables, &reading.pins);
        if moved.is_empty() {
            let said = (&built.as_of, built.closed_revision);
            return (said != (&now.as_of, now.closed_revision)).then_some(Lacks::Day);
        }
        let is_lost = |table: String| {
            let at = built.tables.get(&table).copied();
            at.is_some_and(|at| reading.lost.contains(&(table, at)))
        };
        Some(if moved.into_iter().any(is_lost) {
            Lacks::Everything
        } else {
            Lacks::Changes(&built.tables)
        })
    }
}

/// `table`, and the current table it keeps.
fn with_current(table: &str) -> impl Iterator<Item = String> {
    std::iter::once(table.to_owned()).chain(current_of(table))
}

/// The pins `now` has, but those of `moved` and of the current tables they keep, which are of `base`: a table nothing was
/// written to then has none.
fn before(base: &BTreeMap<String, i64>, moved: &BTreeSet<String>, now: &InputPins) -> InputPins {
    let mut pins = now.clone();
    for table in moved.iter().flat_map(|table| with_current(table)) {
        match base.get(&table) {
            Some(at) => pins.0.insert(table, *at),
            None => pins.0.remove(&table),
        };
    }
    pins
}

/// A run at its work.
struct Making<'a> {
    reading: &'a Reading,
    there: &'a There,
    /// Where the rows it reads lie.
    read: TempDir,
    /// Where the rows it makes of them lie.
    made: TempDir,
    /// The 시도 of the numbers that the lands born in each show.
    shown: BTreeMap<String, BTreeSet<String>>,
    /// The newest closing of all.
    closed: i64,
    /// The snapshots of the door that lies beside the run's own.
    beside: Option<Vec<Option<i64>>>,
    /// What is made and not put yet.
    parts: BTreeMap<(String, DocumentFile), Vec<Part>>,
    /// What became of each section, by the 시도.
    brought: BTreeMap<&'static str, BTreeMap<String, Value>>,
    /// What was refused, and why.
    refused: Vec<Value>,
    written: Written,
}

/// Brings every section a run is asked for up to what it reads: its outcome and what it says of it.
async fn bring<S: Store>(
    tables: &mut impl Tables,
    writer: &Writer<S>,
    there: &There,
    reading: &Reading,
) -> anyhow::Result<Result<(&'static str, Value), NotYet>> {
    let (mut making, born) = Making::open(tables, there, reading)?;
    let registry = PLACES_SOURCE.as_str();
    let release = reading.pins.of(registry)?;
    // A land without its place has no document to say anything in.
    let placed: BTreeSet<&str> = there[&DocumentFile::Slow]
        .every_built(PLACE)
        .filter(|(_, built)| built.tables.get(registry) == Some(&release))
        .map(|(sido, _)| sido)
        .collect();
    let is_asked =
        |sido: &str| reading.named.is_empty() || reading.named.iter().any(|named| named == sido);
    let waits = born
        .iter()
        .find(|sido| is_asked(sido) && !placed.contains(sido.as_str()));
    if let Some(sido) = waits {
        let why = format!("the files of where the lands of {sido} are in release {release}");
        return Ok(Err(NotYet::Waits(why)));
    }
    let sidos: Vec<String> = placed
        .into_iter()
        .filter(|sido| is_asked(sido))
        .map(str::to_owned)
        .collect();

    let (whole, changed): (Vec<_>, Vec<_>) = making
        .lacking(&sidos)
        .into_iter()
        .partition(|(_, lacks, _)| *lacks == Lacks::Everything);
    let outcome = if whole.is_empty() && changed.is_empty() {
        "unchanged"
    } else {
        "changed"
    };
    for (asked, lacks, of) in changed {
        making.make(tables, asked, lacks, &of)?;
    }
    for group in sidos.chunks(AT_ONCE) {
        for (asked, lacks, of) in &whole {
            let here = group.iter().filter(|sido| of.contains(*sido));
            let here: BTreeSet<String> = here.cloned().collect();
            if !here.is_empty() {
                making.make(tables, asked, *lacks, &here)?;
            }
        }
        for sido in group {
            making.put(writer, sido).await?;
        }
    }
    Ok(Ok((outcome, making.said(&sidos))))
}

impl<'a> Making<'a> {
    /// Reads where the lands are. Beside it, the 시도 they were born in.
    fn open(
        tables: &impl Tables,
        there: &'a There,
        reading: &'a Reading,
    ) -> anyhow::Result<(Self, BTreeSet<String>)> {
        let (connection, source) = (tables.connection(), tables.at(&reading.pins)?);
        let read = tempfile::tempdir()?;
        let door = spools::spool_door(connection, &source, "", read.path())?;
        let shown = shown_in(connection, read.path())?;
        let closings = SILVER_PUBLIC_CLOSING.table_name.as_str();
        let closed = if reading.sections.iter().any(|asked| asked.reads(closings)) {
            let last = last_sql(&source.of(closings)?);
            connection.query_row(&last, [], |row| row.get(0))?
        } else {
            0
        };
        let making = Self {
            reading,
            there,
            read,
            made: tempfile::tempdir()?,
            shown,
            closed,
            beside: None,
            parts: BTreeMap::new(),
            brought: BTreeMap::new(),
            refused: Vec::new(),
            written: Written::default(),
        };
        Ok((making, door.sidos))
    }

    /// What the rows of `asked` are built from in `sido`, as the tables are now.
    fn now(&self, asked: &Asked, sido: &str) -> Built {
        let as_of = asked.sources().filter_map(|(source, table)| {
            let day = self.day(table, sido)?;
            Some((source.clone(), day.clone()))
        });
        Built {
            as_of: as_of.collect(),
            tables: asked.tables(&self.reading.pins),
            version: asked.version.clone(),
            closed_revision: if asked.reads(SILVER_PUBLIC_CLOSING.table_name.as_str()) {
                self.closed
            } else {
                0
            },
            places: 0,
        }
    }

    /// The day `table` says of the lands born in `sido`: the oldest of the 시도 their numbers begin with, for it tells of
    /// each by itself; of the 시도 they had before, where it has none since; or its one day.
    fn day(&self, table: &str, sido: &str) -> Option<&'a String> {
        let days = self.reading.days.get(table)?;
        let shown = self.shown.get(sido).into_iter().flatten();
        let oldest = shown.filter_map(|now| days.get(now)).min();
        oldest
            .or_else(|| days.get(sido))
            .or_else(|| days.get(WHOLE))
    }

    /// What each section lacks, with those of `sidos` that lack the same of it.
    fn lacking(&self, sidos: &[String]) -> Vec<(&'a Asked, Lacks<'a>, BTreeSet<String>)> {
        let mut lacking = Vec::new();
        for asked in &self.reading.sections {
            let held = &self.there[&asked.file()];
            let mut of: BTreeMap<Lacks<'a>, BTreeSet<String>> = BTreeMap::new();
            for sido in sidos {
                let built = held.built(asked.name, sido);
                if let Some(lacks) = asked.lacks(built, &self.now(asked, sido), self.reading) {
                    of.entry(lacks).or_default().insert(sido.clone());
                }
            }
            lacking.extend(of.into_iter().map(|(lacks, sidos)| (asked, lacks, sidos)));
        }
        lacking
    }

    /// Makes the rows `asked` lacks in `sidos`, and leaves them to be put.
    fn make(
        &mut self,
        tables: &impl Tables,
        asked: &Asked,
        lacks: Lacks<'_>,
        sidos: &BTreeSet<String>,
    ) -> anyhow::Result<()> {
        let at = Instant::now();
        let connection = tables.connection();
        if lacks != Lacks::Day {
            self.spool(tables, asked, lacks, sidos)?;
        }
        let mut count = 0;
        for sido in sidos {
            let file = format!("{}-{sido}.parquet", asked.name);
            let file = self.made.path().join(file);
            let nothing = match lacks {
                Lacks::Day => true,
                Lacks::Changes(_) => !is_changed(connection, sido)?,
                Lacks::Everything => false,
            };
            let rows = if nothing {
                no_rows(connection, &file)?;
                SectionRows::default()
            } else {
                spools::load_region(asked.stage, connection, self.read.path(), "", sido)?;
                let whole = lacks == Lacks::Everything;
                match asked.stage.section_rows(connection, sido, whole, &file) {
                    Ok(rows) => rows,
                    Err(why) => {
                        self.refuse(asked.name, sido, &format!("{why:#}"));
                        continue;
                    }
                }
            };
            count += rows.rows;
            self.leave(asked, lacks, sido, file, &rows)?;
        }
        if lacks != Lacks::Day {
            spools::forget(asked.stage, connection, self.read.path())?;
        }
        println!(
            "land-sections {} of {sidos:?}: {}, {count} rows in {} s",
            asked.name,
            lacks.word(),
            at.elapsed().as_secs()
        );
        Ok(())
    }

    /// Reads the rows of `asked` for the lands born in `sidos`: as they are now and, where the lands that changed are all
    /// it lacks, as they were, with the names of those lands.
    fn spool(
        &mut self,
        tables: &impl Tables,
        asked: &Asked,
        lacks: Lacks<'_>,
        sidos: &BTreeSet<String>,
    ) -> anyhow::Result<()> {
        let (connection, dir) = (tables.connection(), self.read.path());
        let (stage, reading, born) = (asked.stage, self.reading, Some(sidos));
        let edition = reading.edition.as_str();
        let source = tables.at(&reading.pins)?;
        spools::spool_rows(stage, connection, &source, edition, born, "", dir)?;
        let Lacks::Changes(base) = lacks else {
            return Ok(());
        };
        let moved = asked.moved(base, &reading.pins);
        let pins = before(base, &moved, &reading.pins);
        let source = tables.at(&pins)?;
        let door: Vec<_> = place_door::TABLES
            .iter()
            .map(|table| pins.0.get(table.as_str()).copied())
            .collect();
        if self.beside.as_ref() != Some(&door) {
            spools::spool_base_door(connection, &source, dir, &moved)?;
            self.beside = Some(door);
        }
        let base = spools::spool_base_rows(stage, connection, &source, edition, born, dir, &moved)?;
        spools::targets_from_spools(stage, connection, dir, &base.compared)?;
        Ok(())
    }

    /// Leaves the `rows` made of a section in `file` to be put with the others of the 시도.
    fn leave(
        &mut self,
        asked: &Asked,
        lacks: Lacks<'_>,
        sido: &str,
        file: PathBuf,
        rows: &SectionRows,
    ) -> anyhow::Result<()> {
        let held = self.there[&asked.file()].built(asked.name, sido);
        let part = Part {
            section: asked.name.to_owned(),
            whole: lacks == Lacks::Everything,
            rows: file,
            built: self.now(asked, sido),
            least: versions::fewest(asked.name, held.map_or(0, |built| built.places))?,
        };
        let parts = self.parts.entry((sido.to_owned(), asked.file()));
        parts.or_default().push(part);
        let said = json!({"how": lacks.word(), "rows": rows.rows, "empty": rows.empty});
        let brought = self.brought.entry(asked.name).or_default();
        brought.insert(sido.to_owned(), said);
        Ok(())
    }

    /// Puts what is made of `sido` into its documents, a file of them at a time. A section that too few lands would have
    /// stays as it is.
    async fn put<S: Store>(&mut self, writer: &Writer<S>, sido: &str) -> anyhow::Result<()> {
        for (file, held) in self.there {
            let Some(mut parts) = self.parts.remove(&(sido.to_owned(), *file)) else {
                continue;
            };
            let made: Vec<PathBuf> = parts.iter().map(|part| part.rows.clone()).collect();
            let sections = land_documents::sections(*file)?;
            while !parts.is_empty() {
                let put = writer.documents(held, sido, &sections, parts.clone());
                match put.await {
                    Ok(written) => {
                        self.count(&parts, sido, &written);
                        break;
                    }
                    Err(why) => {
                        // Any other failure is given on as it is.
                        let few: TooFew = why.downcast()?;
                        parts.retain(|part| part.section != few.section);
                        self.refuse(&few.section, sido, &few.to_string());
                    }
                }
            }
            made.iter().try_for_each(std::fs::remove_file)?;
        }
        Ok(())
    }

    /// Counts what was `written` of the `parts` of a 시도.
    fn count(&mut self, parts: &[Part], sido: &str, written: &Written) {
        self.written.files += written.files;
        self.written.bytes += written.bytes;
        for part in parts {
            let brought = self.brought.get_mut(part.section.as_str());
            if let Some(said) = brought.and_then(|sidos| sidos.get_mut(sido)) {
                said["places"] = json!(written.places.get(&part.section));
            }
        }
    }

    /// Says that a section of a 시도 stays as it is, and why.
    fn refuse(&mut self, section: &str, sido: &str, why: &str) {
        if let Some(sidos) = self.brought.get_mut(section) {
            sidos.remove(sido);
        }
        self.refused
            .push(json!({"section": section, "sido": sido, "why": why}));
    }

    /// What the run came to: `sidos` is every 시도 a land was born in, asked or not, which is what the run's partitions
    /// are held against.
    fn said(&self, sidos: &[String]) -> Value {
        let mut undated: BTreeMap<&str, BTreeSet<&String>> = BTreeMap::new();
        for asked in &self.reading.sections {
            for (source, table) in asked.sources() {
                if sidos.iter().any(|sido| self.day(table, sido).is_none()) {
                    undated.entry(asked.name).or_default().insert(source);
                }
            }
        }
        json!({
            "edition": self.reading.edition,
            "sidos": self.shown.keys().collect::<Vec<_>>(),
            "sections": self.brought,
            "held": self.refused,
            "undated": undated,
            "files": self.written.files,
            "bytes": self.written.bytes,
        })
    }
}

/// Whether a land born in `sido` is among those that changed (`targets`).
fn is_changed(connection: &Connection, sido: &str) -> anyhow::Result<bool> {
    let born = sido_range("place_unit", sido).with_context(|| format!("{sido:?} is no 시도"))?;
    let any = format!("SELECT count(*) > 0 FROM targets WHERE {born}");
    Ok(connection.query_row(&any, [], |row| row.get(0))?)
}

#[cfg(test)]
mod tests;
