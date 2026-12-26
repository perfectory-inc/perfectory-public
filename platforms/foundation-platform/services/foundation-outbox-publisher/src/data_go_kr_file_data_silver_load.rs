//! `load-data-go-kr-file-data-silver`: the Silver half of the data.go.kr bulk files.
//!
//! the AWS lane's `run-data-go-kr-file-data-silver` runs it after `plan-silver-load-objects` fetched, per table, the
//! Bronze files its commits do not record. For each file, in plan order, `DuckDB` inside the publisher builds the
//! edition's rows (`foundation_publisher_silver::data_go_kr_file_data_stage`) and compares them with the table's
//! pass: its head and the rows the editions before it in the run added. The new and changed keys and the removal
//! markers of every edition of a table are appended in one Iceberg commit per table that records each file
//! (the head is read through, as each edition reads only its periods). A table whose links a 법정동 code
//! change can move then records the change table's snapshot its links were made against; a table no file was loaded
//! into, whose last such record is an earlier snapshot, has the rows under the changed codes linked again. It was
//! the Spark job `data_go_kr_file_data.py`. The last stdout line is `data-go-kr-file-data-summary-json {json}`, the
//! one the Spark job printed.
//!
//! `run-data-go-kr-file-data-silver` is the lane's one command on AWS (config/aws-platform.contract.json
//! collect.lanes): a plan per file of the contract (`silver_load_lane::run_passes`, each file's own
//! window and bound), this load, the late check and the outcome line, as the AWS lane's `run-data-go-kr-file-data-silver` does on
//! the host. The load runs even when no file is owed: it also follows the 법정동 code changes, which start the
//! lane as a new edition does.
//!
//! An entry of JSON lines (`format: json_lines`, the notice lanes) is one SQL over an object's lines that makes
//! a relation per table; each table appends its new and changed keys, and the entry's own table, the read
//! record its plan is decided from, is committed after the others (`data_go_kr_file_data_stage::stage_lines`).
//! A run whose files link no place pins no place inputs.
//!
//! Each file loads or is held on its own (`silver_load_lane::Held`): one whose bytes, header, rows, key or size its
//! contract refuses is left out with its reason, the other files of the run commit, and the run ends failed naming
//! it. Its Bronze object stays owed, so it is judged again each run until the contract takes it or a later edition
//! that replaces its rows loads, which records it with no rows. An error that is not of the file (the catalog, the
//! store, the links' inputs) is the run's, and the run is asked for again.
//!
//! A lane loads the files of one job: the files that name no `own_job`, or, when the lane's
//! environment names a job ([`JOB_ENV`]), the files that name it (the registered factories' lane).

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
    sync::Mutex,
    time::Instant,
};

use anyhow::Context;
use chrono::{DateTime, Utc};
use foundation_publisher_core::{
    lakehouse_catalog::CatalogSettings,
    lakehouse_data_commit::LakehouseDataCommitter,
    pipes,
    refusal::{is_refused, Refused},
};
use foundation_publisher_silver::{
    data_go_kr_file_data_stage::{
        affected_filter, changed, changed_prefixes, changed_relation, changes, current,
        edition_filter, file_values, follow_read, follow_record, keyed, last_followed, link,
        link_breakdown, linked, newest_period_rows, planned_files, read_file, relinked,
        snapshot_of, stage_lines, staged_edition, FileDataSource, FileEntry, PlaceInputs,
        PlaceLink, PlannedFile, SHRINK_GATE,
    },
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, PYTHON_VALUES_SQL},
    place_identity_stage::{self, PlacePins, TITLE_TABLE},
    process_memory,
    silver_load_plan::plan_dirs,
};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};

use crate::{
    gold_versions_support::served_edition,
    silver_load_lane::{
        contract, locked, seconds, Held, HeldObject, LanePlan, Pass, PlanSource, TablePass,
    },
};
use foundation_shared_kernel::settings;

const PLAN_ROOT_ENV: &str = "FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA_PLAN_ROOT";
/// The lane's work directory on AWS (collect_lane.py gives `<env_prefix>_OUTPUT_DIR`).
const LANE_OUTPUT_ENV: &str = "FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA_SILVER_OUTPUT_DIR";
/// The relation `changes` leaves an edition's or a follow's rows to append in.
const CHANGES: &str = "file_changes";
/// The environment name of the job whose files a lane loads (`collect.lanes.<lane>.environment.JOB`).
const JOB_ENV: &str = "FOUNDATION_PLATFORM_DATA_GO_KR_FILE_DATA_SILVER_JOB";

