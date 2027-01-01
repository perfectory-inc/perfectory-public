//! Where every land is (`sync-parcel-places`): the section `place` of the land documents and the two ways to a land, by
//! every number it has had and by an id it goes by no more. The data API finds a land by these files before it reads
//! anything else of it (`place_files_stage` makes their rows).
//!
//! They are of one release of the registry, which names their edition: a run after another release than the one in service
//! writes beside it, and a customer sees nothing of it until all of that edition is there. The numbers and the ids are put
//! before the lands, by which the next run knows what is left to do.
//!
//! A run may be narrowed to some 시도 (`SIDO_ENV`). It lists them beside those listed already, and is refused when one of
//! their lands was born elsewhere: that 시도 would be said to be whole without the others born in it.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{bail, ensure, Context as _};
use chrono::{NaiveDate, Utc};
use foundation_publisher_core::{
    code_change, lakehouse_catalog, pipes,
    serving_store::{edition_of, ServingStore},
};
use foundation_publisher_silver::{
    dataset_stage::DocumentFile,
    duckdb::Connection,
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    input_source::Source,
    place_files_stage::{self as stage, PlaceFiles, Said},
    place_id_join::{regions_held, BRIDGE_SOURCE, PLACES_SOURCE},
};
use foundation_serving_files::{
    datasets::{PARCEL, PARCEL_ID, PARCEL_NUMBER},
    shape::{Built, Section, PLACE},
    write::{Cut, Held, Part, Store, Writer, Written},
};
use foundation_shared_kernel::settings;
use lakehouse_domain::TableName;
use serde_json::{json, Value};

use crate::{
    gold_versions_change_set::version_at,
    gold_versions_commit::code_version,
    gold_versions_support::served_edition,
    land_documents::{self, MAP},
    search_index_contract::beside_the_last,
    search_name_index_sync::{points_are_held, scope_from},
    serving_inputs,
};

const SIDO_ENV: &str = "FOUNDATION_PLATFORM_PARCEL_PLACES_SIDO";

/// The numbers of a 동 lie together, as its lands do.
const NUMBERS: Cut = Cut {
    group: 10,
    rows_a_block: 256,
};
/// Nothing about an id tells where its land is.
const IDS: Cut = Cut {
    group: 2,
    rows_a_block: 256,
};

/// How many of the 동 without a name a run names.
const TOWNS_NAMED: usize = 10;

/// What a run reads.
struct Reading {
    /// The edition its files are of.
    edition: String,
    /// Each of [`stage::SOURCES`] at its snapshot.
    tables: BTreeMap<String, i64>,
    /// The month of the parcel map the registry is of.
    month: String,
    /// The version of what reads them.
    code: String,
    /// The 시도 the run is narrowed to; none for every one.
    named: Vec<String>,
}

impl Reading {
    /// What rows read from `tables` are built from.
    fn built(&self, tables: &[TableName]) -> Built {
        let of = |table: &TableName| (table.to_string(), self.tables[table.as_str()]);
        Built {
            tables: tables.iter().map(of).collect(),
            version: self.code.clone(),
            ..Built::default()
        }
    }
}

/// What is there of the edition already.
struct There {
    places: Held,
    numbers: Held,
    ids: Held,
}

impl There {
    async fn of<S: Store>(writer: &Writer<S>, edition: &str) -> anyhow::Result<Self> {
        Ok(Self {
            places: writer.held(edition, PARCEL).await?,
            numbers: writer.held(edition, PARCEL_NUMBER).await?,
            ids: writer.held(edition, PARCEL_ID).await?,
        })
    }
}

/// The rows a run puts.
struct Made {
    files: PlaceFiles,
    /// The 시도 whose changed lands alone are among them.
    said: BTreeSet<String>,
}

