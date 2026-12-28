//! The publisher's build of the place-id release as tables of appended row versions:
//! `build-place-id-versions`.
//!
//! `DuckDB` inside the publisher computes both units of the registry and the bridge
//! (`foundation_publisher_silver::place_id_release_stage`): the parcel unit from
//! `silver.parcel_registry` as of the served edition, one region after another over one read; the
//! admin unit from the snapshots of `silver.administrative_boundary`; both with the legal-dong
//! code crosswalk read from `silver.legal_dong_code_current` (SSOT item 1). The publisher appends
//! the keys that changed to each versions table (`gold_versions_commit`, keyed as the replaced tables
//! and partitioned by (unit, scope)), the three in one catalog commit: a reader finds the whole
//! release or the one before it.
//! A third table holds every number a parcel standing today has had (`gold.place_number`, by PNU):
//! the parcel lane bakes its index of numbers from it.
//! No Spark session.
//!
//! A unit is rebuilt when one of its inputs, the served edition or the code moved. The parcel unit
//! reads its registry whole: an id's region is the 시도 of its first row, whichever 시도 its later
//! rows are in (the Spark job read it whole once a region). A region no registry row names is not
//! diffed, so its rows stay, as the Spark job never rewrites a region it does not read. No
//! changelog is built: only the Spark Golds read the old one, and they and the Spark release were
//! deleted (W146; host retirement B2, 2026-12-15).
//!
//! The tables took the replaced Golds' names in the Lakekeeper catalog (B5 of
//! the Basin move): the build is no shadow and reads its inputs at their
//! heads (`gold_versions_commit::planned_inputs`), through the catalog its environment names (on
//! AWS the lane's Lakekeeper client). An input with no snapshot yet makes the run wait.
//!
//! Of the commit bounds it keeps one row per key (the diff) and the registry's statuses;
//! it has no floor on lost rows, as an id is never removed from the registry and the Spark job had
//! none. It has one on numbers: none the last release answers may be lost, or answer another place
//! with no reason on record ([`ensure_numbers_kept`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

use anyhow::{ensure, Context};
use foundation_publisher_core::{
    code_change,
    lakehouse_catalog::CatalogSettings,
    lakehouse_data_commit::{LakehouseDataCommitter, TableShape},
};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{in_any_order, DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    kind_versions_stage::ensure_no_commit_tables,
    parcel_nearby_stage::{NearbyPins, Source},
    parcel_registry_stage::{self as registry_stage, BOUNDARY_TABLE},
    place_id_release_stage::{
        self as release, ADMIN_SOURCE, ADMIN_UNIT, CODE_CURRENT_SOURCE, HISTORY_SOURCE,
        LEDGER_SOURCE, LINEAGE_RUN_SOURCE, LINEAGE_SOURCE, PARCEL_UNIT, REGISTRY_SOURCE,
    },
    process_memory,
};
use lakehouse_domain::{
    LakehouseTableContract, GOLD_VERSIONS_REMOVAL_COLUMN, GOLD_VERSION_SEQ_COLUMN,
};
use lakehouse_infrastructure::IcebergSnapshotSummary;
use serde_json::{json, Value};

use crate::{
    gold_versions_commit::{
        self as versions, Base, Commit, Diff, Digests, CODE_VERSION_PROPERTY,
        CURRENT_RECORDS_PROPERTY, FINGERPRINT_PROPERTY, KEYS_CHANGED_PROPERTY,
        SERVED_EDITION_PROPERTY, SOURCE_SNAPSHOTS_PROPERTY, VERSION_SEQ_PROPERTY,
    },
    gold_versions_support::{contract, held, max_row_loss_fraction_of, write_summary},
};
use foundation_shared_kernel::settings;