/// The lane's job (a setting is a clap argument).
#[derive(clap::Args, Clone, Debug, Default)]
struct FileJob {
    /// The `own_job` whose files this lane loads; unset for the files that name none.
    #[arg(id = "data_go_kr_file_data_silver_job", long = "data-go-kr-file-data-silver-job", env = JOB_ENV)]
    job: Option<String>,
}

/// The files of the lane's job.
fn source() -> anyhow::Result<FileDataSource> {
    let job = settings::load::<FileJob>()?.job;
    FileDataSource::compiled_for(job.as_deref())
}

struct Run {
    source: FileDataSource,
    committer: LakehouseDataCommitter,
    catalog: IcebergRestCatalog,
    /// The place-identity inputs, pinned when a file of the job links a place.
    pins: Option<PlacePins>,
    ingested_at: DateTime<Utc>,
}

/// `result`, its error one of the file itself, which the same file meets again: the file is held ([`load`]).
fn of_the_file<T>(result: anyhow::Result<T>) -> anyhow::Result<T> {
    result.map_err(|error| Refused(format!("{error:#}")).into())
}

/// Each table's pass of the run, by table name.
type Passes = BTreeMap<String, TablePass>;

impl Run {
    fn pins(&self) -> anyhow::Result<&PlacePins> {
        self.pins
            .as_ref()
            .context("no file of the job links a place, so the run pinned no place inputs")
    }

