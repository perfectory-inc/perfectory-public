//! The deals' files (`sync-deals`): the standing land, commercial and factory deals, `DuckDB` files in the work store
//! which the data API answers `GET /v1/deals` from. Each kind has three: its newest contract year, the one before, and
//! all the years before those, for a request reads every file of its kind.
//!
//! A day's reports are of the two newest years, so a run writes the files whose rows moved since the last one and keeps
//! the others' as they are; the record puts them in service together, and a running data API task takes them by itself.
//! A file is named by the years it holds: the first deal of a new year leaves the last year's as it is. A deal lies
//! under the 법정동 code its report was given: the data API reads it under the one in force, so a code's change writes
//! nothing here. No deal is left out for its parcel: whether one was found is not looked at.
//!
//! The files are of one edition of the parcels ([`edition_place`](crate::edition_place)). While another is made ready a
//! run writes both, for the reports come every day.
//!
//! Two more kinds of part say where: [`placed`] holds the deals on parcels inside the industrial complexes, and is
//! written again when one of the tables it is read from moved; [`mapped`] holds the deals whose lot number is whole at
//! their parcel's point, of the same years as the files, and is written again when they, the points, the codes or the
//! parcels' numbers moved. A parcel is its place in both: a number becomes one where it is read, by the documents' rules.
//!
//! The customers' edition is given the same as files ([`edition`]).

mod edition;
mod map;
mod mapped;
mod placed;

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};

use anyhow::{bail, ensure};
use chrono::{TimeDelta, Utc};
use foundation_outbox::object_storage::{ServingFile, ServingFileKind, ServingParts, DEAL_YEARS};
use foundation_publisher_core::{code_change, serving_store::edition_of};
use foundation_publisher_silver::{
    duckdb::Connection,
    duckdb_parquet_stage::{
        with_contract_columns, DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG,
    },
    input_source::{InputPins, Source},
    real_transaction_placement_stage as placement,
};
use foundation_serving_files::datasets::COMPLEX_DEAL;
use foundation_shared_kernel::settings;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::{
    edition_place::EditionPlace,
    edition_tables::{self, Behind},
    gold_versions_commit::{code_version, current_pins},
    gold_versions_support::contract as table_contract,
    search_index_contract::{
        beside_the_last, copy_pin, index_contract, serving_store, DealYears, IndexContract,
        RegionCopy, WORK_ENV,
    },
    serving_inputs,
};

/// What a file is written from: of its years, how many rows the table holds and when the newest came (the table only grows,
/// so years nothing was added to say the same again); of the placed deals, each table's snapshot; of the mapped, both.
type ReadFrom = BTreeMap<String, i64>;

/// What a deal sold and its price of a square metre, as SQL columns: what the data API says of a deal is this.
const DEAL_PRICE: &str = include_str!("../../../config/deal-price.sql");

/// The groups of zoning a price is told by, as the data API names them.
const DEAL_ZONES: &str = include_str!("../../../config/deal-zones.json");

/// How many of a kind's newest contract years have a file each; those before them have one.
const YEARS_APART: usize = 2;

/// The deals a file can say: those with a 법정동, a date and a price.
const IN_A_FILE: &str =
    "legal_dong_code IS NOT NULL AND deal_date IS NOT NULL AND deal_amount_10k_krw IS NOT NULL";

/// What an answer says of a deal as its source gives it, and where and when it was.
const SAID: &str = "legal_dong_code, deal_date, deal_amount_10k_krw, land_area_m2, building_area_m2, building_type, \
                    building_use, land_use, jimok, build_year, floor, jibun_raw, share_dealing_type";

/// The deals whose lot number the source gives whole (`placement::LOT_MACROS`, which [`years`] makes).
const WHOLE_LOT: &str = "rt_lot(jibun_raw, bonbun, bubun).main IS NOT NULL";

/// What a file says of each deal so that no request works it out, as SQL columns: the place of its zoning's group,
/// what it sold and its price of a square metre. `land` says whether the deal is of land alone, as SQL.
fn told_of(land: &str) -> anyhow::Result<String> {
    #[derive(Deserialize)]
    struct Zone {
        words: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Zones {
        zones: Vec<Zone>,
    }
    let Zones { zones } = serde_json::from_str(DEAL_ZONES)?;
    let groups = zones.iter().enumerate().map(|(place, zone)| {
        let words = zone.words.iter();
        let has: Vec<_> = words
            .map(|word| format!("contains(land_use, '{word}')"))
            .collect();
        format!("WHEN {} THEN {place}", has.join(" OR "))
    });
    Ok(format!(
        "CASE {} ELSE {} END AS zone, {}",
        groups.collect::<Vec<_>>().join(" "),
        zones.len(),
        priced(land)
    ))
}

/// The columns of [`DEAL_PRICE`], `land` as in [`told_of`].
fn priced(land: &str) -> String {
    DEAL_PRICE.replace("@land@", land)
}

/// What the record says about one file.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct YearAbout {
    /// The deals it holds.
    pub deals: usize,
    /// The standing deals it does not: without a 법정동, a date or a price.
    left_out: usize,
    /// The deals it holds that no 법정동 in force counts: reported under a code that was divided among several, and which
    /// of them the lot is in is not known. As of the day it was written.
    no_dong_in_force: usize,
    from: ReadFrom,
}