const REGISTRY: lakehouse_domain::TableName = lakehouse_domain::GOLD_PLACE_ID_REGISTRY.table_name;
const BRIDGE: lakehouse_domain::TableName = lakehouse_domain::GOLD_PLACE_ID_BRIDGE.table_name;
const NUMBER: lakehouse_domain::TableName = lakehouse_domain::GOLD_PLACE_NUMBER.table_name;
const JOB: &str = "build-place-id-versions";
const SUMMARY_ENV: &str = foundation_shared_kernel::settings::names::GOLD_VERSIONS_SUMMARY;
// The summary's `table` is the registry (the takeover check reads one table a run,
// `gold_takeover_check.declared`); `tables` names the three.

/// `built` from the registry rows of one region or unit. `release_id` is the run's (`<unit>-` and
/// the version), a stamp neither the digest nor the verdict reads; `row_digest` (the column the
/// versions table adds) is the SHA-256 of `to_json` of the content. A row with no last point digests as it did before
/// those columns, so only the parcels that ended are new versions.
const REGISTRY_BUILT_SQL: &str = "CREATE OR REPLACE TABLE built AS \
    SELECT unit, scope, place_id, status, current_code, redirect_to, last_lon, last_lat, now_at, \
      unit || '-@release@' AS release_id, CAST('@published_at_utc@' AS TIMESTAMPTZ) AS published_at_utc, \
      CASE WHEN last_lon IS NULL THEN \
        sha256(to_json({'unit': unit, 'scope': scope, 'place_id': place_id, 'status': status, \
          'current_code': current_code, 'redirect_to': redirect_to})::VARCHAR) \
      ELSE sha256(to_json({'unit': unit, 'scope': scope, 'place_id': place_id, 'status': status, \
          'current_code': current_code, 'redirect_to': redirect_to, 'last_lon': last_lon, \
          'last_lat': last_lat, 'now_at': now_at})::VARCHAR) END AS row_digest \
    FROM built_registry;";

/// `built` from the bridge rows of one region or unit, as [`REGISTRY_BUILT_SQL`]. A line with no
/// method (a period the registry gave) digests as it did before the column, so
/// only the lines a code change touched are new versions.
const BRIDGE_BUILT_SQL: &str = "CREATE OR REPLACE TABLE built AS \
    SELECT unit, scope, place_id, code, valid_from, valid_to, method, \
      unit || '-@release@' AS release_id, CAST('@published_at_utc@' AS TIMESTAMPTZ) AS published_at_utc, \
      CASE WHEN method IS NULL THEN \
        sha256(to_json({'unit': unit, 'scope': scope, 'place_id': place_id, 'code': code, \
          'valid_from': valid_from, 'valid_to': valid_to})::VARCHAR) \
      ELSE sha256(to_json({'unit': unit, 'scope': scope, 'place_id': place_id, 'code': code, \
          'valid_from': valid_from, 'valid_to': valid_to, 'method': method})::VARCHAR) END AS row_digest \
    FROM built_bridge;";

/// `built` from the numbers of one 시도, as [`REGISTRY_BUILT_SQL`].
const NUMBER_BUILT_SQL: &str = "CREATE OR REPLACE TABLE built AS \
    SELECT pnu, place_id, place_unit, \
      'parcel-@release@' AS release_id, CAST('@published_at_utc@' AS TIMESTAMPTZ) AS published_at_utc, \
      sha256(to_json({'pnu': pnu, 'place_id': place_id, 'place_unit': place_unit})::VARCHAR) AS row_digest \
    FROM built_number;";

/// The registry rows that break the replaced table's gates: a status it has not, or a redirect on an
/// id that is not redirected, or a place standing on the spot of one that did not end.
const GATES_SQL: &str = "SELECT count(*) FROM built_registry \
    WHERE status NOT IN ('current', 'historic', 'redirected') \
       OR (redirect_to IS NOT NULL AND status <> 'redirected') \
       OR (coalesce(last_lon::VARCHAR, last_lat::VARCHAR, now_at) IS NOT NULL AND status <> 'historic')";

