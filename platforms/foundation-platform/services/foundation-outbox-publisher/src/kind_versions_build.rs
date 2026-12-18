//! The publisher's one build of a parcel kind's Gold as a table of appended row versions (root
//! ADR-0564 §3, §6): one `build-*-versions` command per `kinds::KIND_BUILDS` entry. `DuckDB` inside
//! the publisher computes the kind
//! (`foundation_publisher_silver::kind_versions_stage`, one stage per kind) and the publisher appends
//! the keys that changed (`gold_versions_commit`). A new lane is a stage, a [`KindBuild`], a kind line
//! and a job. What a lane needs beyond its SQL is declared, never a driver of its own (root ADR-0615
//! §7): inputs pinned to another Gold's build (the rebuild contract's `pins_from`), an input whose
//! newest batch every commit records (`batch_input`), and checks of the whole build held before anything is appended
//! (`national_checks`).
//!
//! While a lane serves the Spark table its versions table replaces, the versions table is its shadow:
//! its inputs are pinned to that table's build-tag commit (`planned_inputs`), so the takeover verdict
//! compares two engines over one set of inputs, and its first build holds every key. One run: create
//! the table if it is not there, plan, mend the tags, stop when the inputs, the served edition and the
//! code are what the base commit was built from; otherwise rebuild the PNUs the stage names
//! (every PNU for a first build, a new code version or edition, or a moved whole-table input), diff
//! them against the head's current rows, refuse a build that loses or changes more than its bounds,
//! and append.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    time::Instant,
};

use anyhow::{bail, ensure, Context};
use foundation_publisher_silver::{
    administrative_boundary_served_stage,
    building_energy_stage::ENERGY,
    building_permit_stage::BUILDING_PERMITS,
    building_profile_stage::BUILDING_PROFILE,
    building_sub_parcel_stage::SUB_PARCELS,
    complex_catalog_stage,
    court_kind_stage::COURT_AUCTION,
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    factory_kind_stage::FACTORIES,
    industrial_complex_boundary_served_stage,
    kind_versions_spool_store::{self, Exported, Manifest, SpoolStore},
    kind_versions_stage::{
        build_in_parts, ensure_no_commit_tables, load_ranged, load_region, spool, spool_base,
        targets_from_spools, KindVersionsStage, NationalCheck, ResultCheck, Spooled, PARCEL_SOURCE,
    },
    land_ownership_stage::OWNERSHIP,
    land_section_stage::{
        LAND_CHARACTERISTICS, LAND_FOREST_LEDGER, LAND_PRICE, LAND_RIGHTS, LAND_TRANSFER_HISTORY,
        LAND_ZONING,
    },
    onbid_kind_stage::PUBLIC_AUCTION,
    parcel_boundary_served_stage::SERVED_BOUNDARIES,
    parcel_nearby_stage::{NearbyPins, Source, NEARBY},
    parcel_panel_stage::PANEL,
    place_filter_attribute_stage, process_memory,
    real_transaction_versions_stage::REAL_TRANSACTION,
    record_kind_stage::{DEMOLITIONS, REGISTER_MASTERS},
    regulation_zone_stage::REGULATION_ZONES,
    search_name_stage,
    unit_price_stage::UNIT_PRICE,
    whole_table_stage::WholeTableStage,
};
use foundation_shared_kernel::settings;
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use self::plan::{content_columns, plan, whole_table_bounds, Plan};
use crate::{
    gold_documents_check::DocumentRules,
    gold_versions_commit::{
        self as versions, Commit, Diff, Digests, AS_OF_PROPERTY, CODE_VERSION_PROPERTY,
        CURRENT_RECORDS_PROPERTY, FINGERPRINT_PROPERTY, KEYS_CHANGED_PROPERTY,
        SERVED_EDITION_PROPERTY, SOURCE_SNAPSHOTS_PROPERTY, VERSION_SEQ_PROPERTY,
    },
    gold_versions_support::{
        base_pins, contract, held, judge, max_row_loss_fraction_of, served_edition, write_summary,
        Verdict, REBUILD_CONTRACT,
    },
};

mod checks;
mod kinds;
mod plan;
pub(crate) use plan::{part_ranges, sido_range};
mod rehearsal;
mod replaced;
mod whole;

pub(crate) use kinds::*;

pub(crate) use checks::{declared, report};
use checks::{explaining, run_national_checks, run_result_checks, DOCUMENTS_CHECK};
use replaced::{replaced_as_of, replaced_edition};

pub(crate) const SUMMARY_ENV: &str =
    foundation_shared_kernel::settings::names::GOLD_VERSIONS_SUMMARY;
/// The 시도 a run is asked for, comma-separated (root ADR-0615 §2: the partition keys the
/// orchestrator hands a run). Absent, the run brings every 시도 that is not at the wanted version
/// up to it.
pub(crate) const PARTITIONS_ENV: &str = "FOUNDATION_PLATFORM_GOLD_VERSIONS_PARTITIONS";

/// The 시도 [`PARTITIONS_ENV`] names.
///
/// # Errors
/// Refuses a key that is not two digits, and an empty list: a run asked for nothing was asked wrongly.
pub(crate) fn requested_partitions(text: Option<&str>) -> anyhow::Result<Option<BTreeSet<String>>> {
    let Some(text) = text else {
        return Ok(None);
    };
    let keys: BTreeSet<String> = text
        .split(',')
        .map(str::trim)
        .filter(|key| !key.is_empty())
        .map(str::to_owned)
        .collect();
    ensure!(!keys.is_empty(), "{PARTITIONS_ENV} names no 시도");
    for key in &keys {
        ensure!(
            key.len() == 2 && key.bytes().all(|byte| byte.is_ascii_digit()),
            "{PARTITIONS_ENV} names {key:?}, not a 시도"
        );
    }
    Ok(Some(keys))
}