/// The contract years of one kind that are written in one file.
#[derive(Clone)]
struct KindYears {
    kind: String,
    dataset_slug: String,
    first: String,
    last: String,
    /// Whether they are the ones before the newest.
    past: bool,
    /// Whether the source gives the whole lot number of any of its deals.
    whole_lots: bool,
    /// The rows that are not of a cancellation: how many, and how many are of a share, do not say what was sold, or say it
    /// and give no area to price it over.
    sold: [usize; 4],
    from: ReadFrom,
}

impl KindYears {
    /// The name of their part: the kind is also its table's.
    fn part(&self) -> String {
        let to = if self.past { "to-" } else { "" };
        format!("{}-{to}{}", self.kind, self.last)
    }

    /// These and the `later` ones, as one.
    fn with(mut self, later: Self) -> Self {
        self.last = later.last;
        self.whole_lots |= later.whole_lots;
        for (all, of_later) in self.sold.iter_mut().zip(later.sold) {
            *all += of_later;
        }
        self.from = ReadFrom::from([
            ("count".to_owned(), self.from["count"] + later.from["count"]),
            (
                "newest_us".to_owned(),
                self.from["newest_us"].max(later.from["newest_us"]),
            ),
        ]);
        self
    }
}

/// The tables the files and the edition's are written from.
fn inputs(contract: &IndexContract) -> BTreeSet<&str> {
    let alone = [
        contract.deals_by_year.source.as_str(),
        placement::LEGAL_DONG_SOURCE.as_str(),
        contract.table.as_str(),
    ];
    alone
        .into_iter()
        .chain(mapped::inputs(contract))
        .chain(placed::inputs(contract))
        .collect()
}

/// The snapshot of every one of [`inputs`], and those with the current tables' beside them. The parcels' documents are not
/// among them while they are built anew: that is a 시도 at a time, and only the deals inside the complexes wait for it.
async fn pins(
    catalog: &lakehouse_infrastructure::IcebergRestCatalog,
    contract: &IndexContract,
) -> anyhow::Result<(ReadFrom, InputPins)> {
    let documents = contract.deals_by_year.placed.documents.as_str();
    let mut heads = ReadFrom::new();
    for table in inputs(contract)
        .into_iter()
        .filter(|table| *table != documents)
    {
        heads.insert(table.to_owned(), copy_pin(catalog, table, "deals").await?);
    }
    let mut pins = heads.clone();
    match current_pins(catalog, &heads).await? {
        Ok(currents) => pins.extend(currents),
        Err(unbuilt) => bail!("{unbuilt}: a history is not read in its place"),
    }
    match serving_inputs::pins(catalog, &[documents]).await? {
        Ok(of_documents) => {
            heads.insert(documents.to_owned(), of_documents.of(documents)?);
            pins.extend(of_documents.0);
        }
        Err(not_yet) => println!("{documents} is not read: {not_yet:?}"),
    }
    Ok((heads, InputPins(pins)))
}

/// The columns of `table`'s contract as `source` reads it.
fn read(connection: &Connection, source: &Source<'_>, table: &str) -> anyhow::Result<String> {
    with_contract_columns(connection, table_contract(table)?, &source.of(table)?)
}

/// The marker points (`place_id`, `pnu`, `lat`, `lon`) of the places `within` keeps, as SQL.
fn points(
    connection: &Connection,
    contract: &IndexContract,
    source: &Source<'_>,
    within: &str,
) -> anyhow::Result<String> {
    let points = source.current_rows_sql(
        connection,
        table_contract(&contract.parcels.markers)?,
        &["place_id", "pnu", "marker_lat", "marker_lon"],
        within,
    )?;
    Ok(format!(
        "SELECT place_id, pnu, round(marker_lat, 6) AS lat, round(marker_lon, 6) AS lon FROM ({points})"
    ))
}

/// Leaves `deal_places` (`place_id`, `pnu`, `lat`, `lon`): each place of `place_numbers` with the number it shows and its
/// point of `points`.
fn places_at(connection: &Connection, points: &str) -> anyhow::Result<()> {
    Ok(connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE deal_places AS \
           SELECT n.place_id, n.shown_pnu AS pnu, p.lat, p.lon \
           FROM (SELECT DISTINCT place_id, shown_pnu FROM place_numbers) n JOIN ({points}) p USING (place_id);"
    ))?)
}