/// One versions table's plan: its contract, head, base and the diff so far.
struct Table {
    versions: &'static LakehouseTableContract,
    built_sql: &'static str,
    head: Option<i64>,
    base: Option<Base>,
    /// Its releases `main` still names, newest first: each one's version and served edition.
    releases: Vec<(i64, String)>,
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

    /// Compares this table's rows of the keys `range` names, built in the tables `built_sql` reads,
    /// with its base and stages the ones that changed.
    fn stage(
        &mut self,
        duck: &DuckDbParquetStage,
        (run, shape): (&str, &TableShape),
        published_at_utc: &str,
        range: &str,
    ) -> anyhow::Result<()> {
        let connection = duck.connection();
        let built = self
            .built_sql
            .replace("@release@", &format!("versions-{}", self.version_seq()))
            .replace("@published_at_utc@", published_at_utc);
        let commit = self.commit(published_at_utc);
        let (diff, digests) = in_any_order(connection, || {
            connection.execute_batch(&built)?;
            ensure_no_commit_tables(connection)?;
            Ok((
                versions::diff(connection, &commit, range)?,
                versions::digests(connection, &commit)?,
            ))
        })?;
        let files = versions::stage(duck, shape, run, self.versions)?;
        self.diff += diff;
        self.digests += digests;
        self.files.extend(files);
        Ok(())
    }
}

/// The units a table rebuilds against its base: every unit on a first build or a new code, else the
/// units one of whose inputs moved. The parcel unit reads the parcels for the edition it serves.
fn units_to_rebuild(
    base: Option<&Base>,
    pins: &BTreeMap<String, i64>,
    code: &str,
) -> BTreeSet<&'static str> {
    let every = BTreeSet::from([PARCEL_UNIT, ADMIN_UNIT]);
    let Some(base) = base else {
        return every;
    };
    if code_change::moved(Some(&base.code_version), code) {
        return every;
    }
    let moved = versions::moved(base, pins);
    let mut units = BTreeSet::new();
    if moved.contains(CODE_CURRENT_SOURCE.as_str()) {
        return every;
    }
    // Not the ledger: it moves twice a month and only tells which former numbers another lot was given.
    if [
        REGISTRY_SOURCE,
        BOUNDARY_TABLE,
        LINEAGE_SOURCE,
        LINEAGE_RUN_SOURCE,
    ]
    .iter()
    .any(|input| moved.contains(input.as_str()))
    {
        units.insert(PARCEL_UNIT);
    }
    if moved.contains(ADMIN_SOURCE.as_str()) {
        units.insert(ADMIN_UNIT);
    }
    units
}

/// Builds and appends the changed rows of the registry and the bridge; an input with no snapshot
/// yet makes the run wait, says which in its summary, and its lane reports it not ready
/// (`gold_versions_lane`).
pub(crate) async fn run() -> anyhow::Result<()> {
    match build().await {
        Err(error) => match error.downcast_ref::<versions::InputNotReady>() {
            Some(waiting) => {
                write_summary(
                    &settings::required(SUMMARY_ENV)?,
                    &json!({"job": JOB, "table": REGISTRY, "outcome": "waiting",
                            "waiting_for": waiting.0}),
                )?;
                println!("gold-versions {REGISTRY} waiting: {waiting}");
                Ok(())
            }
            None => Err(error),
        },
        built => built,
    }
}

/// The releases `history` names, newest first: each one's version and the edition it serves.
fn releases(history: &[IcebergSnapshotSummary]) -> Vec<(i64, String)> {
    history
        .iter()
        .filter_map(|snapshot| {
            let of = |key: &str| snapshot.summary.get(key);
            Some((
                of(VERSION_SEQ_PROPERTY)?.parse().ok()?,
                of(SERVED_EDITION_PROPERTY)?.clone(),
            ))
        })
        .collect()
}

