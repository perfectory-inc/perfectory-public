//! The publisher's build of the place links: `build-place-link-versions`.
//!
//! `DuckDB` inside the publisher places the rows of each source the method list names
//! (`place_sources`, `foundation_publisher_silver::place_link_stage`) in the three steps: the
//! source's own PNU by its recipe, the bridge read as of the row's own date, and the source's
//! documents of each place id read through the links alone. One engine places every source; no
//! source has code of its own. The publisher appends the keys whose digest changed to
//! `gold.place_link` and to each source's panel, one commit a table, as the place-id release does
//! (`place_id_versions_build`).
//!
//! Its lane is cut into one slice a source (`config/aws-platform.contract.json`, the lane's
//! `slices`): Dagster asks for the slices whose own source table, shared input (the bridge, the
//! registry) or own code changed, and names them in `FOUNDATION_PLATFORM_GOLD_VERSIONS_SELECTED_SLICES`
//! when it asks for some of them only; the build places only those, diffs only their rows, and
//! records the other sources' inputs as their last build read them. A run that changed nothing
//! commits nothing. `FOUNDATION_PLATFORM_GOLD_VERSIONS_SIDO` narrows a run to one 시도. It is a
//! shadow: no reader serves these tables yet. The report is each source's links of each 시도 by
//! method and by reason.

use std::{collections::BTreeMap, path::Path, time::Instant};

use anyhow::{ensure, Context};
use foundation_publisher_core::{
    code_change,
    lakehouse_catalog::CatalogSettings,
    lakehouse_data_commit::{LakehouseDataCommitter, TableShape},
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    kind_versions_stage::ensure_no_commit_tables,
    parcel_nearby_stage::{NearbyPins, Source},
    place_link_stage::{self as stage, PlaceSource, BRIDGE_SOURCE, REGISTRY_SOURCE},
    process_memory,
};
use lakehouse_domain::{
    LakehouseTableContract, GOLD_VERSIONS_REMOVAL_COLUMN, GOLD_VERSION_SEQ_COLUMN,
};
use serde_json::json;

use crate::gold_versions_commit::{
    self as versions, Base, Commit, Diff, Digests, CODE_VERSION_PROPERTY, CURRENT_RECORDS_PROPERTY,
    FINGERPRINT_PROPERTY, KEYS_CHANGED_PROPERTY, SOURCE_SNAPSHOTS_PROPERTY, VERSION_SEQ_PROPERTY,
};
use crate::gold_versions_support::{contract, held, write_summary};
use foundation_shared_kernel::settings;

const LINK: lakehouse_domain::TableName = lakehouse_domain::GOLD_PLACE_LINK.table_name;
const JOB: &str = "build-place-link-versions";
const SUMMARY_ENV: &str = foundation_shared_kernel::settings::names::GOLD_VERSIONS_SUMMARY;
/// One 시도 (two digits) to place, else the nation.
const SIDO_ENV: &str = "FOUNDATION_PLATFORM_GOLD_VERSIONS_SIDO";
/// The sources to place, by name, comma-separated (the slices Dagster asked for), else all.
const SELECTED_ENV: &str = "FOUNDATION_PLATFORM_GOLD_VERSIONS_SELECTED_SLICES";
/// The commit property that records the 시도 a run placed (`all` for the nation).
const SIDO_PROPERTY: &str = "foundation.place-link-sido";
/// The commit property that records the sources a run placed, comma-separated.
const SOURCES_PROPERTY: &str = "foundation.place-link-sources";
/// The columns of a versions table that are no content of a row a panel builds.
const STAMPS: [&str; 4] = [
    "published_at_utc",
    "row_digest",
    GOLD_VERSION_SEQ_COLUMN,
    GOLD_VERSIONS_REMOVAL_COLUMN,
];

/// `built` from the links of one source in one 시도. `row_digest` is the SHA-256
/// of `to_json` of the content, without the run's stamp.
const LINK_BUILT_SQL: &str = "CREATE OR REPLACE TABLE built AS \
    SELECT source, scope, row_key, vintage_date, source_pnu, place_id, method, method_kind, \
      method_version, unresolved_reason, rules_version, \
      CAST('@published_at_utc@' AS TIMESTAMPTZ) AS published_at_utc, \
      sha256(to_json({'source': source, 'scope': scope, 'row_key': row_key, \
        'vintage_date': vintage_date, 'source_pnu': source_pnu, 'place_id': place_id, \
        'method': method, 'method_kind': method_kind, 'method_version': method_version, \
        'unresolved_reason': unresolved_reason, 'rules_version': rules_version})::VARCHAR) AS row_digest \
    FROM link_rows WHERE @range@;";