/// What a lane's reader reads, which says whether a run of the lane is a shadow (root ADR-0564 §6).
#[derive(Clone, Copy, Debug)]
pub(crate) enum Serves {
    /// A by-PNU lane: the lane contract names the Gold it bakes.
    ByPnuLane(&'static str),
    /// A Gold outside the by-PNU lanes (`gold_versions_tables_outside_the_lanes`): its reader reads
    /// this table.
    Table(&'static str),
}

/// One lane's build: the versions table, what its reader reads (whether this run is a shadow, root
/// ADR-0564 §6), the table whose columns it carries and whose build a shadow follows, and how the
/// table is cut into the parts that carry state with the stage that computes it.
pub(crate) struct KindBuild {
    pub table: &'static str,
    pub lane: Serves,
    pub replaced: &'static str,
    pub job: &'static str,
    pub partitioning: Partitioning,
}

/// How a lane's table is cut into the parts that carry state (root ADR-0615 §1 and its revision of
/// 2026-11-26).
pub(crate) enum Partitioning {
    /// By 시도: a table keyed by PNU, built a 시군구 at a time.
    Sido {
        stage: &'static (dyn KindVersionsStage + Sync),
        /// Whether each 시도 is its own commit (root ADR-0615 §2-4): the head then records every
        /// 시도's state, a run that died keeps the 시도 it had committed and the next run builds
        /// the rest. A lane is switched on its own; `false` is the one commit of the whole table.
        // one-off: until every kind lane commits a 시도 at a time (ADR-0615 §6): the whole-table
        // branches of `run` go with it.
        per_sido_commits: bool,
    },
    /// One partition: a table no PNU keys, built whole in one pass and diffed by its versions
    /// table's current-row key.
    Whole {
        stage: &'static (dyn WholeTableStage + Sync),
        /// The content column that states a row's 시도, by which the takeover verdict picks the 시도
        /// it compares row by row (root ADR-0564 §6-3): the key names none. `None` for a table
        /// whose rows name no 시도 and that replaces no table a takeover compares (the served complex
        /// boundaries: the table it replaces stayed in Basin, root ADR-0618 addendum 6).
        sido_column: Option<&'static str>,
    },
}

impl KindBuild {
    /// The stage of a lane partitioned by 시도; `None` for a whole-table lane.
    pub(crate) fn sido_stage(&self) -> Option<&'static (dyn KindVersionsStage + Sync)> {
        match self.partitioning {
            Partitioning::Sido { stage, .. } => Some(stage),
            Partitioning::Whole { .. } => None,
        }
    }

    /// The lane's own result checks.
    pub(crate) fn result_checks(&self) -> Vec<ResultCheck> {
        match self.partitioning {
            Partitioning::Sido { stage, .. } => stage.result_checks(),
            Partitioning::Whole { stage, .. } => stage.result_checks(),
        }
    }

    /// The lane's checks of the whole build; a whole-table lane's result checks already judge it.
    pub(crate) fn national_checks(&self) -> Vec<NationalCheck> {
        self.sido_stage()
            .map_or_else(Vec::new, KindVersionsStage::national_checks)
    }
}

/// The registry's build whose `job` is `job`.
pub(crate) fn named(job: &str) -> Option<&'static KindBuild> {
    KIND_BUILDS.iter().copied().find(|kind| kind.job == job)
}

/// The registry's build `job`, the command of that name.
///
/// # Errors
/// The registry holds no such build, or the build fails.
pub(crate) async fn run_named(job: &str) -> anyhow::Result<()> {
    let kind = named(job).with_context(|| format!("the build registry holds no {job}"))?;
    run(kind).await
}

/// Builds and appends `kind`'s changed keys.
pub(crate) async fn run(kind: &KindBuild) -> anyhow::Result<()> {
    let built = match kind.partitioning {
        Partitioning::Sido {
            stage,
            per_sido_commits,
        } => run_by_sido(kind, stage, per_sido_commits).await,
        Partitioning::Whole { stage, .. } => whole::run(kind, stage).await,
    };
    // An input with no snapshot yet: the run waits for it, says which in its summary, and its lane
    // reports it not ready (`gold_versions_lane`), as a Silver load waits for its inputs.
    match built {
        Err(error) => match error.downcast_ref::<crate::gold_versions_commit::InputNotReady>() {
            Some(waiting) => {
                write_summary(
                    &settings::required(SUMMARY_ENV)?,
                    &json!({"job": kind.job, "table": kind.table, "outcome": "waiting",
                            "waiting_for": waiting.0}),
                )?;
                println!("gold-versions {} waiting: {waiting}", kind.table);
                Ok(())
            }
            None => Err(error),
        },
        built => built,
    }
}