/// Writes the files whose years moved, in the edition of the place registry the run read (`edition_place`).
///
/// # Errors
/// A setting is missing, the lakehouse or the work store refuses, or the files would hold fewer deals of a kind than the
/// last ones allow.
pub async fn run() -> anyhow::Result<()> {
    let contract = index_contract()?;
    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let (heads, pins) = pins(&catalog, &contract).await?;
    let head = heads[&contract.deals_by_year.source];
    let place = EditionPlace::of(DEAL_YEARS, heads[&contract.parcels.registry]).await?;
    let reads = Reads {
        contract,
        heads,
        pins,
        whole: code_change::whole(code_change::rebuild()?.as_deref()),
        work: settings::one(WORK_ENV)?.map_or_else(std::env::temp_dir, PathBuf::from),
    };
    // A year's file says no parcel's number: the edition in service has each day's deals while another is built.
    let in_service = match &place.in_service {
        Some(kind) => reads.write(kind, None, false).await?,
        None => None,
    };
    let own = reads
        .write(&place.own, place.in_service.as_ref(), true)
        .await?;
    place.clear().await?;
    let edition = reads.give().await?;
    let outcome = if own.is_some() || in_service.is_some() || edition.is_some() {
        "changed"
    } else {
        "unchanged"
    };
    let mut summary = own.unwrap_or_else(|| json!({"written": []}));
    summary["head"] = json!(head);
    if let Some(in_service) = in_service {
        summary["in_service"] = in_service;
    }
    if let Some(edition) = edition {
        summary["edition"] = edition;
    }
    println!("deals {summary}");
    foundation_publisher_core::pipes::outcome(outcome, Some(&summary));
    Ok(())
}

/// What a run reads: each table at its snapshot of `heads`, which `pins` holds with the current tables' beside them.
struct Reads {
    contract: IndexContract,
    heads: ReadFrom,
    pins: InputPins,
    /// Whether every file is written, moved or not.
    whole: bool,
    work: PathBuf,
}

impl Reads {
    /// Gives the edition its tables of deals that are behind what the run reads, and says what it gave. The deals inside
    /// the complexes stay as it has them, or has them not, until every document there names its deals.
    async fn give(&self) -> anyhow::Result<Option<Value>> {
        let writer = edition_tables::writer().await?;
        let in_service = writer.in_service().await?;
        let registry = edition_of(self.heads[&self.contract.parcels.registry]);
        let mut tables = edition::tables(&self.contract, &in_service, &registry);
        tables.retain(|table| table.of.iter().all(|name| self.heads.contains_key(*name)));
        let mut behind = Behind::of(&writer, tables, &self.heads, &code_version()?).await?;
        if behind.is_empty() {
            return Ok(None);
        }
        let (told, prepared) = {
            let reads = LakehouseRead::from_env()?;
            let duck = DuckDbParquetStage::open_reading_lakehouse(&self.work, &reads)?;
            let source = Source::Pinned {
                catalog: LAKEHOUSE_CATALOG,
                pins: &self.pins,
            };
            let today = (Utc::now() + TimeDelta::hours(9)).date_naive();
            let connection = duck.connection();
            let prepared = edition::prepare(connection, &self.contract, &source, today, &|any| {
                behind.has(any)
            })?;
            if prepared.nameless {
                println!("{COMPLEX_DEAL} is not told: a document names no deal");
                behind.leave(COMPLEX_DEAL);
            }
            if behind.is_empty() {
                return Ok(None);
            }
            (behind.spool(connection, &self.work)?, prepared)
        };
        let mut given = told.put(&writer).await?;
        given["most_deals_of_a_cell"] = json!(prepared.most_of_a_cell);
        Ok(Some(given))
    }