/// Brings the files up to the registry, its numbers and the marker points.
///
/// # Errors
/// A setting is missing, the lakehouse or the work store refuses, or the files would hold fewer lands, or fewer of them at
/// a point, than their gates allow.
pub async fn run() -> anyhow::Result<()> {
    let named = scope_from(SIDO_ENV, settings::one(SIDO_ENV)?.as_deref())?;
    let catalog = lakehouse_catalog::catalog_from_env().await?;
    let tables = stage::SOURCES.map(|table| table.as_str());
    let [registry, bridge, marker] = tables;
    let inputs = [registry, bridge, marker, stage::NAMES_SOURCE.as_str()];
    let pins = match serving_inputs::pins(&catalog, &inputs).await? {
        Ok(pins) => pins,
        Err(not_yet) => {
            not_yet.say();
            return Ok(());
        }
    };
    let mut histories = BTreeMap::new();
    for table in tables {
        let history = catalog
            .load_main_snapshot_history(lakehouse_catalog::contract_table(table)?)
            .await?
            .with_context(|| format!("{table} does not exist"))?;
        histories.insert(table, history);
    }
    let mut heads = BTreeMap::new();
    for table in tables {
        heads.insert(table.to_owned(), pins.of(table)?);
    }
    let reading = Reading {
        edition: edition_of(pins.of(registry)?),
        tables: heads,
        month: month_of(&served_edition(&catalog).await?)?,
        code: code_version()?,
        named,
    };
    let run = Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    let writer = Writer::new(ServingStore::from_env().await?, run);
    let there = There::of(&writer, &reading.edition).await?;
    let files = tempfile::tempdir()?;
    let (made, unnamed) = {
        let reads = LakehouseRead::from_env()?;
        let duck = DuckDbParquetStage::open_reading_lakehouse(&std::env::temp_dir(), &reads)?;
        let source = Source::Pinned {
            catalog: LAKEHOUSE_CATALOG,
            pins: &pins,
        };
        let held_at = |table: &str, snapshot| -> anyhow::Result<Option<i64>> {
            let history = histories.get(table).context("no source of the lands")?;
            Ok(version_at(history, snapshot)?.map(|(version, ..)| version))
        };
        let connection = duck.connection();
        let made = make(
            connection,
            &source,
            &reading,
            &there,
            &held_at,
            files.path(),
        )?;
        (made, stage::nameless(connection, &source)?)
    };
    let (outcome, summary) = finish(&writer, &there, &reading, made.as_ref(), &unnamed).await?;
    println!("parcel-places {summary}");
    let rebuilt = code_change::rebuild()?.filter(|_| made.is_none());
    let summary = code_change::settled(summary, rebuilt.as_deref());
    pipes::outcome(outcome, Some(&summary));
    Ok(())
}

/// The month of the parcel map `edition`, whose name ends in it (`vworld-209912`).
fn month_of(edition: &str) -> anyhow::Result<String> {
    edition
        .get(edition.len().saturating_sub(6)..)
        .and_then(|month| NaiveDate::parse_from_str(&format!("{month}01"), "%Y%m%d").ok())
        .map(|first| first.format("%Y-%m").to_string())
        .with_context(|| format!("the parcel edition {edition:?} ends in no month"))
}

/// Leaves under `dir` the rows of what is behind; none when nothing is. `held_at` says which version of a table a
/// snapshot of it holds, and nothing of one that is not in its history.
fn make(
    connection: &Connection,
    source: &Source<'_>,
    reading: &Reading,
    there: &There,
    held_at: &dyn Fn(&str, i64) -> anyhow::Result<Option<i64>>,
    dir: &Path,
) -> anyhow::Result<Option<Made>> {
    let held = regions_held(connection, &source.of(PLACES_SOURCE.as_str())?)?;
    let built: BTreeMap<&str, &Built> = there.places.every_built(PLACE).collect();
    let asked = if reading.named.is_empty() {
        &held
    } else {
        &reading.named
    };
    if let Some(unknown) = asked.iter().find(|region| !held.contains(region)) {
        bail!("the registry keeps no land under {unknown}");
    }
    let listed = built.keys().map(|sido| (*sido).to_owned());
    let regions: BTreeSet<String> = listed.chain(asked.iter().cloned()).collect();
    let is_so = |built: &&Built| built.tables == reading.tables && built.version == reading.code;
    if regions
        .iter()
        .all(|region| built.get(region.as_str()).is_some_and(is_so))
    {
        return Ok(None);
    }
    let regions: Vec<String> = regions.into_iter().collect();
    if held.iter().any(|region| !regions.contains(region)) {
        let tied = stage::tied(connection, source, &regions)?;
        ensure!(
            tied == 0,
            "{tied} numbers tie the lands of {regions:?} to those of other regions, which are read with them"
        );
    }
    let mut said = Said {
        numbers: there
            .numbers
            .every_built(PARCEL_NUMBER)
            .map(|(start, _)| start.to_owned())
            .collect(),
        ..Said::default()
    };
    for (sido, built) in built {
        let versions = stage::SOURCES
            .iter()
            .map(|table| match built.tables.get(table.as_str()) {
                Some(at) => held_at(table.as_str(), *at),
                None => Ok(None),
            })
            .collect::<anyhow::Result<Option<Vec<_>>>>()?;
        // What other code read, or a table that was built anew since, tells nothing of what changed.
        let Some(versions) = versions.filter(|_| built.version == reading.code) else {
            continue;
        };
        said.sidos.insert(sido.to_owned());
        for (table, version) in stage::SOURCES.iter().zip(versions) {
            let least = said.versions.entry(table.to_string()).or_insert(version);
            *least = version.min(*least);
        }
    }
    let files = stage::write(connection, source, &regions, &said, dir)?;
    Ok(Some(Made {
        files,
        said: said.sidos,
    }))
}