/// [`run`] of a lane partitioned by 시도.
#[allow(clippy::too_many_lines)] // the run in its order: plan, spool, each 시도, commit, report
async fn run_by_sido(
    kind: &KindBuild,
    stage: &'static (dyn KindVersionsStage + Sync),
    per_sido_commits: bool,
) -> anyhow::Result<()> {
    let table = foundation_publisher_core::lakehouse_catalog::contract_table(kind.table)?;
    let started = Instant::now();
    let summary_path = settings::required(SUMMARY_ENV)?;
    let published_at_utc = chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let versions_contract = contract(table.as_str())?;
    let content_columns = content_columns(versions_contract);
    // The kind line's `place_identity` gave the table its place id; the stage must carry it.
    ensure!(
        content_columns.contains(&"place_id") == stage.carries_place_id(),
        "{} has {}a place_id column but its stage {} it",
        kind.replaced,
        if stage.carries_place_id() { "no " } else { "" },
        if stage.carries_place_id() {
            "carries"
        } else {
            "does not carry"
        }
    );
    let Plan {
        rehearsal,
        catalog_config,
        catalog,
        committer,
        created,
        history,
        base,
        head,
        mut pins,
        edition,
        shadow,
    } = plan(table, kind.lane, &stage.inputs(), served_edition()?).await?;
    let ranged = stage.ranged_reads();
    let whole = stage.whole_table_inputs();
    ensure!(
        ranged.iter().all(|read| whole.contains(&read.input)),
        "{table} reads an input by its ranges that is not whole-table: a partial run has no spool \
         of it to compare (root ADR-0615 §7)"
    );
    // Once the lane is no shadow, the inputs its rebuild contract entry names in `pins_from` are
    // read at the snapshots the host Gold's build read (root ADR-0190: a unit's price lies under the
    // PNU the building Gold places the unit at); a shadow reads its replaced build's pins.
    if shadow.is_none() {
        pins.extend(host_pins(&catalog, kind.replaced).await?);
    }
    let currents = match versions::current_pins(&catalog, &pins).await? {
        Ok(currents) => currents,
        Err(why) => return held(&summary_path, kind.job, table.as_str(), &why),
    };
    // What the driver holds only for a table committed whole: a check that judges every 시도
    // together, the batch a commit records, and an explanation judged over every 시도's diff (root
    // ADR-0615 §7).
    let national = stage.national_checks();
    let declared = declared(kind)?;
    let batch_input = stage.batch_input();
    let explanation = stage.change_explanation();
    ensure!(
        !per_sido_commits
            || (national.is_empty() && batch_input.is_none() && explanation.is_none()),
        "{table} commits a 시도 at a time: a check of the whole build, a batch read or an explanation \
         of a change holds only for a table committed whole (root ADR-0615 §7)"
    );
    let base_batch = batch_input.and_then(|batch| {
        let base = base.as_ref()?;
        history
            .iter()
            .find(|commit| commit.snapshot_id == base.snapshot_id)?
            .summary
            .get(batch.property)
            .cloned()
    });
    let shadow_build = shadow
        .as_ref()
        .map(|shadow| json!({"table": shadow.replaced, "build": shadow.build}));
    let mut code = crate::gold_versions_commit::code_version()?;
    if let Some(period) = stage.period() {
        code = format!("{code}.{period}");
    }
    if let (Some(base), None) = (&base, &rehearsal) {
        versions::pin(&catalog, table, base.snapshot_id, &base.pins).await?;
    }
    let work = Path::new(&summary_path)
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    // A time-dependent kind is built as of an instant: a shadow the one its replaced build was, so
    // the two tables answer one question; otherwise now.
    let as_of = if stage.as_of_dependent() {
        Some(match &shadow {
            Some(shadow) => replaced_as_of(work, &shadow.replaced, shadow.build)?,
            None => published_at_utc.clone(),
        })
    } else {
        None
    };
    let stamp = as_of.clone().unwrap_or_else(|| published_at_utc.clone());
    // A shadow whose replaced build records no edition builds the one that build's rows carry.
    let edition = match (&shadow, stage.replaced_edition_sql()) {
        (Some(shadow), Some(sql)) if shadow.served_edition.is_none() => {
            replaced_edition(work, &shadow.replaced, shadow.build, sql)?
        }
        _ => edition,
    };
    let moved = base
        .as_ref()
        .map_or_else(BTreeSet::new, |base| versions::moved(base, &pins));
    // A table that commits a 시도 at a time (root ADR-0615): the head says what each 시도 was built
    // from, and a 시도 already at the version this run would build is not built again.
    let requested = requested_partitions(settings::one(PARTITIONS_ENV)?.as_deref())?;
    ensure!(
        per_sido_commits || requested.is_none(),
        "{table} is committed whole: a run of it cannot be asked for some 시도 ({PARTITIONS_ENV})"
    );
    let mut states = if per_sido_commits {
        versions::PartitionStates::of(&history)?
    } else {
        versions::PartitionStates::default()
    };
    let built_from = versions::BuiltFrom {
        pins: pins.clone(),
        code_version: code.clone(),
        served_edition: edition.clone(),
    };
    let wanted = versions::data_version(&built_from, as_of.as_deref());
    // What every commit records it was built from, with the current tables read beside the inputs.
    let built_with = (&built_from, &currents);
    let unchanged = if states.sidos.is_empty() {
        base.as_ref().is_some_and(|base| {
            moved.is_empty()
                && base.code_version == code
                && base.served_edition.as_deref() == Some(edition.as_str())
                && base.as_of == as_of
        })
    } else {
        states.finished_at(&wanted)
    };
    if unchanged && rehearsal.is_none() {
        write_summary(
            &summary_path,
            &json!({
                "job": kind.job, "engine": "duckdb", "table": table, "outcome": "unchanged",
                "pins": pins, "served_edition": edition, "shadow_of": shadow_build,
                "seconds": started.elapsed().as_secs_f64(),
            }),
        )?;
        println!("gold-versions {table} nothing to do: its inputs, edition and code are the base commit's");
        return Ok(());
    }
    // A moved input whose base pin its table no longer holds has no base side to read.
    let lost = match &base {
        Some(base) if rehearsal.is_none() => versions::lost_pins(&catalog, base, &moved).await?,
        _ => BTreeMap::new(),
    };
    if !lost.is_empty() {
        println!(
            "gold-versions {table} builds every key: its inputs no longer hold the base's pins {lost:?}"
        );
    }
    // A rehearsal builds every row of its candidate.
    let every_pnu = rehearsal.is_some()
        || !lost.is_empty()
        || base.as_ref().is_none_or(|base| {
            base.code_version != code
            || base.served_edition.as_deref() != Some(edition.as_str())
            || moved.iter().any(|input| whole.contains(&input.as_str()))
            || !base.pins.keys().all(|input| pins.contains_key(input))
            // Time moves a time-dependent kind's documents with no input moving: its every run is
            // whole, from one read of its inputs (root ADR-0326: finding the change would read them
            // twice), and appends only the keys whose digest changed.
            || as_of.is_some()
        });
    // A moved code version or served edition explains a change of any size (root ADR-0346).
    let moved_code_or_edition = base.as_ref().and_then(|base| {
        if base.code_version != code {
            Some(format!("the code version moved to {code}"))
        } else if base.served_edition.as_deref() != Some(edition.as_str()) {
            Some(format!(
                "the served parcel edition moved {} -> {edition}",
                base.served_edition.as_deref().unwrap_or("-")
            ))
        } else {
            None
        }
    });

    // Compute, one 시도 at a time (rules.txt "DuckDB ports are regional, one pass"): every input is
    // read once into a local spool split by 시도, then each 시도 is loaded, built, diffed and staged
    // before the next replaces it; one append commits them all.
    // Asked before the DuckDB session opens: the session is not `Send` across an await.
    let shape = match &committer {
        Some(committer) => Some(committer.table_shape(table).await?),
        None => None,
    };
    // The ingest log a batch is chosen by, read here for the same reason.
    let ingest_log = match &batch_input {
        Some(batch) => Some(
            catalog
                .load_ingest_commit_log(
                    foundation_publisher_core::lakehouse_catalog::contract_table(batch.input)?,
                )
                .await?
                .with_context(|| format!("{} does not exist", batch.input))?,
        ),
        None => None,
    };
    // The renderer and schema every changed document is held to (root ADR-0615 §7), loaded here for
    // the same reason. The lane's renderer is found by the table its lane bakes: the replaced
    // table while this one shadows it, this one once the lane took it over.
    let document_rules = match DocumentRules::load(kind.replaced).await? {
        Ok(rules) => Ok(rules),
        Err(_) => DocumentRules::load(table.as_str()).await?,
    };
    let read = if rehearsal.is_some() {
        LakehouseRead::with_catalog(&catalog_config)?
    } else {
        LakehouseRead::from_env()?
    };
    // The spool a run of this identity kept in the work store (W129, `kind_versions_spool_store`):
    // a restart takes it back instead of reading every input again. A rehearsal keeps nothing.
    let kept = match &rehearsal {
        None => {
            let key = spool_key(
                &versions::run_id(table, &pins, &code, &edition),
                as_of.as_deref(),
            );
            SpoolStore::from_env(kind.job, &key).await?
        }
        Some(_) => None,
    };
    let spool_dir = Spool::new(work.join("spool"))?;
    let session_dir = Spool::new(work.join("spool-session"))?;
    let fetched = match &kept {
        Some(store) => fetch_kept(store, &session_dir, &spool_dir).await?,
        None => None,
    };
    let (duck, restored) = open_session(work, &read, fetched, &session_dir, &spool_dir)?;
    let memory_limit = duck.memory_limit_bytes()?;
    let connection = duck.connection();
    // The instant a time-dependent stage serves as of, in microseconds since the epoch: compared
    // with the rows' instants by `epoch_us`, whatever the session's time zone.
    if let Some(instant) = &as_of {
        let micros = chrono::DateTime::parse_from_rfc3339(instant)
            .with_context(|| format!("{instant:?} is not an RFC 3339 instant"))?
            .timestamp_micros();
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TABLE as_of AS SELECT CAST({micros} AS BIGINT) AS instant_us;"
        ))?;
    }
    let new_pins = NearbyPins(pins.clone().into_iter().chain(currents.clone()).collect());
    let source = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins: &new_pins,
    };
    // The input's newest batch at the pins, which the commit records.
    let chosen_batch = match (batch_input, &ingest_log) {
        (Some(batch), Some(log)) => Some((batch.choose)(connection, &source, log)?),
        _ => None,
    };
    // A moved batch explains a change of any size too, as a moved code version does.
    let moved_code_or_edition = moved_code_or_edition.or_else(|| {
        let (batch, id) = (batch_input?, chosen_batch.as_ref()?);
        (base.is_some() && base_batch.as_deref() != Some(id.as_str())).then(|| {
            format!(
                "the batch of {} moved {} -> {id}",
                batch.input,
                base_batch.as_deref().unwrap_or("-")
            )
        })
    });
    let read = match restored {
        Some(manifest) => manifest.spooled,
        None => {
            let read = spool(stage, connection, &source, &edition, "", spool_dir.path())?;
            if let Some(store) = &kept {
                let exported =
                    kind_versions_spool_store::export_session(connection, session_dir.path());
                keep_spool(store, exported, &read, &session_dir, &spool_dir).await;
            }
            read
        }
    };
    let connection = duck.connection();
    versions::keep_renumbered_codes(connection)?;
    let mut sidos = read.sidos.clone();
    // What finding the changed keys took: once, nationally (root ADR-0615 §7).
    let mut targets_millis = 0_u64;
    if !every_pnu {
        let base = base.as_ref().context("a partial run has a base")?;
        let old_pins = NearbyPins(base_pins(base, &currents));
        let old_edition = base
            .served_edition
            .clone()
            .context("a partial run's base names its served edition")?;
        // The base side: only what moved is read again, and the changed keys are found once, from
        // the two sides' spools; a 시도 with none is not loaded below.
        let old = spool_base(
            stage,
            connection,
            &Source::Pinned {
                catalog: LAKEHOUSE_CATALOG,
                pins: &old_pins,
            },
            &old_edition,
            spool_dir.path(),
            &moved,
        )?;
        let at = Instant::now();
        targets_from_spools(stage, connection, spool_dir.path(), &old.compared)?;
        targets_millis = u64::try_from(at.elapsed().as_millis()).unwrap_or(u64::MAX);
        sidos.extend(old.sidos);
    }
    // A 시도 the head holds and the served edition no longer does (a merged 시도) is diffed too: its
    // keys get removal markers.
    if let Some(head) = head {
        sidos.extend(head_sidos(connection, table.as_str(), head)?);
    }
    if per_sido_commits {
        states.owed.clone_from(&sidos);
    }
    // Every row's `source_snapshot_id`: the served parcels' pin, or a batch read's, whose rows they
    // are.
    let stamp_input = batch_input.map_or(PARCEL_SOURCE.as_str(), |batch| batch.input);
    let source_snapshot = pins
        .get(stamp_input)
        .with_context(|| format!("{stamp_input} is not pinned"))?
        .to_string();
    let version_seq = base.as_ref().map_or(1, |base| base.version_seq + 1);
    let mut commit = Commit {
        table,
        versions: versions_contract,
        content_columns,
        head,
        base: base.clone(),
        version_seq,
        source_snapshot_id: source_snapshot.clone(),
        published_at_utc: stamp.clone(),
    };
    let run = versions::run_id(table, &pins, &code, &edition);
    let (mut diff, mut digests, mut files) = (Diff::default(), Digests::default(), Vec::new());
    // The changed keys under a renumbered code, when the kind declares what a renumbering re-issues.
    let mut renumbered: Option<versions::Renumbered> = None;
    let (mut rows, mut targets) = (0, (!every_pnu).then_some(0));
    // Of a table that commits a 시도 at a time: the 시도 this run committed, the ones it found at
    // the wanted version, the newest commit, and whether a 시도 with nothing to append still waits
    // for a commit to record its state.
    let (mut built_sidos, mut current_sidos) = (Vec::new(), Vec::new());
    // The 시도 a refusal held, each with why (`hold`).
    let mut held = Vec::new();
    let (mut newest, mut state_owed) = (None, false);
    // The diffs of the 시도 that appended nothing, for the account of the commit that records them.
    let mut owed_diff = Diff::default();
    // Every 시도 is diffed against the head the run read (a commit of one 시도 changes no other's
    // rows); each commit is appended at the head the one before it made.
    let mut append_head = head;
    let max_loss = max_row_loss_fraction_of(kind.replaced)?;
    let mut phases = Phases::default();
    *phases.0.entry("targets").or_default() += targets_millis;
    let mut checks = Vec::new();
    // What a rehearsal wrote, a file a 시도.
    let mut rehearsed = Vec::new();
    if let Err(why) = &document_rules {
        checks.push(json!({
            "table": table, "check": DOCUMENTS_CHECK, "skipped": why, "blocking": true,
        }));
    }
    for check in national.iter().filter(|check| !check.setup_sql.is_empty()) {
        duck.connection()
            .execute_batch(&check.setup_sql)
            .with_context(|| format!("the check {} of {table} did not set up", check.name))?;
    }
    let explaining = explaining(
        explanation,
        &moved,
        base.is_some() && moved_code_or_edition.is_none(),
    );
    if let Some(explanation) = &explaining {
        duck.connection()
            .execute_batch(&explanation.setup_sql)
            .with_context(|| format!("the explanation of {table} did not set up"))?;
    }
    for sido in &sidos {
        if requested.as_ref().is_some_and(|keys| !keys.contains(sido)) {
            continue;
        }
        let recorded = states.sidos.get(sido).cloned();
        if recorded
            .as_ref()
            .is_some_and(|state| state.version == wanted)
        {
            current_sidos.push(sido.clone());
            continue;
        }
        // A 시도 is built from its changed PNUs only when it stands where the base commit does: one
        // a run that died left behind is built whole.
        let from = states.built_from(sido).cloned();
        let at_base = from.as_ref().is_none_or(|from| {
            base.as_ref().is_some_and(|base| {
                from.pins == base.pins
                    && from.code_version == base.code_version
                    && Some(&from.served_edition) == base.served_edition.as_ref()
            })
        });
        let whole_sido = every_pnu || !at_base || (per_sido_commits && recorded.is_none());
        // The session's connection is borrowed for the 시도's work only: a commit below awaits.
        let named = {
            let connection = duck.connection();
            // Asked before the 시도 is loaded: one with no changed key is not read at all.
            let named = if whole_sido {
                None
            } else {
                let count: i64 = connection.query_row(
                    &format!("SELECT count(*) FROM targets WHERE {}", sido_range(sido)?),
                    [],
                    |row| row.get(0),
                )?;
                Some(u64::try_from(count)?)
            };
            if named != Some(0) {
                let at = Instant::now();
                rows += load_region(stage, connection, spool_dir.path(), "", sido)?;
                // What the stage reads by its ranges: the 시도's, or the 시군구 that hold a changed
                // key.
                if !ranged.is_empty() {
                    let range = match named {
                        None => sido_range(sido)?,
                        Some(_) => format!(
                            "({}) AND pnu IN (SELECT pnu FROM targets)",
                            part_ranges(&target_parts(connection, sido)?)?
                        ),
                    };
                    rows += load_ranged(stage, connection, &source, &edition, &range)?;
                }
                phases.add("load", at);
            }
            named
        };
        if named == Some(0) {
            // No key of this 시도 changed: nothing is built, read from the head or staged. A table
            // that commits a 시도 at a time still records that the 시도 stands at this version.
            if let Some(state) = &recorded {
                states.record(
                    sido,
                    &wanted,
                    &built_from,
                    state.current_records,
                    state.digest_sum()?,
                );
                built_sidos.push(sido.clone());
                state_owed = true;
            }
            continue;
        }
        let (sido_diff, sido_renumbered, sido_digests, sido_files) = {
            let connection = duck.connection();
            let at = Instant::now();
            // One 시군구 at a time (rules.txt "per-sigungu is the shared default"): no statement holds a 시도.
            build_in_parts(stage, connection, named.is_none(), &source_snapshot, &stamp)?;
            phases.add("build", at);
            let at = Instant::now();
            ensure_no_commit_tables(connection)?;
            let invalid: i64 = connection.query_row(
                &format!(
                    "SELECT count(*) FROM built WHERE NOT is_pnu(pnu) \
                     OR substr(pnu, 1, 2) <> '{sido}' OR {} IS NULL",
                    stage.section_column()
                ),
                [],
                |row| row.get(0),
            )?;
            ensure!(
                invalid == 0,
                "{invalid} built rows of 시도 {sido} have a malformed PNU, another 시도's or no section: \
                 nothing was appended"
            );
            let range = match named {
                None => sido_range(sido)?,
                // The head is read by the literal ranges of the 시군구 that hold a changed key, so
                // the scan skips every other row group; `pnu IN (subquery)` alone is a semi-join
                // the scan does not see, and read the whole 시도 from the lakehouse.
                Some(_) => format!(
                    "({}) AND pnu IN (SELECT pnu FROM targets)",
                    part_ranges(&target_parts(connection, sido)?)?
                ),
            };
            let sido_diff = versions::diff(connection, &commit, &range)?;
            let sido_renumbered = versions::renumbered(
                connection,
                &commit,
                stage.section_column(),
                stage.renumbering_reissues(),
            )?;
            let sido_digests = versions::digests(connection, &commit)?;
            phases.add("diff", at);
            let at = Instant::now();
            // The 시도's share of the checks of the whole build, judged after the last 시도.
            for check in national.iter().filter(|check| !check.gather_sql.is_empty()) {
                connection
                    .execute_batch(&check.gather_sql)
                    .with_context(|| {
                        format!("the check {} of {table} did not gather", check.name)
                    })?;
            }
            if let Some(explanation) = &explaining {
                connection
                    .execute_batch(&explanation.gather_sql)
                    .with_context(|| format!("the explanation of {table} did not gather"))?;
            }
            let mut refused = run_result_checks(
                &stage.result_checks(),
                connection,
                (table.as_str(), sido),
                &sido_diff,
                &declared,
                &mut checks,
            )?;
            if let Ok(rules) = &document_rules {
                let found =
                    rules.changed_documents_hold_their_schema(connection, table.as_str())?;
                let result = json!({
                    "table": table, "sido": sido, "check": DOCUMENTS_CHECK,
                    "breaches": found.refused, "rendered": found.rendered,
                    "samples": found.samples, "blocking": true, "passed": found.refused == 0,
                });
                report(table.as_str(), &declared, &result)?;
                checks.push(result);
                if found.refused != 0 {
                    refused.push(DOCUMENTS_CHECK);
                }
            }
            phases.add("checks", at);
            if !refused.is_empty() {
                let why = format!(
                    "시도 {sido} of {table} breaks {}: nothing of it was appended",
                    refused.join(", ")
                );
                ensure!(per_sido_commits && rehearsal.is_none(), "{why}");
                held.push(hold(table.as_str(), sido, why));
                continue;
            }
            let at = Instant::now();
            // A rehearsal writes every built row of the 시도; a run that commits stages the changed
            // ones.
            let sido_files = match &rehearsal {
                Some(rehearsal) => {
                    rehearsed.push(rehearsal.write(connection, sido, &commit.content_columns)?);
                    Vec::new()
                }
                None => versions::stage(
                    &duck,
                    shape
                        .as_ref()
                        .context("a run that commits knows its table's shape")?,
                    &run,
                    versions_contract,
                )?,
            };
            phases.add("stage", at);
            (sido_diff, sido_renumbered, sido_digests, sido_files)
        };
        if let (Some(total), Some(count)) = (targets.as_mut(), named) {
            *total += count;
        }
        if let Some(sido_renumbered) = &sido_renumbered {
            *renumbered.get_or_insert_with(Default::default) += sido_renumbered.clone();
        }
        if rehearsal.is_some() {
            diff += sido_diff;
            continue;
        }
        if !per_sido_commits {
            diff += sido_diff;
            digests += sido_digests;
            files.extend(sido_files);
            continue;
        }
        // The 시도's own commit. Its bounds are the table's (root ADR-0564 §3-4), held to the 시도:
        // the rows it had are the head's record, or what a whole diff read.
        let rows_before = recorded
            .as_ref()
            .map(|state| state.current_records)
            .or_else(|| named.is_none().then_some(sido_diff.current_in_range));
        let rows_after = rows_before
            .map(|rows_before| {
                (rows_before + sido_diff.added)
                    .checked_sub(sido_diff.removed)
                    .with_context(|| format!("시도 {sido} removes more keys than it holds"))
            })
            .transpose()?;
        let explained = from.as_ref().and_then(|from| {
            if from.code_version != code {
                Some(format!("the code version moved to {code}"))
            } else if from.served_edition != edition {
                Some(format!(
                    "the served parcel edition moved {} -> {edition}",
                    from.served_edition
                ))
            } else {
                None
            }
        });
        let explained = if from.is_none() {
            moved_code_or_edition.clone()
        } else {
            explained
        };
        if let (Some(rows_before), Some(rows_after)) = (
            rows_before.filter(|rows_before| *rows_before > 0),
            rows_after,
        ) {
            if let Verdict::Refused(why) = judge(
                table.as_str(),
                Some(sido.as_str()),
                (rows_before, rows_after, sido_diff.keys()),
                max_loss,
                sido_renumbered.as_ref(),
                || Ok(explained.clone()),
            )? {
                held.push(hold(table.as_str(), sido, why));
                continue;
            }
        }
        let rows_after = rows_after.context(
            "a 시도 built from its changed PNUs has its rows recorded at the head (root ADR-0615 §2-4)",
        )?;
        // The 시도's own fingerprint goes on from the one the head records; a 시도 that held no row
        // starts at nothing. One appended before the table kept it stays unknown.
        let digest_before = match &recorded {
            Some(state) => state.digest_sum()?,
            None => (rows_before == Some(0)).then_some(0),
        };
        let digest_after = digest_before
            .map(|before| {
                (before + sido_digests.added)
                    .checked_sub(sido_digests.hidden)
                    .with_context(|| format!("시도 {sido} hides digests it does not hold"))
            })
            .transpose()?;
        states.record(sido, &wanted, &built_from, rows_after, digest_after);
        built_sidos.push(sido.clone());
        diff += sido_diff.clone();
        if sido_files.is_empty() {
            // Nothing to append: the next commit records the 시도's state with its own.
            state_owed = true;
            owed_diff += sido_diff;
            continue;
        }
        let (fingerprint, current_records) =
            versions::after_digests(&commit, &sido_diff, sido_digests)?;
        let mut properties = commit_properties(
            &commit,
            (fingerprint, current_records),
            built_with,
            sido_diff.keys(),
            as_of.as_deref(),
        )?;
        properties.insert(
            versions::BUILD_SCOPE_PROPERTY.to_owned(),
            versions::build_scope(whole_sido).to_owned(),
        );
        properties.insert(
            versions::PARTITION_STATE_PROPERTY.to_owned(),
            states.property()?,
        );
        let batch = format!("{run}-{sido}-{wanted}");
        let mut committed_diff = std::mem::take(&mut owed_diff);
        committed_diff += sido_diff.clone();
        let at = Instant::now();
        let read_head = std::mem::replace(&mut commit.head, append_head);
        let snapshot = versions::append(
            committer
                .as_ref()
                .context("a run that commits has a committer")?,
            &catalog,
            &commit,
            &sido_files,
            &batch,
            properties,
            &committed_diff,
        )
        .await?;
        commit.head = read_head;
        append_head = Some(snapshot);
        phases.add("commit", at);
        println!(
            "committed {table} 시도 {sido}: snapshot {snapshot} version_seq={} keys_changed={}",
            commit.version_seq,
            sido_diff.keys()
        );
        // The table's totals and number go on from this commit.
        commit.base = Some(versions::Base {
            snapshot_id: snapshot,
            version_seq: commit.version_seq,
            pins: pins.clone(),
            code_version: code.clone(),
            served_edition: Some(edition.clone()),
            currents: currents.clone(),
            current_records,
            fingerprint,
            as_of: as_of.clone(),
        });
        commit.version_seq += 1;
        newest = Some(snapshot);
        state_owed = false;
    }
    drop(spool_dir);
    println!(
        "gold-versions {table} built {} PNUs of {} served ({rows} rows) in {} 시도 in {:.1}s (memory peak {:?} bytes)",
        targets.map_or_else(|| "every".to_owned(), |count: u64| count.to_string()),
        read.served_parcels,
        sidos.len(),
        started.elapsed().as_secs_f64(),
        process_memory::cgroup_peak_bytes()
    );
    // The checks of the whole build, before anything is appended (a table committed whole).
    run_national_checks(
        &national,
        duck.connection(),
        (table.as_str(), kind.replaced),
        &declared,
        &mut checks,
    )?;
    // A rehearsal stops here: what it built is in its files, and nothing is appended or tagged.
    if let Some(rehearsal) = &rehearsal {
        drop(duck);
        let summary = json!({
            "job": kind.job, "engine": "duckdb", "table": table, "outcome": "rehearsed",
            "rehearsed_edition": edition, "pins": pins, "code_version": code,
            "files": rehearsed, "rows": rows, "diff_against_head": diff, "checks": checks,
            "phase_millis": phases.0, "read_millis": read.read_millis,
            "duckdb_memory_limit_bytes": memory_limit,
            "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
            "seconds": started.elapsed().as_secs_f64(),
        });
        write_summary(&summary_path, &summary)?;
        write_summary(
            &rehearsal.dir.join("summary.json").display().to_string(),
            &summary,
        )?;
        println!(
            "rehearsed {table} edition {edition}: {} 시도 written to {}, nothing committed",
            rehearsed.len(),
            rehearsal.dir.display()
        );
        return Ok(());
    }
    if per_sido_commits {
        if state_owed {
            // The 시도 that had nothing to append: one commit of no file records their state.
            let totals = commit
                .base
                .as_ref()
                .map_or(((0, 0), 0), |base| (base.fingerprint, base.current_records));
            let mut properties =
                commit_properties(&commit, totals, built_with, 0, as_of.as_deref())?;
            properties.insert(
                versions::BUILD_SCOPE_PROPERTY.to_owned(),
                versions::build_scope(false).to_owned(),
            );
            properties.insert(
                versions::PARTITION_STATE_PROPERTY.to_owned(),
                states.property()?,
            );
            let batch = format!("{run}-state-{wanted}");
            commit.head = append_head;
            newest = Some(
                versions::append(
                    committer
                        .as_ref()
                        .context("a run that commits has a committer")?,
                    &catalog,
                    &commit,
                    &[],
                    &batch,
                    properties,
                    &owed_diff,
                )
                .await?,
            );
        }
        drop(duck);
        let tags = match newest {
            Some(snapshot) => Some(versions::pin(&catalog, table, snapshot, &pins).await?),
            None => None,
        };
        write_summary(
            &summary_path,
            &json!({
                "job": kind.job, "engine": "duckdb", "table": table,
                "outcome": if newest.is_some() { "committed" } else { "unchanged" },
                "created_table": created, "snapshot_id": newest, "parent_snapshot_id": head,
                "run": run, "pins": pins, "moved": moved, "served_edition": edition,
                "shadow_of": shadow_build, "code_version": code, "as_of": as_of,
                "data_version": wanted,
                "version_seq": commit.base.as_ref().map(|base| base.version_seq),
                // What the table was built under before this run: a probe of one 시도 that changed
                // nothing keeps it as the lane's effective code version (definitions.py, owner 2026-12-17).
                "base_code_version": commit.base.as_ref().map(|base| base.code_version.clone()),
                "current_records": commit.base.as_ref().map(|base| base.current_records),
                "content_fingerprint": commit.base.as_ref().map(|base| versions::fingerprint_text(base.fingerprint)),
                "partitions": {"built": built_sidos, "found_current": current_sidos, "requested": requested},
                "held": held, "lost_base_pins": lost,
                "every_pnu": every_pnu, "targets": targets,
                "served_parcels": read.served_parcels, "rows": rows, "read_millis": read.read_millis,
            "phase_millis": phases.0, "checks": checks,
                "sidos": sidos, "diff": diff, "renumbered": renumbered, "tags": tags,
                "duckdb_memory_limit_bytes": memory_limit,
                "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
                "seconds": started.elapsed().as_secs_f64(),
            }),
        )?;
        println!(
            "committed {table} a 시도 at a time: {} built, {} already at {wanted}, {} held, keys_changed={} in {:.0}s",
            built_sidos.len(),
            current_sidos.len(),
            held.len(),
            diff.keys(),
            started.elapsed().as_secs_f64()
        );
        return Ok(());
    }
    if as_of.is_some() && diff.keys() == 0 && moved.is_empty() && moved_code_or_edition.is_none() {
        write_summary(
            &summary_path,
            &json!({
                "job": kind.job, "engine": "duckdb", "table": table, "outcome": "unchanged",
                "pins": pins, "served_edition": edition, "shadow_of": shadow_build, "as_of": as_of,
                "base_as_of": base.as_ref().and_then(|base| base.as_of.clone()),
                "seconds": started.elapsed().as_secs_f64(),
            }),
        )?;
        println!("gold-versions {table} nothing to do: no input moved and no document changed since its base's instant");
        return Ok(());
    }
    let (fingerprint, current_records) = versions::after_digests(&commit, &diff, digests)?;
    // The kind's own explanation is judged at any size, so commits under the bound are recorded
    // too: several in a row while the bake is behind must not sum past its bound unexplained
    // (root ADR-0596).
    let recorded_explanation = whole_table_bounds(
        table.as_str(),
        base.as_ref(),
        (current_records, diff.keys()),
        max_loss,
        renumbered.as_ref(),
        || {
            Ok(match (&moved_code_or_edition, &explaining) {
                (Some(why), _) => Some(why.clone()),
                (None, Some(explanation)) => (explanation.explain)(
                    duck.connection(),
                    (diff.added, diff.changed, diff.removed),
                    max_loss,
                )?,
                (None, None) => None,
            })
        },
    )?;

    // Commit.
    let mut properties = commit_properties(
        &commit,
        (fingerprint, current_records),
        built_with,
        diff.keys(),
        None,
    )?;
    properties.insert(
        versions::BUILD_SCOPE_PROPERTY.to_owned(),
        versions::build_scope(every_pnu).to_owned(),
    );
    if let Some(as_of) = &as_of {
        properties.insert(AS_OF_PROPERTY.to_owned(), as_of.clone());
    }
    if let (Some(batch), Some(id)) = (batch_input, &chosen_batch) {
        properties.insert(batch.property.to_owned(), id.clone());
    }
    let snapshot = versions::append(
        committer
            .as_ref()
            .context("a run that commits has a committer")?,
        &catalog,
        &commit,
        &files,
        &run,
        properties,
        &diff,
    )
    .await?;
    drop(duck);
    let tags = versions::pin(&catalog, table, snapshot, &pins).await?;
    write_summary(
        &summary_path,
        &json!({
            "job": kind.job, "engine": "duckdb", "table": table, "outcome": "committed",
            "created_table": created, "snapshot_id": snapshot, "parent_snapshot_id": head,
            "version_seq": version_seq, "run": run, "pins": pins, "moved": moved,
            "served_edition": edition, "shadow_of": shadow_build, "code_version": code, "as_of": as_of,
            "input_batch": chosen_batch, "lost_base_pins": lost,
            "every_pnu": every_pnu, "targets": targets, "recorded_explanation": recorded_explanation,
            "served_parcels": read.served_parcels, "rows": rows, "read_millis": read.read_millis,
            "phase_millis": phases.0, "checks": checks,
            "sidos": sidos,
            "diff": diff, "renumbered": renumbered, "current_records": current_records,
            "content_fingerprint": versions::fingerprint_text(fingerprint),
            "files": files.len(), "tags": tags, "duckdb_memory_limit_bytes": memory_limit,
            "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
            "seconds": started.elapsed().as_secs_f64(),
        }),
    )?;
    println!(
        "committed {table}: snapshot {snapshot} version_seq={version_seq} keys_changed={} \
         (added {}, changed {}, removed {}) current_records={current_records} in {:.0}s",
        diff.keys(),
        diff.added,
        diff.changed,
        diff.removed,
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

/// The milliseconds a run spent in each phase of its 시도 (`load`, `targets`, `build`, `diff`,
/// `stage`, `commit`), summed over them: what the summary shows of where a run's time went.
#[derive(Debug, Default)]
struct Phases(std::collections::BTreeMap<&'static str, u64>);

impl Phases {
    fn add(&mut self, phase: &'static str, since: Instant) {
        *self.0.entry(phase).or_default() +=
            u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
    }
}

/// A 시도 a refusal holds: its rows stay as the head records them, at the version it stood at, and
/// the run goes on with the next 시도 (coordinator 2026-12-10, "always partial"; root ADR-0615
/// 2026-12-10 addendum). The refusal is the table's failed check of its gate or of the 시도's result
/// checks, and the run's summary names the 시도 and why; the next run that builds a new version
/// judges it again.
fn hold(table: &str, sido: &str, why: String) -> Value {
    println!("held 시도 {sido} of {table}: {why}");
    json!({"sido": sido, "why": why})
}

/// The pins the rebuild contract's `pins_from` of `replaced` names (root ADR-0190, ADR-0564 §6):
/// the snapshots the followed Gold's build read of those inputs; none when it names none.
async fn host_pins(
    catalog: &IcebergRestCatalog,
    replaced: &str,
) -> anyhow::Result<BTreeMap<String, i64>> {
    let contract: Value = serde_json::from_str(REBUILD_CONTRACT)?;
    let from = &contract["tables"][replaced]["pins_from"];
    if from.is_null() {
        return Ok(BTreeMap::new());
    }
    let host = from["gold_table"].as_str().with_context(|| {
        format!("the rebuild contract's pins_from of {replaced} names no gold_table")
    })?;
    let host_versions = lakehouse_domain::versions_of(host)
        .with_context(|| format!("{host} has no versions table to pin {replaced}'s inputs to"))?;
    // The followed build: once the followed Gold's versions table serves its readers itself (the
    // building profile on AWS, root ADR-0646 PR 4a), that table's base commit, whose pins its build
    // read (the build tag names it); while it shadows the host Gold, the host Gold's build-tag
    // commit, as the shadow reads it (root ADR-0564 §6).
    let (source, build, recorded) = if serves_itself(host_versions) {
        // A followed table with no build yet is an input not ready: the run waits for its first
        // build, as for an input with no snapshot.
        let not_ready = || anyhow::Error::new(versions::InputNotReady(host_versions.to_owned()));
        let history = catalog
            .load_main_snapshot_history(
                foundation_publisher_core::lakehouse_catalog::contract_table(host_versions)?,
            )
            .await?
            .ok_or_else(not_ready)?;
        let base = versions::base(&history)?.ok_or_else(not_ready)?;
        (host_versions, base.snapshot_id, base.pins)
    } else {
        let shadow = versions::shadow_of(catalog, host_versions, host)
            .await?
            .with_context(|| format!("{host} has no build to pin {replaced}'s inputs to"))?;
        (host, shadow.build, shadow.pins)
    };
    let mut pins = BTreeMap::new();
    for input in from["inputs"]
        .as_array()
        .with_context(|| format!("the pins_from of {replaced} names no inputs"))?
    {
        let input = input
            .as_str()
            .context("a pins_from input is not a table name")?;
        let snapshot = recorded
            .get(input)
            .with_context(|| format!("{source} build {build} records no pin of {input}"))?;
        pins.insert(input.to_owned(), *snapshot);
    }
    Ok(pins)
}

/// Whether the versions table `table`'s own build serves its readers (`Serves::Table` of itself):
/// no run of it is a shadow, so its own commits are the build a follower pins to.
fn serves_itself(table: &str) -> bool {
    KIND_BUILDS.iter().any(|kind| {
        kind.table == table && matches!(kind.lane, Serves::Table(served) if served == table)
    })
}

/// The 시군구 (the first five digits) of `sido`'s changed keys in `targets`.
fn target_parts(
    connection: &foundation_publisher_silver::duckdb::Connection,
    sido: &str,
) -> anyhow::Result<Vec<String>> {
    Ok(connection
        .prepare(&format!(
            "SELECT DISTINCT substr(pnu, 1, 5) FROM targets WHERE {} ORDER BY 1",
            sido_range(sido)?
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?)
}

/// The properties every commit of a kind's table records: its number, the table's current rows and
/// fingerprint after it, what it was built from (and the current tables it read beside its inputs)
/// and the keys it changed.
fn commit_properties(
    commit: &Commit<'_>,
    (fingerprint, current_records): ((u64, u128), u64),
    (from, currents): (&versions::BuiltFrom, &BTreeMap<String, i64>),
    keys_changed: u64,
    as_of: Option<&str>,
) -> anyhow::Result<std::collections::BTreeMap<String, String>> {
    let mut properties = std::collections::BTreeMap::from([
        (
            VERSION_SEQ_PROPERTY.to_owned(),
            commit.version_seq.to_string(),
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
            versions::pins_property(&from.pins)?,
        ),
        (
            versions::CURRENT_SNAPSHOTS_PROPERTY.to_owned(),
            versions::pins_property(currents)?,
        ),
        (KEYS_CHANGED_PROPERTY.to_owned(), keys_changed.to_string()),
        (CODE_VERSION_PROPERTY.to_owned(), from.code_version.clone()),
        (
            SERVED_EDITION_PROPERTY.to_owned(),
            from.served_edition.clone(),
        ),
    ]);
    if let Some(as_of) = as_of {
        properties.insert(AS_OF_PROPERTY.to_owned(), as_of.to_owned());
    }
    Ok(properties)
}

/// The 시도 the head's rows lie in (a removal marker's too: a superset of its current rows').
pub(crate) fn head_sidos(
    connection: &foundation_publisher_silver::duckdb::Connection,
    table: &str,
    head: i64,
) -> anyhow::Result<BTreeSet<String>> {
    connection
        .prepare(&format!(
            "SELECT DISTINCT substr(pnu, 1, 2) FROM {pinned}",
            pinned = foundation_publisher_silver::duckdb_parquet_stage::table_at(
                table,
                lakehouse_infrastructure::SnapshotPin::head(head)
            )?
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<BTreeSet<_>, _>>()
        .context("DuckDB failed to read the head's 시도")
}

/// The run's spool directory, removed when the run ends, failed or not (the runs a disk keeps hold
/// summaries and logs, not spools).
pub(crate) struct Spool(std::path::PathBuf);

impl Spool {
    pub(crate) fn new(path: std::path::PathBuf) -> anyhow::Result<Self> {
        if path.exists() {
            std::fs::remove_dir_all(&path)
                .with_context(|| format!("cannot clear {}", path.display()))?;
        }
        std::fs::create_dir_all(&path)
            .with_context(|| format!("cannot create {}", path.display()))?;
        Ok(Self(path))
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    /// Empties the directory.
    pub(crate) fn clear(&self) -> anyhow::Result<()> {
        std::fs::remove_dir_all(&self.0)
            .with_context(|| format!("cannot clear {}", self.0.display()))?;
        std::fs::create_dir_all(&self.0)
            .with_context(|| format!("cannot create {}", self.0.display()))
    }
}

/// The identity of a run's spool in the work store.
///
/// The run's ([`versions::run_id`]: the table, its pins, the code and the edition) and, for a
/// time-dependent kind, the instant it is built as of.
fn spool_key(run: &str, as_of: Option<&str>) -> String {
    use sha2::Digest as _;
    match as_of {
        None => run.to_owned(),
        Some(instant) => {
            let digest = format!("{:x}", sha2::Sha256::digest(instant.as_bytes()));
            format!("{run}-{}", &digest[..12])
        }
    }
}

/// The spool a run of this identity kept, downloaded into `session` and `spool`.
///
/// `None` when the store holds none or it cannot be read: the run reads its inputs, as a run with
/// no store does.
async fn fetch_kept(
    store: &SpoolStore,
    session: &Spool,
    spool: &Spool,
) -> anyhow::Result<Option<Manifest>> {
    let at = Instant::now();
    let fetched = async {
        let Some(manifest) = store.manifest().await? else {
            return anyhow::Ok(None);
        };
        store.fetch(&manifest, session.path(), spool.path()).await?;
        Ok(Some(manifest))
    }
    .await;
    match fetched {
        Ok(Some(manifest)) => {
            println!(
                "gold-versions fetched the spool a run of these inputs kept: {} bytes in {:.0} s",
                manifest.bytes,
                at.elapsed().as_secs_f64()
            );
            Ok(Some(manifest))
        }
        Ok(None) => Ok(None),
        Err(error) => {
            eprintln!(
                "gold-versions could not fetch its kept spool, so it reads its inputs again: {error:#}"
            );
            session.clear()?;
            spool.clear()?;
            Ok(None)
        }
    }
}

/// The run's `DuckDB` session, with the kept spool's database when one was fetched.
///
/// A kept database that does not import leaves a new empty session and an empty spool directory,
/// and the run reads its inputs.
fn open_session(
    work: &Path,
    read: &LakehouseRead,
    fetched: Option<Manifest>,
    session: &Spool,
    spool: &Spool,
) -> anyhow::Result<(DuckDbParquetStage, Option<Manifest>)> {
    let duck = DuckDbParquetStage::open_reading_lakehouse(work, read)?;
    let Some(manifest) = fetched else {
        return Ok((duck, None));
    };
    let at = Instant::now();
    let imported =
        kind_versions_spool_store::import_session(duck.connection(), session.path(), &manifest);
    session.clear()?;
    match imported {
        Ok(()) => {
            println!(
                "gold-versions took back its kept spool in {:.0} s",
                at.elapsed().as_secs_f64()
            );
            Ok((duck, Some(manifest)))
        }
        Err(error) => {
            eprintln!(
                "gold-versions could not import its kept spool, so it reads its inputs again: {error:#}"
            );
            drop(duck);
            spool.clear()?;
            Ok((
                DuckDbParquetStage::open_reading_lakehouse(work, read)?,
                None,
            ))
        }
    }
}

/// Keeps the spool just read in the work store for a restart of this run.
///
/// A spool not kept costs a restart its reads, never the run: a failure is said and the run goes on.
async fn keep_spool(
    store: &SpoolStore,
    exported: anyhow::Result<Option<Exported>>,
    spooled: &Spooled,
    session: &Spool,
    spool: &Spool,
) {
    let at = Instant::now();
    let kept = async {
        let Some(exported) = exported? else {
            println!("gold-versions keeps no spool: its session holds a temporary macro");
            return anyhow::Ok(None);
        };
        let (session_files, session_bytes) =
            kind_versions_spool_store::files_under(session.path())?;
        let (spool_files, spool_bytes) = kind_versions_spool_store::files_under(spool.path())?;
        let manifest = Manifest {
            format: kind_versions_spool_store::FORMAT,
            spooled: spooled.clone(),
            temp_tables: exported.temp_tables,
            temp_views: exported.temp_views,
            session_files,
            spool_files,
            bytes: session_bytes + spool_bytes,
        };
        store.keep(&manifest, session.path(), spool.path()).await?;
        Ok(Some(manifest.bytes))
    }
    .await;
    match kept {
        Ok(Some(bytes)) => println!(
            "gold-versions kept its spool in the work store: {bytes} bytes in {:.0} s",
            at.elapsed().as_secs_f64()
        ),
        Ok(None) => {}
        Err(error) => eprintln!(
            "gold-versions did not keep its spool, so a restart reads its inputs again: {error:#}"
        ),
    }
    // The export's files are kept or no longer needed: the disk is the build's.
    if let Err(error) = session.clear() {
        eprintln!("gold-versions could not clear its spool export: {error:#}");
    }
}

impl Drop for Spool {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests;