/// `built` from the panel rows (`stage::panel`) of a panel table, as [`LINK_BUILT_SQL`], and the
/// range of one source in one 시도: a panel's content columns are `scope`, `source` when several
/// sources share it, `place_id`, the count of the documents and the documents, in that order.
fn panel_sql(versions: &LakehouseTableContract) -> anyhow::Result<(String, &'static str)> {
    let names: Vec<&str> = versions
        .columns
        .iter()
        .map(|column| column.name)
        .filter(|name| !STAMPS.contains(name))
        .collect();
    let shared = names.get(1) == Some(&"source");
    let keys: &[&str] = if shared {
        &["scope", "source", "place_id"]
    } else {
        &["scope", "place_id"]
    };
    ensure!(
        names.len() == keys.len() + 2 && names.starts_with(keys),
        "{} is no panel: its columns are {names:?}",
        versions.table_name
    );
    let (count, documents) = (names[keys.len()], names[keys.len() + 1]);
    let listed = keys.join(", ");
    let content = keys
        .iter()
        .map(|key| format!("'{key}': {key}, "))
        .collect::<String>();
    let sql = format!(
        "CREATE OR REPLACE TABLE built AS \
         SELECT {listed}, row_count AS {count}, documents_json AS {documents}, \
           CAST('@published_at_utc@' AS TIMESTAMPTZ) AS published_at_utc, \
           sha256(to_json({{{content}'{count}': row_count, '{documents}': documents_json}})::VARCHAR) \
             AS row_digest \
         FROM panel_rows WHERE @range@;"
    );
    let range = if shared {
        "source = '@source@' AND scope = '@scope@'"
    } else {
        "scope = '@scope@'"
    };
    Ok((sql, range))
}

/// The sources `chosen` names (comma-separated), in the list's order; all with none.
fn selected(all: Vec<PlaceSource>, chosen: Option<&str>) -> anyhow::Result<Vec<PlaceSource>> {
    let Some(chosen) = chosen else {
        return Ok(all);
    };
    let names: Vec<&str> = chosen
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .collect();
    for name in &names {
        ensure!(
            all.iter().any(|source| source.source == *name),
            "{name} is no place source of the method list"
        );
    }
    ensure!(!names.is_empty(), "{SELECTED_ENV} names no source");
    Ok(all
        .into_iter()
        .filter(|source| names.contains(&source.source.as_str()))
        .collect())
}

/// The pins a commit records: `pins` (what this run read), and the inputs of the sources it did not
/// place as `base` recorded them, since their rows are still built from those.
fn recorded(
    base: Option<&Base>,
    pins: &BTreeMap<String, i64>,
    unplaced: &[&str],
) -> BTreeMap<String, i64> {
    let mut all = pins.clone();
    for input in unplaced {
        if let Some(snapshot) = base.and_then(|base| base.pins.get(*input)) {
            all.entry((*input).to_owned()).or_insert(*snapshot);
        }
    }
    all
}

/// One versions table's plan: its contract, head, base and the diff so far.
struct Table {
    versions: &'static LakehouseTableContract,
    built_sql: String,
    /// The keys of one source (`@source@`) in one 시도 (`@scope@`), as a predicate on its columns.
    range: &'static str,
    /// The pins its commit records ([`recorded`]).
    pins: BTreeMap<String, i64>,
    head: Option<i64>,
    base: Option<Base>,
    content_columns: Vec<&'static str>,
    diff: Diff,
    digests: Digests,
    files: Vec<foundation_publisher_core::lakehouse_data_commit::StagedFile>,
}

impl Table {
    fn commit(&self, published_at_utc: &str) -> Commit<'_> {
        Commit {
            table: self.versions.table_name,
            versions: self.versions,
            content_columns: self.content_columns.clone(),
            head: self.head,
            base: self.base.clone(),
            version_seq: self.version_seq(),
            source_snapshot_id: String::new(),
            published_at_utc: published_at_utc.to_owned(),
            appended_columns: None,
        }
    }

    fn version_seq(&self) -> i64 {
        self.base.as_ref().map_or(1, |base| base.version_seq + 1)
    }
}

/// One part of one source to place: where the run reads, which rows, the methods and its instant.
struct Placing<'a> {
    read: &'a Source<'a>,
    part: stage::Part<'a>,
    source: &'a PlaceSource,
    methods: &'a [stage::PlaceMethod],
    published_at_utc: &'a str,
}