    /// The place-identity inputs, or `None` when no file of the job links a place.
    fn place(&self) -> anyhow::Result<Option<PlaceInputs<'_>>> {
        let Some(pins) = &self.pins else {
            return Ok(None);
        };
        Ok(Some(PlaceInputs {
            pins,
            title_contract: contract(TITLE_TABLE.as_str())?,
        }))
    }

    /// `table`'s pass, opened on first use: compared, its head read through, since an edition reads
    /// only its own periods of it.
    async fn pass<'p>(
        &self,
        passes: &'p mut Passes,
        stage: &Mutex<DuckDbParquetStage>,
        table: &str,
    ) -> anyhow::Result<&'p mut TablePass> {
        if !passes.contains_key(table) {
            let table_contract = contract(table)?;
            // A table is born on its first commit: the deploy's lakehouse
            // migration leaves an absent table to the load that makes it, as the Spark job made it.
            self.committer
                .create_table_if_absent(table_contract)
                .await?;
            let pass =
                TablePass::open_read(&self.catalog, Some(&self.committer), stage, table_contract)
                    .await?;
            passes.insert(table.to_owned(), pass);
        }
        passes
            .get_mut(table)
            .with_context(|| format!("{table} has no pass"))
    }

    /// Compares one edition with its table's pass and adds its changes; the summary line of it.
    fn load(
        &self,
        stage: &Mutex<DuckDbParquetStage>,
        pass: &mut TablePass,
        file: &FileEntry,
        planned: &PlannedFile,
    ) -> anyhow::Result<Value> {
        let started = Instant::now();
        let table_contract = contract(&file.table())?;
        let (mut line, unkept) = {
            let stage = &*locked(stage)?;
            let file = &of_the_file(file.as_laid_out(&planned.path))?;
            of_the_file(file.check_bronze_key(planned))?;
            let read = of_the_file(read_file(stage, file, &planned.path))?;
            let rows = read.rows;
            of_the_file(file_values(stage, file, planned))?;
            let snapshot = of_the_file(snapshot_of(stage, file, table_contract, planned))?;
            of_the_file(keyed(stage, file))?;
            let before = newest_period_rows(stage, file, table_contract, pass.current())?;
            let held = current(
                stage,
                file,
                table_contract,
                pass.current(),
                &edition_filter(file)?,
            )?;
            // A new period of a file has no row of its own yet: it is judged from the newest one before it. An
            // earlier edition received after it is not a shrink of it.
            let earlier = planned.ledger["earlier_edition"] == true;
            let previous = if held == 0 && !earlier { before } else { held };
            of_the_file(file.check_bounds(rows, previous))?;
            link(stage, file, "file_keyed", self.place()?)?;
            staged_edition(stage, table_contract, planned, &snapshot, self.ingested_at)?;
            let found = changes(stage, file, table_contract, &snapshot, self.ingested_at)?;
            let mut line = json!({
                "dataset": file.slug,
                "object": planned.object_key,
                "source_snapshot_id": snapshot,
                "rows": rows,
                "appended": found.appended,
                "removed": found.removed,
            });
            if file.place_link()?.followed() {
                let linked = linked(stage, file.place_link()?)?;
                line["linked"] = json!(linked);
                #[allow(clippy::cast_precision_loss)]
                let rate =
                    (rows > 0).then(|| (linked as f64 / rows as f64 * 10_000.0).round() / 10_000.0);
                line["link_rate"] = json!(rate);
                let (by_basis, unresolved_reasons) = link_breakdown(stage, file.place_link()?)?;
                if !by_basis.is_empty() {
                    line["by_basis"] = json!(by_basis);
                    line["unresolved_reasons"] = json!(unresolved_reasons);
                }
            }
            (line, read.unkept())
        };
        // The records of blank cells the file holds: read, and no row (the table's row account).
        pass.unkept().unkept(&unkept);
        pass.add(
            stage,
            std::slice::from_ref(&planned.object_key),
            Some(CHANGES),
        )?;
        line["seconds"] = json!(seconds(started));
        Ok(line)
    }

    /// Stages one object of a JSON lines entry and adds, to each table it loads, the rows that table
    /// appends; the summary line of it.
    async fn load_lines(
        &self,
        stage: &Mutex<DuckDbParquetStage>,
        passes: &mut Passes,
        file: &FileEntry,
        planned: &PlannedFile,
    ) -> anyhow::Result<Value> {
        let started = Instant::now();
        let relations = file.relations()?;
        for (_, table) in &relations {
            self.pass(passes, stage, table).await?;
        }
        let snapshot = of_the_file(stage_lines(
            &*locked(stage)?,
            file,
            planned,
            self.ingested_at,
        ))?;
        let mut tables = Vec::with_capacity(relations.len());
        for (relation, table) in &relations {
            let pass = passes
                .get_mut(table)
                .with_context(|| format!("{table} has no pass"))?;
            let found = changed(&*locked(stage)?, relation, contract(table)?, pass.current())?;
            pass.add(
                stage,
                std::slice::from_ref(&planned.object_key),
                Some(changed_relation(relation).as_str()),
            )?;
            tables.push(json!({"table": table, "rows": found.rows, "appended": found.appended}));
        }
        Ok(json!({
            "dataset": file.slug,
            "object": planned.object_key,
            "source_snapshot_id": snapshot,
            "tables": tables,
            "seconds": seconds(started),
        }))
    }

    /// Loads each of `files` into its table's pass, or holds it with its reason; the summary line of each loaded, and
    /// the tables whose links the run made at its pin.
    async fn load_files(
        &self,
        stage: &Mutex<DuckDbParquetStage>,
        passes: &mut Passes,
        files: &[PlannedFile],
        held: &mut Held,
    ) -> anyhow::Result<(Vec<Value>, BTreeSet<String>)> {
        let mut followed = BTreeSet::new();
        let mut editions = Vec::with_capacity(files.len());
        for planned in files {
            let file = self.source.file(&planned.slug)?;
            let mut hold = |error: anyhow::Error| {
                // An error that is not of the file is the run's.
                if !is_refused(&error) {
                    return Err(error);
                }
                let reason = HeldObject {
                    name: file.slug.clone(),
                    why: format!("{error:#}"),
                };
                held.insert(planned.object_key.clone(), reason);
                Ok(())
            };
            if file.json_lines()? {
                match self.load_lines(stage, passes, file, planned).await {
                    Ok(line) => editions.push(line),
                    Err(error) => hold(error)?,
                }
                continue;
            }
            let pass = self.pass(passes, stage, &file.table()).await?;
            // A file whose rows are not wanted is recorded with none: the plan owes it no more.
            if file.recorded_without_rows(contract(&file.table())?, planned) {
                pass.add(stage, std::slice::from_ref(&planned.object_key), None)?;
                editions.push(json!({"dataset": file.slug, "object": planned.object_key, "recorded_without_rows": true}));
                continue;
            }
            match self.load(stage, pass, file, planned) {
                Ok(line) => editions.push(line),
                Err(error) => {
                    hold(error)?;
                    continue;
                }
            }
            if file.replaces_its_rows(contract(&file.table())?) {
                // The editions before it, planned first and held: their rows are not wanted any more.
                let replaced = held
                    .iter()
                    .filter(|(_, reason)| reason.name == file.slug)
                    .map(|(object, _)| object.clone())
                    .collect::<Vec<_>>();
                if !replaced.is_empty() {
                    pass.add(stage, &replaced, None)?;
                    held.retain(|object, _| !replaced.contains(object));
                    pipes::drop_refusals(SHRINK_GATE, &file.table());
                }
            }
            if file.place_link()?.followed() {
                followed.insert(file.table());
            }
        }
        Ok((editions, followed))
    }

    /// Links again the rows of `file` a code change since its last record can move, every row when
    /// another rule linked them, in its table's pass; the summary line of it, or `None` when the table
    /// was never loaded or its links are as of the pin.
    async fn follow(
        &self,
        stage: &Mutex<DuckDbParquetStage>,
        passes: &mut Passes,
        file: &FileEntry,
    ) -> anyhow::Result<Option<Value>> {
        let started = Instant::now();
        let table = file.table();
        // A table no edition was ever loaded into has no links to follow.
        let Some(recorded) = self
            .catalog
            .load_ingested_batch_objects(
                foundation_publisher_core::lakehouse_catalog::contract_table(&table)?,
            )
            .await?
        else {
            return Ok(None);
        };
        let after = self.pins()?.code_changes;
        let before = last_followed(recorded.iter().map(String::as_str));
        if before == Some(after) {
            return Ok(None);
        }
        let table_contract = contract(&table)?;
        let pass = self.pass(passes, stage, &table).await?;
        if pass.head().is_none() {
            return Ok(None);
        }
        let mut line = {
            let stage = &*locked(stage)?;
            let prefixes = match before {
                Some(before) => changed_prefixes(stage, before, after)?,
                None => None,
            };
            let affected = affected_filter(file.place_link()?, prefixes.is_some());
            let checked = current(
                stage,
                file,
                table_contract,
                pass.current(),
                follow_read(table_contract, &affected),
            )?;
            relinked(
                stage,
                file,
                table_contract,
                &affected,
                self.place()?,
                self.ingested_at,
            )?;
            // The same keys on both sides: only the rows whose link moved, and no marker.
            let found = changes(stage, file, table_contract, "", self.ingested_at)?;
            anyhow::ensure!(
                found.removed == 0,
                "{table}: a follow made {} removal markers",
                found.removed
            );
            json!({
                "dataset": file.slug,
                "from_snapshot": before,
                "to_snapshot": after,
                "prefixes": prefixes,
                "checked": checked,
                "appended": found.appended,
            })
        };
        pass.add(
            stage,
            &[follow_record(after, self.ingested_at)],
            Some(CHANGES),
        )?;
        line["seconds"] = json!(seconds(started));
        Ok(Some(line))
    }
}