/// The release whose numbers the one now built on `served` must keep: the newest of that edition or an
/// earlier one. The newest of all when every one is of a later edition: an edition that goes back is
/// not held to the numbers a later one first drew, unless nothing older is left to hold it to.
fn release_to_keep(releases: &[(i64, String)], served: &str) -> Option<i64> {
    releases
        .iter()
        .find(|(_, edition)| edition.as_str() <= served)
        .or_else(|| releases.first())
        .map(|(version_seq, _)| *version_seq)
}

/// The releases that served a later edition than `served`, whose own places the build now has not.
fn releases_past(releases: &[(i64, String)], served: &str) -> Vec<i64> {
    releases
        .iter()
        .filter(|(_, edition)| edition.as_str() > served)
        .map(|(version_seq, _)| *version_seq)
        .collect()
}

/// Every region the parcels are built for: those of the served edition, and those only an earlier
/// release's rows are of (`held`).
///
/// The latter build nothing, so what that release left is taken back:
/// a release of a later edition had places of a 시도 the served one has not.
fn regions_to_build<'a>(
    built: impl Iterator<Item = &'a String>,
    held: Vec<String>,
) -> BTreeSet<String> {
    built.cloned().chain(held).collect()
}

/// Refuses a build of every unit that leaves rows of `table` it did not compare: no build would
/// answer for them.
fn ensure_every_row_compared(table: &str, held: u64, compared: u64) -> anyhow::Result<()> {
    ensure!(
        held == compared,
        "{table} holds {held} current rows and the build compared {compared}: the others are of no \
         region it builds, and nothing was committed"
    );
    Ok(())
}

/// Refuses the build when a number the last release answers would be lost or answer another place with
/// no reason on record (`release::ensure_numbers_keep_their_places`), or two places hold one
/// (`release::ensure_numbers_have_one_place`).
fn ensure_numbers_kept(
    connection: &foundation_publisher_silver::duckdb::Connection,
    bridge: &Table,
    served: &str,
) -> anyhow::Result<()> {
    release::ensure_numbers_have_one_place(connection)?;
    let (Some(head), Some(version_seq)) = (bridge.head, release_to_keep(&bridge.releases, served))
    else {
        return Ok(());
    };
    release::load_former_lines(
        connection,
        bridge.versions,
        &foundation_publisher_silver::duckdb_parquet_stage::table_at(
            bridge.versions.table_name.as_str(),
            lakehouse_infrastructure::SnapshotPin::head(head),
        )?,
        version_seq,
        &releases_past(&bridge.releases, served),
    )?;
    release::ensure_numbers_keep_their_places(connection)
}

/// The edition this release serves, from the one the last served on
/// ([`registry_stage::served`]): the one place it is chosen. Every reader takes it from the
/// release's commit (`gold_versions_support::served_edition`).
fn choose_edition(
    connection: &foundation_publisher_silver::duckdb::Connection,
    source: &Source<'_>,
    from: Option<&str>,
) -> anyhow::Result<registry_stage::Served> {
    let boundaries = source.of(BOUNDARY_TABLE.as_str())?;
    registry_stage::served(
        connection,
        &source.of(REGISTRY_SOURCE.as_str())?,
        &boundaries,
        from,
        max_row_loss_fraction_of(REGISTRY.as_str())?,
    )
}