    /// Brings the files at `place` up to what the run reads and says what it wrote; none when nothing moved. The parts that
    /// say where a deal is stay as they are unless `on_parcels`. The first files there are held beside those at `before`.
    async fn write(
        &self,
        place: &ServingFileKind,
        before: Option<&ServingFileKind>,
        on_parcels: bool,
    ) -> anyhow::Result<Option<Value>> {
        let Self {
            contract,
            heads,
            pins,
            whole,
            work,
        } = self;
        let copy = &contract.deals_by_year;
        let source = Source::Pinned {
            catalog: LAKEHOUSE_CATALOG,
            pins,
        };
        let of = |table: &str| (table.to_owned(), heads[table]);
        let placed_from: Option<ReadFrom> = placed::inputs(contract)
            .into_iter()
            .map(|table| Some((table.to_owned(), *heads.get(table)?)))
            .collect();
        let store = serving_store::<YearAbout>(&[], place.clone()).await?;
        let last = store.parts().await?;
        let mut kept = BTreeMap::new();
        let mut moved = Vec::new();
        let mut sold = BTreeMap::new();
        {
            let duck =
                DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
            let connection = duck.connection();
            let divided = divided(
                &read(connection, &source, &contract.regions.codes)?,
                &contract.regions,
            );
            let mut to_map = Vec::new();
            for years in years(connection, copy, &source)? {
                let of_kind = sold.entry(years.kind.clone()).or_insert([0; 4]);
                for (all, of_years) in of_kind.iter_mut().zip(years.sold) {
                    *all += of_years;
                }
                if on_parcels && years.whole_lots {
                    let mut years = years.clone();
                    years.from.extend(mapped::inputs(contract).map(of));
                    let part = mapped::part(contract, &years);
                    let held = last.as_ref().and_then(|last| last.parts.get(&part));
                    if let Some(held) = held.filter(|held| !whole && held.about.from == years.from)
                    {
                        kept.insert(part, held.clone());
                    } else {
                        to_map.push(years);
                    }
                }
                let part = years.part();
                let held = last.as_ref().and_then(|last| last.parts.get(&part));
                if let Some(held) = held.filter(|held| !whole && held.about.from == years.from) {
                    kept.insert(part, held.clone());
                    continue;
                }
                let path = work.join(format!("{part}.duckdb"));
                let about = write_file(connection, copy, &source, &divided, years, &path)?;
                if about.deals > 0 {
                    moved.push((part, path, about));
                }
            }
            if on_parcels {
                moved.extend(mapped::write_files(
                    connection, contract, &source, to_map, work,
                )?);
                let part = copy.placed.table.clone();
                let held = last.as_ref().and_then(|last| last.parts.get(&part));
                let same = |held: &&ServingFile<YearAbout>| {
                    !whole && placed_from.as_ref() == Some(&held.about.from)
                };
                if let Some(held) = held.filter(same) {
                    kept.insert(part, held.clone());
                } else {
                    let path = work.join(format!("{part}.duckdb"));
                    let about = match placed_from {
                        Some(from) => {
                            placed::write_file(connection, contract, &source, from, &path)?
                        }
                        None => None,
                    };
                    if let Some(about) = about {
                        // The documents, the boundaries and the points each keep to their rows; this only tells a broken reading.
                        ensure!(
                            about.deals > 0 || held.is_none(),
                            "no deal is inside a complex: the last file serves"
                        );
                        if about.deals > 0 {
                            moved.push((part, path, about));
                        }
                    } else {
                        // Of documents that do not name their deals yet none is made: the last file serves.
                        kept.extend(held.map(|held| (part, held.clone())));
                    }
                }
            } else {
                let where_they_are = [&copy.mapped, &copy.placed.table];
                let held = last.iter().flat_map(|last| &last.parts);
                kept.extend(
                    held.filter(|(part, _)| {
                        where_they_are.iter().any(|table| of_table(part, table))
                    })
                    .map(|(part, file)| (part.clone(), file.clone())),
                );
            }
        }
        if moved.is_empty()
            && last
                .as_ref()
                .is_some_and(|last| last.parts.len() == kept.len())
        {
            return Ok(None);
        }
        let before = match (&last, before) {
            (None, Some(kind)) => {
                serving_store::<YearAbout>(&[], kind.clone())
                    .await?
                    .parts()
                    .await?
            }
            _ => last.clone(),
        };
        let mut summary = told(copy, &kept, &moved, before.as_ref())?;
        // Every version of a deal the source holds is in these counts; the files' own are in `beside_the_last`.
        for (kind, [rows, share, unknown, no_area]) in sold {
            summary["sold"][kind] =
                json!({"rows": rows, "share": share, "unknown": unknown, "no_area": no_area});
        }
        store
            .publish_parts(moved, kept, last.as_ref(), &work.join("deals.json"))
            .await?;
        Ok(Some(summary))
    }
}

/// Whether `part` is one of `table`'s: its name is the table's, alone or before the years it holds.
fn of_table(part: &str, table: &str) -> bool {
    part.split('-').next() == Some(table)
}

/// What the run says of the files it would leave, `kept` as they were and `moved` written: of each kind and of the mapped
/// deals, how many they hold and how many they do not.
///
/// # Errors
/// They would hold fewer deals than `last` allows.
fn told(
    copy: &DealYears,
    kept: &BTreeMap<String, ServingFile<YearAbout>>,
    moved: &[(String, PathBuf, YearAbout)],
    last: Option<&ServingParts<YearAbout>>,
) -> anyhow::Result<Value> {
    let (mut left_out, mut no_dong) = (BTreeMap::new(), BTreeMap::new());
    let mut counts = Vec::new();
    for kind in copy.kinds.keys().chain([&copy.mapped]) {
        let abouts = || {
            let kept = kept.iter().map(|(part, file)| (part, &file.about));
            let moved = moved.iter().map(|(part, _, about)| (part, about));
            kept.chain(moved).filter(|(part, _)| of_table(part, kind))
        };
        let before = last.map(|last| {
            let held = last.parts.iter().filter(|(part, _)| of_table(part, kind));
            held.map(|(_, file)| file.about.deals).sum::<usize>()
        });
        counts.push((
            kind.as_str(),
            copy.source.as_str(),
            abouts().map(|(_, about)| about.deals).sum::<usize>(),
            before.filter(|before| *before > 0),
        ));
        let sum = |of: fn(&YearAbout) -> usize| abouts().map(|(_, about)| of(about)).sum::<usize>();
        left_out.insert(kind, sum(|about| about.left_out));
        no_dong.insert(kind, sum(|about| about.no_dong_in_force));
    }
    let written: Vec<&str> = moved.iter().map(|(part, ..)| part.as_str()).collect();
    Ok(json!({
        "written": written, "kept": kept.len(), "beside_the_last": beside_the_last(&counts)?, "left_out": left_out,
        "no_dong_in_force": no_dong,
    }))
}

