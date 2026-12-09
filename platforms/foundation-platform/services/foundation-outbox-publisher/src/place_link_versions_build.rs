//! The publisher's build of root ADR-0646's first slice: `build-place-link-versions`.
//!
//! `DuckDB` inside the publisher places every building register title in the three steps
//! (`foundation_publisher_silver::place_link_stage`): the hub's own PNU, the bridge read as of the
//! title's own date, and the titles of each place id read through the links alone. The publisher
//! appends the keys whose digest changed to `gold.place_link` and `gold.place_building_panel`, one
//! commit a table, as the place-id release does (`place_id_versions_build`).
//!
//! It is a shadow: no reader serves either table yet. `FOUNDATION_PLATFORM_GOLD_VERSIONS_SIDO`
//! narrows a run to one 시도 (the titles whose own code lies in it), the first run on real data
//! before the nation; its rows of other 시도 stay. Its lane starts when an input moves, so every run
//! places every title it reads again and appends only what changed; a run that changed nothing
//! commits nothing. The report is the links of each 시도 by method and by reason.

use std::{collections::BTreeMap, path::Path, time::Instant};

use anyhow::Context;
use foundation_publisher_core::{
    lakehouse_catalog::CatalogSettings, lakehouse_data_commit::LakehouseDataCommitter,
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    kind_versions_stage::ensure_no_commit_tables,
    parcel_nearby_stage::{NearbyPins, Source},
    place_link_stage::{self as stage, BRIDGE_SOURCE, REGISTRY_SOURCE, SOURCE, TITLE_SOURCE},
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
use crate::gold_versions_support::{contract, write_summary};
use foundation_shared_kernel::settings;

const LINK: &str = "gold.place_link";
const PANEL: &str = "gold.place_building_panel";
const JOB: &str = "build-place-link-versions";
const SUMMARY_ENV: &str = "FOUNDATION_PLATFORM_GOLD_VERSIONS_SUMMARY";
/// One 시도 (two digits) to place, else the nation.
const SIDO_ENV: &str = "FOUNDATION_PLATFORM_GOLD_VERSIONS_SIDO";
/// The commit property that records the 시도 a run placed (`all` for the nation).
const SIDO_PROPERTY: &str = "foundation.place-link-sido";

/// `built` from the links of one 시도. `row_digest` (root ADR-0564 §2) is the SHA-256 of `to_json`
/// of the content, without the run's stamp.
const LINK_BUILT_SQL: &str = "CREATE OR REPLACE TABLE built AS \
    SELECT source, scope, row_key, vintage_date, source_pnu, place_id, method, method_kind, \
      method_version, unresolved_reason, rules_version, \
      CAST('@published_at_utc@' AS TIMESTAMPTZ) AS published_at_utc, \
      sha256(to_json({'source': source, 'scope': scope, 'row_key': row_key, \
        'vintage_date': vintage_date, 'source_pnu': source_pnu, 'place_id': place_id, \
        'method': method, 'method_kind': method_kind, 'method_version': method_version, \
        'unresolved_reason': unresolved_reason, 'rules_version': rules_version})::VARCHAR) AS row_digest \
    FROM link_rows WHERE @range@;";

/// `built` from the panel rows of one 시도, as [`LINK_BUILT_SQL`].
const PANEL_BUILT_SQL: &str = "CREATE OR REPLACE TABLE built AS \
    SELECT scope, place_id, title_count, buildings_json, \
      CAST('@published_at_utc@' AS TIMESTAMPTZ) AS published_at_utc, \
      sha256(to_json({'scope': scope, 'place_id': place_id, 'title_count': title_count, \
        'buildings_json': buildings_json})::VARCHAR) AS row_digest \
    FROM panel_rows WHERE @range@;";

/// One versions table's plan: its contract, head, base and the diff so far.
struct Table {
    versions: &'static LakehouseTableContract,
    built_sql: &'static str,
    /// The keys of one 시도 (`@scope@`), as a predicate on the table's columns.
    range: &'static str,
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
        }
    }

    fn version_seq(&self) -> i64 {
        self.base.as_ref().map_or(1, |base| base.version_seq + 1)
    }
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
    let published_at_utc = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    // The catalog as the run's environment names it: on AWS the lane's Lakekeeper client.
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let committer = LakehouseDataCommitter::from_env().await?;

    // Plan: the inputs at their heads.
    let versions::Planned { pins, .. } = versions::planned_inputs(
        &catalog,
        LINK,
        LINK,
        &[TITLE_SOURCE, BRIDGE_SOURCE, REGISTRY_SOURCE],
        String::new(),
    )
    .await?;
    let code = stage::code_version();
    let methods = stage::place_methods()?;
    let mut tables = Vec::new();
    let mut created = Vec::new();
    let mut shapes = Vec::new();
    for (name, built_sql, range) in [
        (
            LINK,
            LINK_BUILT_SQL,
            "source = '@source@' AND scope = '@scope@'",
        ),
        (PANEL, PANEL_BUILT_SQL, "scope = '@scope@'"),
    ] {
        let versions_contract = contract(name)?;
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
        shapes.push(committer.table_shape(name).await?);
        tables.push(Table {
            versions: versions_contract,
            built_sql,
            range,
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

    // Compute: read once, place every title, then diff one 시도 at a time.
    let work = Path::new(&summary_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let duck = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let memory_limit = duck.memory_limit_bytes()?;
    let connection = duck.connection();
    connection.execute_batch("SET preserve_insertion_order = false;")?;
    let new_pins = NearbyPins(pins.clone());
    let source = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins: &new_pins,
    };
    let loaded = stage::load_inputs(connection, &source, sido.as_deref())?;
    stage::place(connection, &methods)?;
    stage::panel(connection)?;
    let counts = stage::link_counts(connection)?;
    let mut scopes = stage::scopes(connection)?;
    if let Some(sido) = &sido {
        // A 시도 with no title left still diffs: its rows of an earlier run are removed.
        if !scopes.contains(sido) {
            scopes.push(sido.clone());
        }
    }
    let runs: Vec<String> = tables
        .iter()
        .map(|table| {
            versions::run_id(
                table.versions.table_name,
                &pins,
                &code,
                sido.as_deref().unwrap_or("all"),
            )
        })
        .collect();
    for scope in &scopes {
        for (table, (run, shape)) in tables.iter_mut().zip(runs.iter().zip(&shapes)) {
            let range = table
                .range
                .replace("@source@", SOURCE)
                .replace("@scope@", scope);
            connection.execute_batch(
                &table
                    .built_sql
                    .replace("@published_at_utc@", &published_at_utc)
                    .replace("@range@", &range),
            )?;
            ensure_no_commit_tables(connection)?;
            let commit = table.commit(&published_at_utc);
            let diff = versions::diff(connection, &commit, &range)?;
            let digests = versions::digests(connection, &commit)?;
            let files = versions::stage(&duck, shape, run, table.versions)?;
            table.diff += diff;
            table.digests += digests;
            table.files.extend(files);
        }
    }
    println!(
        "gold-versions {LINK} {PANEL} placed {} titles of {} sido in {:.1}s (memory peak {:?} bytes)",
        loaded.titles,
        scopes.len(),
        started.elapsed().as_secs_f64(),
        process_memory::cgroup_peak_bytes()
    );
    // The counts by method and by reason, one line a 시도: the run's log is what a reader without
    // the catalog sees (root ADR-0648's logs-query), and the summary file stays with the lane.
    for (scope, by) in &counts {
        let parts: Vec<String> = by.iter().map(|(name, n)| format!("{name}={n}")).collect();
        println!(
            "gold-versions {LINK} links sido={scope} {}",
            parts.join(" ")
        );
    }
    println!(
        "gold-versions {LINK} loaded {}",
        serde_json::to_string(&loaded)?
    );
    let report = json!({
        "sido": sido.as_deref().unwrap_or("all"), "loaded": loaded, "links_by_sido": counts,
        "pins": pins, "code_version": code, "rules_version": stage::rules_version(&methods),
    });
    if tables.iter().all(|table| table.diff.keys() == 0) {
        drop(duck);
        write_summary(
            &summary_path,
            &json!({
                "job": JOB, "engine": "duckdb", "table": LINK, "tables": [LINK, PANEL],
                "outcome": "unchanged", "created_tables": created, "report": report,
                "seconds": started.elapsed().as_secs_f64(),
            }),
        )?;
        println!("gold-versions {LINK} {PANEL} nothing to do: no link or panel row changed");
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
                versions::pins_property(&pins)?,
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
        ]);
        let snapshot =
            versions::append(&committer, &catalog, &commit, &table.files, run, properties).await?;
        let tags = versions::pin(&catalog, commit.table, snapshot, &pins).await?;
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
            "job": JOB, "engine": "duckdb", "table": LINK, "tables": [LINK, PANEL],
            "outcome": "committed", "created_tables": created, "report": report,
            "committed": committed, "duckdb_memory_limit_bytes": memory_limit,
            "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
            "seconds": started.elapsed().as_secs_f64(),
        }),
    )?;
    Ok(())
}