/// Loads the plans under `PLAN_ROOT` (the host's cycle) and prints the summary line.
pub(crate) async fn run() -> anyhow::Result<()> {
    let pass = load(Path::new(&settings::required(PLAN_ROOT_ENV)?), Held::new()).await?;
    anyhow::ensure!(
        pass.held.is_empty(),
        "not every file loaded: {:?}",
        pass.held
    );
    Ok(())
}

/// The lane's command (`silver_load_lane::run_passes`): a plan per file, load, late check, outcome line.
///
/// # Errors
/// As `run_passes`.
pub(crate) async fn run_lane() -> anyhow::Result<()> {
    let source = source()?;
    let sources = source
        .files
        .iter()
        .map(|file| {
            let (window_days, max_objects) = file.silver_load()?;
            Ok(PlanSource {
                table: file.table(),
                slugs: file.source_slugs()?,
                window_days,
                max_objects,
                left_in_bronze: file.left_in_bronze().map(str::to_owned),
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let lane = LanePlan {
        name: "data-go-kr-file-data-silver",
        sources,
        work: Path::new(&settings::required(LANE_OUTPUT_ENV)?).join("plans"),
        always_load: true,
    };
    crate::silver_load_lane::run_passes(&lane, |plan_root, held| async move {
        load(&plan_root, held).await
    })
    .await
}

/// Loads every file the plans under `plan_root` fetched, follows the code changes, commits each table once, and
/// prints the summary line; whether a commit was made, and the files no load could take: those the run `held` before,
/// less the ones an edition here took the place of, and this pass's own.
#[allow(clippy::too_many_lines)] // the run in its order: pins, files, follows, commits, report
async fn load(plan_root: &Path, mut held: Held) -> anyhow::Result<Pass> {
    let started = Instant::now();
    let source = source()?;
    let files = planned_files(&plan_dirs(plan_root)?, &source)?;
    let committer = LakehouseDataCommitter::from_env().await?;
    // The catalog the environment names: the current one, or Lakekeeper with the lane's client.
    let catalog = CatalogSettings::from_env()?.rest_catalog().await?;
    let stage = Mutex::new(DuckDbParquetStage::open_reading_lakehouse(
        plan_root,
        &LakehouseRead::from_env()?,
    )?);
    locked(&stage)?
        .connection()
        .execute_batch(PYTHON_VALUES_SQL)
        .context("DuckDB refused the value readers")?;
    // Each place-identity input is read at its head now, once a run, when a file of the job links a
    // place.
    let mut links = false;
    for file in &source.files {
        links |= file.place_link()? != PlaceLink::Unlinked;
    }
    let pins = if links {
        let pins = PlacePins::pin(&catalog, served_edition(&catalog).await?).await?;
        place_identity_stage::load_reference(&*locked(&stage)?, &pins)?;
        Some(pins)
    } else {
        None
    };
    // One instant for the run, to the second, as the Spark job took one.
    let ingested_at = DateTime::from_timestamp(Utc::now().timestamp(), 0)
        .context("the clock names no instant")?;
    let run = Run {
        source,
        committer,
        catalog,
        pins,
        ingested_at,
    };
    let mut passes = Passes::new();
    let (editions, mut followed) = run
        .load_files(&stage, &mut passes, &files, &mut held)
        .await?;
    // The links of a loaded table were made against the change table at the run's pin: the next
    // follow starts there.
    for table in &followed {
        let pass = passes
            .get_mut(table)
            .with_context(|| format!("{table} has no pass"))?;
        pass.add(
            &stage,
            &[follow_record(run.pins()?.code_changes, run.ingested_at)],
            None,
        )?;
    }
    let mut follows = Vec::new();
    for file in &run.source.files {
        // A table this run linked at the pin already, by an edition or another file's follow, records
        // the pin in this pass: as a commit per edition made its next follow find nothing to do.
        if !file.place_link()?.followed() || followed.contains(&file.table()) {
            continue;
        }
        if let Some(line) = run.follow(&stage, &mut passes, file).await? {
            followed.insert(file.table());
            follows.push(line);
        }
    }
    let mut commits = Vec::with_capacity(passes.len());
    let mut changed = false;
    // A file's own table, the record its plan is decided from, is committed after the other tables
    // its objects load: an object it records is one every other table holds.
    let planned_from = run
        .source
        .files
        .iter()
        .map(FileEntry::table)
        .collect::<BTreeSet<_>>();
    let (others, records): (Vec<_>, Vec<_>) = passes
        .into_iter()
        .partition(|(table, _)| !planned_from.contains(table));
    for (table, pass) in others.into_iter().chain(records) {
        let commit = pass.commit(&run.committer, &stage).await?;
        changed |= commit.appended;
        commits
            .push(json!({"table": table, "appended": commit.appended, "objects": commit.objects}));
    }
    drop(stage);
    let summary = json!({
        "job": "load-data-go-kr-file-data-silver",
        "engine": "duckdb",
        "status": "loaded",
        "editions": editions,
        "follows": follows,
        "held": held.iter().map(|(object, reason)| json!({
            "dataset": reason.name, "object": object, "why": reason.why,
        })).collect::<Vec<_>>(),
        "commits": commits,
        "place_pins": run.pins.as_ref().map(PlacePins::summary),
        "seconds": seconds(started),
        // The unit's limit is set from this: the most its cgroup held this run.
        "memory_peak_bytes": process_memory::cgroup_peak_bytes(),
    });
    println!("data-go-kr-file-data-summary-json {summary}");
    Ok(Pass {
        changed,
        held,
        seen: Vec::new(),
    })
}

#[cfg(test)]
mod tests;