/// The codes that became no one code, as SQL over `codes`, which holds only the codes a change moved or made: one that
/// never changed is not among them, and is in force.
fn divided(codes: &str, regions: &RegionCopy) -> String {
    format!(
        "SELECT code FROM {codes} WHERE status <> '{}'",
        regions.current_status
    )
}

/// Every contract year of every kind in `source`, as they are written: the newest [`YEARS_APART`] of a kind each alone
/// and those before them together.
fn years(
    connection: &Connection,
    copy: &DealYears,
    source: &Source<'_>,
) -> anyhow::Result<Vec<KindYears>> {
    connection.execute_batch(placement::LOT_MACROS)?;
    let source = read(connection, source, &copy.source)?;
    let mut years = Vec::new();
    for (kind, dataset_slug) in &copy.kinds {
        let priced = priced(&format!("'{kind}' = 'land'"));
        let mut query = connection.prepare(&format!(
            "SELECT left(deal_ym, 4) AS y, count(*), epoch_us(max(ingested_at_utc)), count(*) FILTER (WHERE {WHOLE_LOT}) > 0, \
                    count(*) FILTER (WHERE standing), count(*) FILTER (WHERE standing AND sold = 'share'), \
                    count(*) FILTER (WHERE standing AND sold = 'unknown'), \
                    count(*) FILTER (WHERE standing AND sold <> 'unknown' AND price_10k_krw_per_m2 IS NULL) \
             FROM (SELECT *, NOT coalesce(cancelled, false) AS standing, {priced} FROM {source}) \
             WHERE dataset_slug = '{dataset_slug}' GROUP BY y ORDER BY y"
        ))?;
        let rows = query.query_map([], |row| {
            Ok(KindYears {
                kind: kind.clone(),
                dataset_slug: dataset_slug.clone(),
                first: row.get(0)?,
                last: row.get(0)?,
                past: false,
                whole_lots: row.get(3)?,
                sold: [row.get(4)?, row.get(5)?, row.get(6)?, row.get(7)?],
                from: ReadFrom::from([
                    ("count".to_owned(), row.get(1)?),
                    ("newest_us".to_owned(), row.get(2)?),
                ]),
            })
        })?;
        let mut past = rows.collect::<Result<Vec<_>, _>>()?;
        for KindYears { last: year, .. } in &past {
            ensure!(
                year.len() == 4 && year.bytes().all(|byte| byte.is_ascii_digit()),
                "{} has deals of {year:?}, which is no year",
                copy.source,
            );
        }
        let apart = past.split_off(past.len().saturating_sub(YEARS_APART));
        if let Some(mut past) = past.into_iter().reduce(KindYears::with) {
            past.past = true;
            years.push(past);
        }
        years.extend(apart);
    }
    Ok(years)
}

/// The standing deals of `years` in `source` with their `columns`, as SQL.
fn standing(
    connection: &Connection,
    copy: &DealYears,
    source: &Source<'_>,
    years: &KindYears,
    columns: &str,
) -> anyhow::Result<String> {
    let current = source.current_rows_sql(
        connection,
        table_contract(&copy.source)?,
        &[columns, "cancelled"],
        // As the table's partitions are cut, so the other years' files are not read.
        &format!(
            "dataset_slug = '{}' AND deal_ym >= '{}' AND deal_ym < '{}13'",
            years.dataset_slug, years.first, years.last
        ),
    )?;
    Ok(format!(
        "SELECT {columns} FROM ({current}) WHERE NOT coalesce(cancelled, false)"
    ))
}