#[allow(clippy::too_many_lines)]
async fn build() -> anyhow::Result<()> {
    let started = Instant::now();
    let summary_path = settings::required(SUMMARY_ENV)?;
    let published_at_utc = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    // The catalog as the run's environment names it: on AWS the lane's Lakekeeper client, whose
    // grants decide what it reads and writes.
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let committer = LakehouseDataCommitter::from_env().await?;

    // Plan: the inputs at their heads.
    let versions::Planned { pins, .. } = versions::planned_inputs(
        &catalog,
        REGISTRY.as_str(),
        REGISTRY.as_str(),
        &[
            REGISTRY_SOURCE.as_str(),
            BOUNDARY_TABLE.as_str(),
            ADMIN_SOURCE.as_str(),
            CODE_CURRENT_SOURCE.as_str(),
            LINEAGE_SOURCE.as_str(),
            LINEAGE_RUN_SOURCE.as_str(),
            HISTORY_SOURCE.as_str(),
            LEDGER_SOURCE.as_str(),
        ],
    )
    .await?;
    // The land files are read for a few numbers from their own rows, as the registry reads the ledger: no wait for
    // their current tables.
    let read_current = pins
        .clone()
        .into_iter()
        .filter(|(input, _)| {
            ![HISTORY_SOURCE.as_str(), LEDGER_SOURCE.as_str()].contains(&input.as_str())
        })
        .collect();
    let currents = match versions::current_pins(&catalog, &read_current).await? {
        Ok(currents) => currents,
        Err(why) => {
            let written = [REGISTRY, BRIDGE, NUMBER];
            return held(
                Some(&committer),
                &written,
                &summary_path,
                JOB,
                REGISTRY,
                &why,
            )
            .await;
        }
    };
    let code = crate::gold_versions_commit::code_version()?;
    let mut tables = Vec::new();
    let mut created = Vec::new();
    let mut units = BTreeSet::new();
    let mut shapes = Vec::new();
    for (name, built_sql) in [
        (REGISTRY, REGISTRY_BUILT_SQL),
        (BRIDGE, BRIDGE_BUILT_SQL),
        (NUMBER, NUMBER_BUILT_SQL),
    ] {
        let versions_contract = contract(name.as_str())?;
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
        units.extend(units_to_rebuild(base.as_ref(), &pins, &code));
        shapes.push(committer.table_shape(name).await?);
        tables.push(Table {
            versions: versions_contract,
            built_sql,
            head: history.first().map(|snapshot| snapshot.snapshot_id),
            base,
            releases: releases(&history),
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
    let base_served = tables[0]
        .base
        .as_ref()
        .and_then(|base| base.served_edition.clone());
    if units.is_empty() {
        // A run whose commit stood but whose current tables did not follow it: this one brings them.
        for table in &tables {
            committer.follow_current_of(table.versions).await?;
        }
        write_summary(
            &summary_path,
            &json!({
                "job": JOB, "engine": "duckdb", "table": REGISTRY, "tables": [REGISTRY, BRIDGE, NUMBER],
                "outcome": "unchanged",
                "pins": pins, "served_edition": base_served,
                "seconds": started.elapsed().as_secs_f64(),
            }),
        )?;
        println!("gold-versions {REGISTRY} {BRIDGE} nothing to do: inputs and code are the bases'");
        return Ok(());
    }

    // Compute, one region or unit at a time.
    let work = Path::new(&summary_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let duck = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let memory_limit = duck.memory_limit_bytes()?;
    let connection = duck.connection();
    let new_pins = NearbyPins(pins.clone().into_iter().chain(currents).collect());
    let source = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins: &new_pins,
    };
    release::load_remap(connection, &source)?;
    let (remap, ambiguous) = release::remap_of(connection)?;
    // Neither the registry nor the parcels moved for the admin unit alone: the edition stands, and
    // so does what the last release found of each later one.
    let chosen = match base_served {
        Some(edition) if !units.contains(PARCEL_UNIT) => registry_stage::Served {
            passed_over: registry_stage::editions(
                connection,
                &source.of(BOUNDARY_TABLE.as_str())?,
            )?
            .into_iter()
            .filter(|later| *later > edition)
            .map(|later| (later, "the last release passed it over".to_owned()))
            .collect(),
            edition,
        },
        from => choose_edition(connection, &source, from.as_deref())?,
    };
    for (edition, why) in &chosen.passed_over {
        println!("gold-versions {REGISTRY} passes over the edition {edition}: {why}");
    }
    let served = chosen.edition.clone();
    let runs: Vec<String> = tables
        .iter()
        .map(|table| versions::run_id(table.versions.table_name, &pins, &code, &served))
        .collect();
    let mut steps: Vec<(String, String)> = Vec::new();
    let spool = tempfile::tempdir_in(work).context("no spool directory for the registry")?;
    let mut regions = BTreeMap::new();
    let mut located = None;
    if units.contains(PARCEL_UNIT) {
        let through = registry_stage::editions_through(
            &registry_stage::editions(connection, &source.of(BOUNDARY_TABLE.as_str())?)?,
            &served,
        );
        regions = in_any_order(connection, || {
            release::load_parcel_rows(connection, &source, &through, spool.path())
        })?;
        ensure!(
            !regions.is_empty(),
            "{REGISTRY_SOURCE} holds no row of the served edition {served}: an empty release would \
             erase the served ids"
        );
        let former = in_any_order(connection, || {
            release::load_former_numbers(connection, &source)
        })?;
        println!("gold-versions {BRIDGE} bridges {former} numbers from before the first edition");
        // What the last release found of the ended places holds for its own edition and code.
        if let (Some(head), Some(base)) = (tables[0].head, &tables[0].base) {
            release::load_located(
                connection,
                tables[0].versions,
                &foundation_publisher_silver::duckdb_parquet_stage::table_at(
                    REGISTRY.as_str(),
                    lakehouse_infrastructure::SnapshotPin::head(head),
                )?,
                base.served_edition.as_deref() == Some(served.as_str())
                    && !code_change::moved(Some(&base.code_version), &code),
            )?;
        }
        let ended = in_any_order(connection, || {
            release::locate_ended(connection, &source, &served)
        })?;
        println!(
            "gold-versions {REGISTRY} finds what stands on the spot of {} parcels that ended: {} have no shape, \
             nothing stands on {}",
            ended.places, ended.unplaced, ended.unanswered
        );
        located = Some(ended);
        let mut held = Vec::new();
        for table in tables
            .iter()
            .filter(|table| table.versions.table_name != NUMBER)
        {
            let Some(head) = table.head else { continue };
            held.extend(release::regions_held(
                connection,
                &foundation_publisher_silver::duckdb_parquet_stage::table_at(
                    table.versions.table_name.as_str(),
                    lakehouse_infrastructure::SnapshotPin::head(head),
                )?,
            )?);
        }
        steps.extend(
            regions_to_build(regions.keys(), held)
                .into_iter()
                .map(|scope| {
                    let range = format!("unit = '{PARCEL_UNIT}' AND scope = '{scope}'");
                    (scope, range)
                }),
        );
    }
    if units.contains(ADMIN_UNIT) {
        steps.push((ADMIN_UNIT.to_owned(), format!("unit = '{ADMIN_UNIT}'")));
    }
    release::create_number_lines(connection)?;
    let mut built_rows = BTreeMap::new();
    let mut snapshots_read = Vec::new();
    for (step, range) in &steps {
        release::create_built(connection)?;
        if step == ADMIN_UNIT {
            let snapshots = release::load_admin_snapshots(connection, &source)?;
            ensure!(
                !snapshots.is_empty(),
                "{ADMIN_SOURCE} holds no snapshot: an empty release would erase the served ids"
            );
            let (registry_rows, bridge_rows) =
                release::admin_release(&snapshots, &remap, &ambiguous);
            release::insert_admin(connection, &registry_rows, &bridge_rows)?;
            snapshots_read = snapshots.into_iter().map(|(label, _)| label).collect();
        } else {
            in_any_order(connection, || release::build_parcel_scope(connection, step))?;
        }
        let broken: i64 = connection.query_row(GATES_SQL, [], |row| row.get(0))?;
        ensure!(
            broken == 0,
            "{broken} built registry rows of {step} hold a status or a redirect the registry has \
             not: nothing was appended"
        );
        built_rows.insert(step.clone(), release::built_counts(connection)?);
        if step != ADMIN_UNIT {
            in_any_order(connection, || release::add_number_lines(connection))?;
        }
        for (table, (run, shape)) in tables
            .iter_mut()
            .zip(runs.iter().zip(&shapes))
            .filter(|(table, _)| table.versions.table_name != NUMBER)
        {
            table.stage(&duck, (run.as_str(), shape), &published_at_utc, range)?;
        }
    }
    drop(spool);
    if units.contains(PARCEL_UNIT) {
        let bridge = tables
            .iter()
            .find(|table| table.versions.table_name == BRIDGE)
            .context("the run builds no bridge")?;
        in_any_order(connection, || {
            ensure_numbers_kept(connection, bridge, &served)
        })?;
    }
    if units.len() == 2 {
        for table in tables
            .iter()
            .filter(|table| table.versions.table_name != NUMBER)
        {
            ensure_every_row_compared(
                table.versions.table_name.as_str(),
                table.base.as_ref().map_or(0, |base| base.current_records),
                table.diff.current_in_range,
            )?;
        }
    }
    // The numbers, once every region is in: the last place to hold a number may be of any region.
    for sido in release::number_sidos(connection)? {
        let range = in_any_order(connection, || release::build_numbers(connection, &sido))?;
        for (table, (run, shape)) in tables
            .iter_mut()
            .zip(runs.iter().zip(&shapes))
            .filter(|(table, _)| table.versions.table_name == NUMBER)
        {
            table.stage(&duck, (run.as_str(), shape), &published_at_utc, &range)?;
        }
    }
    println!(
        "gold-versions {REGISTRY} {BRIDGE} built {} regions and {} in {:.1}s (memory peak {:?} bytes)",
        regions.len(),
        if units.contains(ADMIN_UNIT) { "the admin unit" } else { "no admin unit" },
        started.elapsed().as_secs_f64(),
        process_memory::cgroup_peak_bytes()
    );

    // Commit the three as one: a reader sees the whole release or the one before it.
    let mut commits = Vec::new();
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
            (SERVED_EDITION_PROPERTY.to_owned(), served.clone()),
        ]);
        commits.push((
            commit,
            properties,
            run.as_str(),
            current_records,
            fingerprint,
        ));
    }
    let snapshots = versions::append_together(
        &committer,
        &catalog,
        tables
            .iter()
            .zip(&commits)
            .map(
                |(table, (commit, properties, run, ..))| versions::TogetherAppend {
                    commit,
                    files: &table.files,
                    run,
                    summary: properties.clone(),
                    diff: &table.diff,
                },
            )
            .collect(),
    )
    .await?;
    let mut committed = Vec::new();
    for ((table, (commit, _, run, current_records, fingerprint)), snapshot) in
        tables.iter().zip(&commits).zip(snapshots)
    {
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
            "content_fingerprint": versions::fingerprint_text(*fingerprint),
            "files": table.files.len(), "tags": tags,
        }));
    }
    drop(duck);
    let built: BTreeMap<&String, Value> = built_rows
        .iter()
        .map(|(step, (registry, bridge))| (step, json!({"registry": registry, "bridge": bridge})))
        .collect();
    write_summary(
        &summary_path,
        &json!({
            "job": JOB, "engine": "duckdb", "table": REGISTRY, "tables": [REGISTRY, BRIDGE, NUMBER],
            "outcome": "committed", "created_tables": created,
            "units": units, "pins": pins, "served_edition": served,
            "editions_passed_over": chosen.passed_over,
            // The lane's newest_edition_served check (config/aws-platform.contract.json).
            "editions_waiting": chosen.passed_over.len(),
            "code_version": code, "code_pairs": remap.len(), "code_pairs_ambiguous": ambiguous.len(),
            "regions": regions, "ended_parcels": located, "admin_snapshots": snapshots_read, "built": built,
            "committed": committed, "duckdb_memory_limit_bytes": memory_limit,
            "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
            "seconds": started.elapsed().as_secs_f64(),
        }),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