/// The run's report of each source: what it read, and its links of each 시도 by method and reason.
type Report<'a> = (
    &'a mut BTreeMap<String, stage::Loaded>,
    &'a mut BTreeMap<String, BTreeMap<String, BTreeMap<String, u64>>>,
);

/// Places one part of one source (steps 1 to 3), diffs the links and panel rows of each 시도 it
/// holds against the tables' bases and stages them, and adds what it read and counted to `report`.
fn place_part(
    duck: &DuckDbParquetStage,
    placing: Placing<'_>,
    tables: &mut [Table],
    (runs, shapes): (&[String], &[TableShape]),
    (loaded, counts): Report<'_>,
) -> anyhow::Result<()> {
    let Placing {
        read,
        part,
        source,
        methods,
        published_at_utc,
    } = placing;
    let connection = duck.connection();
    *loaded.entry(source.source.clone()).or_default() +=
        stage::load_source(connection, read, part, source)?;
    stage::place(connection, methods, source)?;
    stage::panel(connection, source)?;
    counts
        .entry(source.source.clone())
        .or_default()
        .extend(stage::link_counts(connection)?);
    let mut scopes = stage::scopes(connection)?;
    if let stage::Part::Sido(sido) = part {
        // A 시도 with no row left still diffs: its rows of an earlier run are removed.
        if !scopes.iter().any(|scope| scope == sido) {
            scopes.push(sido.to_owned());
        }
    }
    for scope in &scopes {
        for ((table, run), shape) in tables.iter_mut().zip(runs).zip(shapes) {
            let name = table.versions.table_name.as_str();
            if name != LINK && name != source.panel {
                continue;
            }
            let range = table
                .range
                .replace("@source@", &source.source)
                .replace("@scope@", scope);
            connection.execute_batch(
                &table
                    .built_sql
                    .replace("@published_at_utc@", published_at_utc)
                    .replace("@range@", &range),
            )?;
            ensure_no_commit_tables(connection)?;
            let commit = table.commit(published_at_utc);
            let diff = versions::diff(connection, &commit, &range)?;
            let digests = versions::digests(connection, &commit)?;
            let files = versions::stage(duck, shape, run, table.versions)?;
            table.diff += diff;
            table.digests += digests;
            table.files.extend(files);
        }
    }
    Ok(())
}

/// Builds and appends the changed links and panel rows; an input with no snapshot yet makes the run
/// wait, says which in its summary, and its lane reports it not ready (`gold_versions_lane`).
pub(crate) async fn run() -> anyhow::Result<()> {
    match build().await {
        Err(error) => match error.downcast_ref::<versions::InputNotReady>() {
            Some(waiting) => {
                write_summary(
                    &settings::required(SUMMARY_ENV)?,
                    &json!({"job": JOB, "table": LINK, "outcome": "waiting",
                            "waiting_for": waiting.0}),
                )?;
                println!("gold-versions {LINK} waiting: {waiting}");
                Ok(())
            }
            None => Err(error),
        },
        built => built,
    }
}