/// The file of `years` at `path`: their standing deals of `source` by their 법정동, the newest first in each, in a table
/// of the kind's name. `divided` are the codes whose deals no 법정동 in force counts.
fn write_file(
    connection: &Connection,
    copy: &DealYears,
    source: &Source<'_>,
    divided: &str,
    years: KindYears,
    path: &Path,
) -> anyhow::Result<YearAbout> {
    let _ = std::fs::remove_file(path);
    // Smaller row groups than DuckDB's 122,880: a request reads the deals of a few 법정동.
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TEMP TABLE standing AS {standing}; \
         ATTACH '{path}' AS deal_part (ROW_GROUP_SIZE 16384); \
         CREATE TABLE deal_part.{kind} AS SELECT {SAID}, {told} \
           FROM standing WHERE {IN_A_FILE} \
           ORDER BY legal_dong_code, deal_date DESC, row_key;",
        standing = standing(
            connection,
            copy,
            source,
            &years,
            &format!("{SAID}, row_key")
        )?,
        path = path.to_string_lossy().replace('\'', "''"),
        kind = years.kind,
        told = told_of(&format!("'{}' = 'land'", years.kind))?,
    ))?;
    let (deals, no_dong, standing): (i64, i64, i64) = connection.query_row(
        &format!(
            "SELECT count(*), count(*) FILTER (WHERE legal_dong_code IN ({divided})), \
                    (SELECT count(*) FROM standing) FROM deal_part.{}",
            years.kind
        ),
        [],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    )?;
    connection.execute_batch("DETACH deal_part; DROP TABLE standing;")?;
    Ok(YearAbout {
        deals: usize::try_from(deals)?,
        left_out: usize::try_from(standing - deals)?,
        no_dong_in_force: usize::try_from(no_dong)?,
        from: years.from,
    })
}

#[cfg(test)]
pub mod tests {
    use foundation_publisher_silver::duckdb_parquet_stage::create_contract_table;

    use super::*;

    /// The deals' table, as [`Source::Local`] names it.
    const DEALS: &str = "silver_real_transaction";

    /// The changed codes: one that became another and one that was divided. The deals' own never changed, so it is not here.
    const CODES: &str =
        "(VALUES ('9999920101', 'current'), ('9999930101', 'split')) AS t(code, status)";

    /// The tables the files are written from, empty.
    pub fn empty_inputs(connection: &Connection, contract: &IndexContract) -> anyhow::Result<()> {
        connection.execute_batch("INSTALL spatial; LOAD spatial;")?;
        for table in inputs(contract) {
            create_contract_table(
                connection,
                table_contract(table)?,
                &Source::Local.of(table)?,
            )?;
        }
        Ok(())
    }

    /// The files of the deals, in `dir`, by their parts' names.
    pub fn write_years(
        connection: &Connection,
        copy: &DealYears,
        dir: &Path,
    ) -> anyhow::Result<BTreeMap<String, YearAbout>> {
        let divided = divided(CODES, &index_contract()?.regions);
        years(connection, copy, &Source::Local)?
            .into_iter()
            .map(|years| {
                let part = years.part();
                let path = dir.join(&part);
                Ok((
                    part,
                    write_file(connection, copy, &Source::Local, &divided, years, &path)?,
                ))
            })
            .collect()
    }

    /// The parts of the mapped deals, in `dir`.
    pub fn write_mapped(
        connection: &Connection,
        contract: &IndexContract,
        dir: &Path,
    ) -> anyhow::Result<Vec<(String, PathBuf, YearAbout)>> {
        let years = years(connection, &contract.deals_by_year, &Source::Local)?;
        mapped::write_files(connection, contract, &Source::Local, years, dir)
    }

    /// The file of the deals inside complexes at `path`, written from empty tables: refused, and its table there.
    pub fn write_no_placed(
        connection: &Connection,
        contract: &IndexContract,
        path: &Path,
    ) -> anyhow::Result<()> {
        let written =
            placed::write_file(connection, contract, &Source::Local, ReadFrom::new(), path);
        ensure!(written.is_err(), "no parcel lies in a complex");
        Ok(())
    }

    /// The source's table, with rows of `land` and `factory`.
    pub fn source(connection: &Connection, copy: &DealYears) -> anyhow::Result<()> {
        create_contract_table(connection, table_contract(&copy.source)?, DEALS)?;
        connection.execute_batch(&format!(
            "INSERT INTO {DEALS} (dataset_slug, deal_ym, row_key, legal_dong_code, deal_date, deal_amount_10k_krw, \
                                cancelled, source_snapshot_id, ingested_at_utc, row_state, pnu, jibun_raw) VALUES \
               ('{land}', '209901', 'placed', '9999910101', '2099-01-02', 1, false, '1', '2099-01-01', NULL, \
                '9999910101100010000', '1'), \
               ('{land}', '209901', 'masked', '9999910101', '2099-01-03', 2, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('{land}', '209901', 'not found', '9999910101', '2099-01-04', 3, NULL, '1', '2099-01-01', NULL, NULL, '99-9'), \
               ('{land}', '209901', 'cancelled', '9999910101', '2099-01-05', 4, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('{land}', '209901', 'cancelled', '9999910101', '2099-01-05', 4, true, '2', '2099-01-02', NULL, NULL, '9*'), \
               ('{land}', '209901', 'gone', '9999910101', '2099-01-06', 6, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('{land}', '209901', 'gone', '9999910101', '2099-01-06', 6, false, '2', '2099-01-02', 'removed', NULL, '9*'), \
               ('{land}', '209901', 'no dong', NULL, '2099-01-07', 7, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('{land}', '209812', 'year before', '9999910101', '2098-12-31', 8, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('{factory}', '209901', 'factory', '9999910101', '2099-01-08', 9, false, '1', '2099-01-01', NULL, NULL, '9*'), \
               ('another', '209901', 'other', '9999910101', '2099-01-09', 10, false, '1', '2099-01-01', NULL, NULL, '9*');",
            land = copy.kinds["land"],
            factory = copy.kinds["factory"],
        ))?;
        Ok(())
    }