/// Puts what was `made`, if anything was, and says what the run came to. `unnamed` is how many lands stand in each 동 no
/// name is known of, which every run says: a name comes and goes without a word from the registry.
async fn finish<S: Store>(
    writer: &Writer<S>,
    there: &There,
    reading: &Reading,
    made: Option<&Made>,
    unnamed: &BTreeMap<String, u64>,
) -> anyhow::Result<(&'static str, Value)> {
    let mut summary = json!({
        "edition": reading.edition,
        "heads": reading.tables,
        "unnamed": unnamed.values().sum::<u64>(),
        "unnamed_towns": unnamed.iter().take(TOWNS_NAMED).collect::<BTreeMap<_, _>>(),
    });
    let Some(made) = made else {
        return Ok(("unchanged", summary));
    };
    let beside = kept(made, there)?;
    let written = put(writer, there, reading, made).await?;
    let files = &made.files;
    let lands = files.places.iter().map(|(sido, places)| {
        let lands = json!({
            "given": places.given, "gone": places.gone, "standing": places.standing, "unplaced": places.unplaced,
        });
        (sido.clone(), lands)
    });
    summary["lands"] = Value::Object(lands.collect());
    summary["numbers"] = json!(files.numbers.values().map(|rows| rows.count).sum::<u64>());
    summary["ids"] = json!(files.ids.values().map(|rows| rows.count).sum::<u64>());
    summary["unborn"] = json!(files.unborn);
    summary["files"] = json!(written.files);
    summary["bytes"] = json!(written.bytes);
    summary["beside_the_last"] = beside;
    Ok(("changed", summary))
}

/// Holds what was `made` to the gates: a 시도's lands have their points, and no more of what is there goes than its table
/// may lose.
fn kept(made: &Made, there: &There) -> anyhow::Result<Value> {
    let Made { files, said } = made;
    points_are_held(
        files
            .places
            .iter()
            .map(|(sido, places)| (sido.as_str(), places.unplaced, places.standing)),
    )?;
    let mut counts = Vec::new();
    for (sido, places) in &files.places {
        let before = there.places.built(PLACE, sido).map(|built| built.places);
        let after = match before {
            Some(before) if said.contains(sido) => before.saturating_sub(places.gone),
            _ => places.given,
        };
        counts.push((format!("lands of {sido}"), PLACES_SOURCE, after, before));
    }
    for (what, held, section, table, rows) in [
        (
            "numbers",
            &there.numbers,
            PARCEL_NUMBER,
            BRIDGE_SOURCE,
            &files.numbers,
        ),
        ("ids", &there.ids, PARCEL_ID, PLACES_SOURCE, &files.ids),
    ] {
        for (start, rows) in rows {
            let before = held.built(section, start).map(|built| built.places);
            counts.push((format!("{what} of {start}"), table, rows.count, before));
        }
    }
    let counts = counts
        .iter()
        .map(|(what, table, after, before)| {
            let before = before.map(usize::try_from).transpose()?;
            Ok((
                what.as_str(),
                table.as_str(),
                usize::try_from(*after)?,
                before,
            ))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    beside_the_last(&counts)
}

/// Puts the numbers, then the ids, then the lands.
async fn put<S: Store>(
    writer: &Writer<S>,
    there: &There,
    reading: &Reading,
    Made { files, said }: &Made,
) -> anyhow::Result<Written> {
    let mut all = Written::default();
    let mut add = |written: Written| {
        all.files += written.files;
        all.bytes += written.bytes;
    };
    // Where a land's point is changes neither the numbers nor the ids.
    let listed = reading.built(&[PLACES_SOURCE, BRIDGE_SOURCE]);
    for (held, section, cut, rows) in [
        (&there.numbers, PARCEL_NUMBER, NUMBERS, &files.numbers),
        (&there.ids, PARCEL_ID, IDS, &files.ids),
    ] {
        for (start, rows) in rows {
            let part = Part {
                section: section.to_owned(),
                whole: true,
                rows: rows.path.clone(),
                built: listed.clone(),
            };
            add(writer
                .rows(held, start, cut, &Section::default(), part)
                .await?);
        }
    }
    let sections = land_documents::sections(DocumentFile::Slow)?;
    let as_of = BTreeMap::from([(MAP.to_owned(), reading.month.clone())]);
    let placed = Built {
        as_of,
        ..reading.built(&stage::SOURCES)
    };
    for (sido, places) in &files.places {
        let part = Part {
            section: PLACE.to_owned(),
            whole: !said.contains(sido),
            rows: places.path.clone(),
            built: placed.clone(),
        };
        add(writer
            .documents(&there.places, sido, &sections, vec![part])
            .await?);
    }
    Ok(all)
}

#[cfg(test)]
pub(crate) mod tests;