#[allow(clippy::too_many_lines)]
async fn build() -> anyhow::Result<()> {
    let started = Instant::now();
    let summary_path = settings::required(SUMMARY_ENV)?;
    let sido = settings::one(SIDO_ENV)?;
    let declared = stage::place_sources()?;
    let sources = selected(declared.clone(), settings::one(SELECTED_ENV)?.as_deref())?;
    let names: Vec<&str> = sources
        .iter()
        .map(|source| source.source.as_str())
        .collect();
    let unplaced: Vec<&str> = declared
        .iter()
        .filter(|source| !names.contains(&source.source.as_str()))
        .map(|source| source.table.as_str())
        .collect();
    let published_at_utc = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    // The catalog as the run's environment names it: on AWS the lane's Lakekeeper client.
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let committer = LakehouseDataCommitter::from_env().await?;

    // Plan: the shared inputs and the placed sources' tables at their heads.
    let mut inputs = vec![BRIDGE_SOURCE.as_str(), REGISTRY_SOURCE.as_str()];
    inputs.extend(sources.iter().map(|source| source.table.as_str()));
    let versions::Planned { pins, .. } = versions::planned_inputs(
        &catalog,
        LINK.as_str(),
        LINK.as_str(),
        &inputs,
        String::new(),
    )
    .await?;
    let mut table_names = vec![LINK];
    for source in &sources {
        if !table_names
            .contains(&foundation_publisher_core::lakehouse_catalog::contract_table(&source.panel)?)
        {
            table_names
                .push(foundation_publisher_core::lakehouse_catalog::contract_table(&source.panel)?);
        }
    }
    let currents = match versions::current_pins(&catalog, &pins).await? {
        Ok(currents) => currents,
        Err(why) => {
            let written = Some(&committer);
            return held(written, &table_names, &summary_path, JOB, LINK, &why).await;
        }
    };
    let code = crate::gold_versions_commit::code_version()?;
    let methods = stage::place_methods()?;
    let label = format!("{}:{}", sido.as_deref().unwrap_or("all"), names.join(","));
    let mut tables = Vec::new();
    let mut created = Vec::new();
    let mut shapes = Vec::new();
    let mut runs = Vec::new();
    for name in table_names {
        let versions_contract = contract(name.as_str())?;
        let (built_sql, range) = if name == LINK {
            (
                LINK_BUILT_SQL.to_owned(),
                "source = '@source@' AND scope = '@scope@'",
            )
        } else {
            panel_sql(versions_contract)?
        };
        if committer.create_table_if_absent(versions_contract).await? {
            created.push(name);
        }
        let history = catalog
            .load_main_snapshot_history(name)
            .await?
            .with_context(|| format!("{name} does not exist after its creation"))?;
        let base = versions::base(&history)?;
        // Mends the tags a run that died between its commit and its tags left (as every lane).
        if let Some(base) = &base {
            versions::pin(&catalog, name, base.snapshot_id, &base.pins).await?;
        }
        let table_pins = recorded(base.as_ref(), &pins, &unplaced);
        runs.push(versions::run_id(name, &table_pins, &code, &label));
        shapes.push(committer.table_shape(name).await?);
        tables.push(Table {
            versions: versions_contract,
            built_sql,
            range,
            pins: table_pins,
            head: history.first().map(|snapshot| snapshot.snapshot_id),
            base,
            content_columns: versions_contract
                .columns
                .iter()
                .map(|column| column.name)
                .filter(|name| {
                    ![GOLD_VERSION_SEQ_COLUMN, GOLD_VERSIONS_REMOVAL_COLUMN].contains(name)
                })
                .collect(),
            diff: Diff::default(),
            digests: Digests::default(),
            files: Vec::new(),
        });
    }

    // Compute: read the shared inputs once, then place one source after the other and diff its
    // rows one 시도 at a time.
    let work = Path::new(&summary_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let duck = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let memory_limit = duck.memory_limit_bytes()?;
    let connection = duck.connection();
    foundation_publisher_silver::duckdb_parquet_stage::any_order(connection)?;
    let new_pins = NearbyPins(pins.clone().into_iter().chain(currents).collect());
    let read = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins: &new_pins,
    };
    let shared = stage::load_shared(connection, &read, sido.as_deref())?;
    let mut loaded = BTreeMap::new();
    let mut counts = BTreeMap::new();
    let mut rules = BTreeMap::new();
    for source in &sources {
        rules.insert(
            source.source.clone(),
            stage::rules_version(&methods, &source.recipe),
        );
        // A national run reads a source whose keys each lie in one 시도 one part at a time
        // (stage::Part).
        let found = match &sido {
            Some(_) => None,
            None => stage::parts(connection, &read, source)?,
        };
        let parts: Vec<stage::Part<'_>> = match (&sido, &found) {
            (Some(sido), _) => vec![stage::Part::Sido(sido)],
            (None, None) => vec![stage::Part::Nation],
            (None, Some((sidos, other))) => sidos
                .iter()
                .map(|sido| stage::Part::Sido(sido))
                .chain(other.then_some(stage::Part::NoSido))
                .collect(),
        };
        for part in parts {
            place_part(
                &duck,
                Placing {
                    read: &read,
                    part,
                    source,
                    methods: &methods,
                    published_at_utc: &published_at_utc,
                },
                &mut tables,
                (&runs, &shapes),
                (&mut loaded, &mut counts),
            )?;
        }
        stage::release_nation(duck.connection(), source)?;
    }
    println!(
        "gold-versions {LINK} placed {} in {:.1}s (memory peak {:?} bytes)",
        names.join(","),
        started.elapsed().as_secs_f64(),
        process_memory::cgroup_peak_bytes()
    );
    // Each source's counts by method and by reason, one line a 시도, and its placed share: the
    // run's log is what a reader without the catalog sees (the logs-query), and the
    // summary file stays with the lane.
    for (source, by_scope) in &counts {
        let (mut rows, mut placed) = (0_u64, 0_u64);
        for (scope, by) in by_scope {
            let parts: Vec<String> = by.iter().map(|(name, n)| format!("{name}={n}")).collect();
            println!(
                "gold-versions {LINK} links source={source} sido={scope} {}",
                parts.join(" ")
            );
            for (name, n) in by {
                rows += n;
                if name.starts_with("method:") {
                    placed += n;
                }
            }
        }
        #[allow(clippy::cast_precision_loss)]
        let share = if rows == 0 {
            0.0
        } else {
            100.0 * placed as f64 / rows as f64
        };
        println!(
            "gold-versions {LINK} placed source={source} rows={rows} placed={placed} share={share:.2}%"
        );
    }
    println!(
        "gold-versions {LINK} loaded {} shared {}",
        serde_json::to_string(&loaded)?,
        serde_json::to_string(&shared)?
    );
    let report = json!({
        "sido": sido.as_deref().unwrap_or("all"), "sources": names, "shared": shared,
        "loaded": loaded, "links_by_source_and_sido": counts, "pins": pins, "code_version": code,
        "rules_versions": rules,
    });
    let table_list: Vec<&str> = tables
        .iter()
        .map(|table| table.versions.table_name.as_str())
        .collect();
    if tables.iter().all(|table| table.diff.keys() == 0) {
        drop(duck);
        write_summary(
            &summary_path,
            &json!({
                "job": JOB, "engine": "duckdb", "table": LINK, "tables": table_list,
                "slices": names, "outcome": "unchanged", "created_tables": created,
                "report": report, "seconds": started.elapsed().as_secs_f64(),
                // Every run places its slices whole, so one under a new code version rebuilt them.
                code_change::REBUILT_UNDER: code_change::rebuild()?,
            }),
        )?;
        println!("gold-versions {LINK} nothing to do: no link or panel row changed");
        return Ok(());
    }

    // Commit, one table after the other.
    let mut committed = Vec::new();
    for (table, run) in tables.iter().zip(&runs) {
        let commit = table.commit(&published_at_utc);
        let (fingerprint, current_records) =
            versions::after_digests(&commit, &table.diff, table.digests)?;
        let properties = BTreeMap::from([
            (
                VERSION_SEQ_PROPERTY.to_owned(),
                table.version_seq().to_string(),
            ),
            (
                CURRENT_RECORDS_PROPERTY.to_owned(),
                current_records.to_string(),
            ),
            (
                FINGERPRINT_PROPERTY.to_owned(),
                versions::fingerprint_text(fingerprint),
            ),
            (
                SOURCE_SNAPSHOTS_PROPERTY.to_owned(),
                versions::pins_property(&table.pins)?,
            ),
            (
                KEYS_CHANGED_PROPERTY.to_owned(),
                table.diff.keys().to_string(),
            ),
            (CODE_VERSION_PROPERTY.to_owned(), code.clone()),
            (
                SIDO_PROPERTY.to_owned(),
                sido.clone().unwrap_or_else(|| "all".to_owned()),
            ),
            (SOURCES_PROPERTY.to_owned(), names.join(",")),
        ]);
        let snapshot = versions::append(
            &committer,
            &catalog,
            &commit,
            &table.files,
            run,
            properties,
            &table.diff,
        )
        .await?;
        let tags = versions::pin(&catalog, commit.table, snapshot, &table.pins).await?;
        println!(
            "committed {}: snapshot {snapshot} version_seq={} keys_changed={} (added {}, changed {}, \
             removed {}) current_records={current_records}",
            commit.table,
            commit.version_seq,
            table.diff.keys(),
            table.diff.added,
            table.diff.changed,
            table.diff.removed
        );
        committed.push(json!({
            "table": commit.table, "snapshot_id": snapshot, "parent_snapshot_id": table.head,
            "version_seq": commit.version_seq, "run": run, "diff": table.diff,
            "current_records": current_records,
            "content_fingerprint": versions::fingerprint_text(fingerprint),
            "files": table.files.len(), "tags": tags,
        }));
    }
    drop(duck);
    write_summary(
        &summary_path,
        &json!({
            "job": JOB, "engine": "duckdb", "table": LINK, "tables": table_list, "slices": names,
            "outcome": "committed", "created_tables": created, "report": report,
            "committed": committed, "duckdb_memory_limit_bytes": memory_limit,
            "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
            "seconds": started.elapsed().as_secs_f64(),
        }),
    )?;
    Ok(())
}