    /// The prices of the file of `kind` at `path`, as it is ordered.
    fn prices(path: &Path, kind: &str) -> anyhow::Result<Vec<i64>> {
        Ok(Connection::open(path)?
            .prepare(&format!("SELECT deal_amount_10k_krw FROM {kind}"))?
            .query_map([], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
    }

    /// The screen's point is that the deals no parcel is known of count too: once each, whatever is known of their lot.
    #[test]
    fn every_standing_deal_is_once_in_its_year_with_or_without_a_parcel() -> anyhow::Result<()> {
        let copy = index_contract()?.deals_by_year;
        let connection = Connection::open_in_memory()?;
        source(&connection, &copy)?;
        let dir = tempfile::tempdir()?;
        let written = write_years(&connection, &copy, dir.path())?;
        let counts: Vec<_> = written
            .iter()
            .map(|(part, about)| (part.as_str(), about.deals, about.left_out))
            .collect();
        assert_eq!(
            counts,
            [
                ("factory-2099", 1, 0),
                ("land-2098", 1, 0),
                ("land-2099", 3, 1)
            ]
        );
        assert_eq!(
            prices(&dir.path().join("land-2099"), "land")?,
            [3, 2, 1],
            "the placed, the masked and the one not found; no cancelled or removed one"
        );
        assert_eq!(prices(&dir.path().join("factory-2099"), "factory")?, [9]);
        Ok(())
    }

    #[test]
    fn a_deal_is_priced_over_what_it_sold() -> anyhow::Result<()> {
        let cases: Value =
            serde_json::from_str(include_str!("../../../config/deal-price-cases.json"))?;
        let connection = Connection::open_in_memory()?;
        connection.execute_batch(
            "CREATE TABLE deals (kind VARCHAR, building_type VARCHAR, share_dealing_type VARCHAR, \
                deal_amount_10k_krw BIGINT, land_area_m2 DOUBLE, building_area_m2 DOUBLE);",
        )?;
        for case in cases["cases"].as_array().into_iter().flatten() {
            let word = |name: &str| case[name].as_str();
            connection.execute("DELETE FROM deals", [])?;
            connection.execute(
                "INSERT INTO deals VALUES (?, ?, ?, ?, ?, ?)",
                foundation_publisher_silver::duckdb::params![
                    word("kind"),
                    word("building_type"),
                    word("share_dealing_type"),
                    case["deal_amount_10k_krw"].as_i64(),
                    case["land_area_m2"].as_f64(),
                    case["building_area_m2"].as_f64()
                ],
            )?;
            let found: (Option<String>, Option<String>, Option<f64>) = connection.query_row(
                &format!(
                    "SELECT sold, price_basis, price_10k_krw_per_m2 FROM (SELECT {} FROM deals)",
                    priced("kind = 'land'")
                ),
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?;
            assert_eq!(
                (found.0.as_deref(), found.1.as_deref(), found.2),
                (
                    word("sold"),
                    word("price_basis"),
                    case["price_10k_krw_per_m2"].as_f64()
                ),
                "{}",
                case["case"]
            );
        }
        Ok(())
    }

    /// On the first of January the files' years move by themselves: every year is still in one file, the last year's file
    /// is not written again, and a day's report of the new year leaves the past years' as it is.
    #[test]
    fn a_new_year_leaves_every_year_in_one_file() -> anyhow::Result<()> {
        let copy = index_contract()?.deals_by_year;
        let connection = Connection::open_in_memory()?;
        create_contract_table(&connection, table_contract(&copy.source)?, DEALS)?;
        // A deal's price is its month: which file holds a year is read off the prices.
        let reported = |months: &str| {
            connection.execute_batch(&format!(
                "INSERT INTO {DEALS} BY NAME SELECT '{}' AS dataset_slug, month::VARCHAR AS deal_ym, 'r' || month AS row_key, \
                   '9999910101' AS legal_dong_code, strptime(month || '01', '%Y%m%d')::DATE AS deal_date, \
                   month AS deal_amount_10k_krw, '1' AS source_snapshot_id, TIMESTAMP '2099-01-01' AS ingested_at_utc \
                 FROM (VALUES {months}) AS t(month);",
                copy.kinds["land"]
            ))
        };
        let files = || -> anyhow::Result<BTreeMap<String, (ReadFrom, Vec<i64>)>> {
            let dir = tempfile::tempdir()?;
            write_years(&connection, &copy, dir.path())?
                .into_iter()
                .map(|(part, about)| {
                    let held = prices(&dir.path().join(&part), "land")?;
                    Ok((part, (about.from, held)))
                })
                .collect()
        };
        let held = |files: &BTreeMap<String, (ReadFrom, Vec<i64>)>| {
            let of_file = |(part, (_, months)): (&String, &(ReadFrom, Vec<i64>))| {
                (part.clone(), months.clone())
            };
            files.iter().map(of_file).collect::<Vec<_>>()
        };
        let named = |files: &[(&str, &[i64])]| {
            let of_file = |(part, months): &(&str, &[i64])| ((*part).to_owned(), months.to_vec());
            files.iter().map(of_file).collect::<Vec<_>>()
        };

        reported("(209512), (209601), (209612), (209701), (209712), (209801), (209812)")?;
        let december = files()?;
        assert_eq!(
            held(&december),
            named(&[
                ("land-2097", &[209_712, 209_701]),
                ("land-2098", &[209_812, 209_801]),
                ("land-to-2096", &[209_612, 209_601, 209_512]),
            ])
        );
        reported("(209901)")?;
        let january = files()?;
        assert_eq!(
            held(&january),
            named(&[
                ("land-2098", &[209_812, 209_801]),
                ("land-2099", &[209_901]),
                (
                    "land-to-2097",
                    &[209_712, 209_701, 209_612, 209_601, 209_512]
                ),
            ])
        );
        let from =
            |files: &BTreeMap<String, (ReadFrom, Vec<i64>)>, part: &str| files[part].0.clone();
        assert_eq!(from(&january, "land-2098"), from(&december, "land-2098"));

        reported("(209902)")?;
        let next_day = files()?;
        for (part, moved) in [
            ("land-to-2097", false),
            ("land-2098", false),
            ("land-2099", true),
        ] {
            assert_eq!(
                from(&next_day, part) != from(&january, part),
                moved,
                "{part}"
            );
        }
        Ok(())
    }

    /// A code divided among several is no 법정동's now: its deals stay in the file, in none of the new ones' counts, and are
    /// told.
    #[test]
    fn deals_under_a_divided_code_are_told() -> anyhow::Result<()> {
        let copy = index_contract()?.deals_by_year;
        let connection = Connection::open_in_memory()?;
        source(&connection, &copy)?;
        connection.execute_batch(&format!(
            "UPDATE {DEALS} SET legal_dong_code = '9999930101' WHERE row_key = 'masked'; \
             UPDATE {DEALS} SET legal_dong_code = '9999920101' WHERE row_key = 'placed';"
        ))?;
        let dir = tempfile::tempdir()?;
        let written = write_years(&connection, &copy, dir.path())?;
        let land = &written["land-2099"];
        assert_eq!((land.deals, land.no_dong_in_force), (3, 1));
        Ok(())
    }

    /// The source gives a cancellation, or a correction of what it may still change, as a new row of the same key, never
    /// in the old row's place (`rt_molit_silver_stage`): a day of one cancellation writes that deal's year, without it.
    #[test]
    fn a_day_of_one_cancellation_writes_its_year_without_the_deal() -> anyhow::Result<()> {
        let copy = index_contract()?.deals_by_year;
        let connection = Connection::open_in_memory()?;
        source(&connection, &copy)?;
        let state = || -> anyhow::Result<BTreeMap<String, ReadFrom>> {
            Ok(years(&connection, &copy, &Source::Local)?
                .into_iter()
                .map(|year| (year.part(), year.from))
                .collect())
        };
        let before = state()?;
        connection.execute_batch(&format!(
            "INSERT INTO {DEALS} BY NAME SELECT * REPLACE ('2' AS source_snapshot_id, true AS cancelled) FROM {DEALS} \
             WHERE row_key = 'masked' OR dataset_slug = 'another';"
        ))?;
        let after = state()?;
        let moved: Vec<&str> = after
            .iter()
            .filter(|(part, from)| before.get(*part) != Some(from))
            .map(|(part, _)| part.as_str())
            .collect();
        assert_eq!(moved, ["land-2099"]);
        let whole: Vec<String> = years(&connection, &copy, &Source::Local)?
            .into_iter()
            .filter(|year| year.whole_lots)
            .map(|year| year.part())
            .collect();
        assert_eq!(
            whole,
            ["land-2099"],
            "no other year has a whole lot number to map"
        );
        let dir = tempfile::tempdir()?;
        write_years(&connection, &copy, dir.path())?;
        assert_eq!(prices(&dir.path().join("land-2099"), "land")?, [3, 1]);
        Ok(())
    }
}
