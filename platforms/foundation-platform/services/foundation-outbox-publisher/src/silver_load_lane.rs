//! What every Bronze-object Silver load lane shares: a table's part of a pass (`TablePass`: the head the pass
//! commits on, read once, the rows its objects add, and one commit per table per pass that records every object of
//! the pass and, for an index table, the media keys its rows name), and the lane's one command on AWS: the plan
//! (`plan-silver-load-objects`' own code) and the load in passes of the contract's `max_objects` until nothing is
//! owed, then the outcome line with what a person must see.
//!
//! A run does all its work and then ends: on AWS no schedule comes back for what
//! one pass left, only a collector's next change, so a first fill (a switch's rebuild from Bronze) would otherwise
//! stop at one pass. Each pass holds one plan's objects on disk and in the stage, the bound the host's run had.
//! The industrial land sale notices (W109e) and the ILIS industrial-complex notices (W109f) run through it.

use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard},
    time::Instant,
};

use anyhow::Context;
use chrono::{DateTime, Utc};
use foundation_publisher_core::code_change::{self, recorded_as};
use foundation_publisher_core::lakehouse_data_commit::{
    row_account::WHOLE, AppendOutcome, Cells, DataAppend, LakehouseDataCommitter, Reason,
    RowAccount, Unit,
};
use foundation_publisher_core::received_through::received_through;
use foundation_publisher_silver::{
    duckdb_parquet_stage::DuckDbParquetStage,
    row_account_count::{rows_by_group, staged_account},
    silver_changes::ResultChecks,
    silver_load_pass::{rows_at_head, HeadRows, PassRows},
    silver_load_plan::day_of_snapshot,
};
use lakehouse_domain::{industrial_complex_lakehouse_contracts, LakehouseTableContract};
use lakehouse_infrastructure::IcebergRestCatalog;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(crate) fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("no contract for {table}"))
}

pub(crate) use foundation_publisher_silver::silver_load_pass::{head, input_pin, pinned};

/// Seconds since `started`, to a tenth.
pub(crate) fn seconds(started: Instant) -> f64 {
    (started.elapsed().as_secs_f64() * 10.0).round() / 10.0
}

pub(crate) fn locked(
    stage: &Mutex<DuckDbParquetStage>,
) -> anyhow::Result<MutexGuard<'_, DuckDbParquetStage>> {
    stage
        .lock()
        .map_err(|_| anyhow::anyhow!("an earlier step of the load panicked"))
}

/// The result checks of one table over the run's objects.
#[derive(Default)]
pub(crate) struct TableChecks {
    objects: u64,
    rows: u64,
    /// Objects whose commit added another count of records than the rows staged for them: an
    /// object committed alone, or every unit of a pass whose one commit did.
    uncommitted: Vec<String>,
    duplicate_keys: u64,
    missing_required: u64,
    /// The units the table's pass took, and the rows they staged: what its one commit must add.
    passed: Vec<String>,
    passed_rows: u64,
}

impl TableChecks {
    /// One object committed alone: its checks and the records its commit added.
    pub(crate) fn add(&mut self, object: &str, checks: ResultChecks, added: u64) {
        self.count(checks);
        if added != checks.rows {
            self.uncommitted.push(object.to_owned());
        }
    }

    /// One unit of a pass: its checks, and whether the pass took it (a unit the table records
    /// already is not taken: its rows are at the head).
    pub(crate) fn staged(&mut self, unit: &str, checks: ResultChecks, taken: bool) {
        self.count(checks);
        if taken {
            self.passed.push(unit.to_owned());
            self.passed_rows += checks.rows;
        }
    }

    /// The pass's one commit added `rows`: unless they are the rows its units staged, every unit
    /// of the pass is named.
    pub(crate) fn committed(&mut self, rows: u64) {
        if rows != self.passed_rows {
            self.uncommitted.append(&mut self.passed);
        }
    }

    const fn count(&mut self, checks: ResultChecks) {
        self.objects += 1;
        self.rows += checks.rows;
        self.duplicate_keys += checks.duplicate_keys;
        self.missing_required += checks.missing_required;
    }

    /// The Pipes `report_asset_check` lines of the table's three checks.
    pub(crate) fn pipes_lines(&self, table: &str) -> Vec<Value> {
        let asset = foundation_publisher_core::pipes::asset_key(table);
        let line = |check: &str, passed: bool, detail: Value| {
            foundation_publisher_core::pipes::asset_check(
                &asset,
                check,
                passed,
                foundation_publisher_core::pipes::Severity::Error,
                [
                    ("objects".to_owned(), json!(self.objects)),
                    ("rows".to_owned(), json!(self.rows)),
                    ("detail".to_owned(), detail),
                ],
            )
        };
        vec![
            line(
                "silver_load_rows",
                self.uncommitted.is_empty(),
                json!(self.uncommitted.join(" ")),
            ),
            line(
                "silver_load_key_unique",
                self.duplicate_keys == 0,
                json!(self.duplicate_keys),
            ),
            line(
                "silver_load_required_present",
                self.missing_required == 0,
                json!(self.missing_required),
            ),
        ]
    }
}

/// One table's part of a pass: the head the pass commits on, the objects the table records
/// already, the rows the pass's units added (`PassRows`) and the objects they came from. A unit is one object,
/// or one export built from several; [`Self::commit`] makes the table's one commit of the pass.
pub(crate) struct TablePass {
    contract: &'static LakehouseTableContract,
    head: Option<i64>,
    recorded: BTreeSet<String>,
    rows: PassRows,
    objects: Vec<String>,
    /// The code version the run re-derives under (`code_change::rebuild`): its objects are recorded under
    /// it and its commit names it.
    derivation: Option<String>,
    /// The table's rows at the head, read only by the commit's row account.
    head_rows: Option<HeadRows>,
    /// What the units say of the rows they read ([`Self::said`]).
    said: RowAccount,
}

/// What one table's commit of a pass did.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct PassCommit {
    /// Whether a snapshot was committed: false when the pass recorded no object for the table.
    pub(crate) appended: bool,
    /// The objects it recorded.
    pub(crate) objects: usize,
    /// The rows its files hold (`AppendOutcome::Appended`'s `added_records`); 0 when nothing was appended.
    pub(crate) rows: u64,
}

impl TablePass {
    /// Opens `contract`'s table for a pass. With `compared`, its rows at the head are read once, here: the units'
    /// rows are compared with them and the rows the units before added (`Self::current`).
    ///
    /// # Errors
    /// The table does not exist or cannot be read, or the stage refuses its rows (`PassRows::open`).
    pub(crate) async fn open(
        catalog: &IcebergRestCatalog,
        committer: Option<&LakehouseDataCommitter>,
        stage: &Mutex<DuckDbParquetStage>,
        contract: &'static LakehouseTableContract,
        compared: bool,
    ) -> anyhow::Result<Self> {
        Self::opened(
            catalog,
            committer,
            stage,
            contract,
            compared.then_some(true),
        )
        .await
    }

    /// [`Self::open`], compared, with the head read through rather than copied (`PassRows::open_read`): for a
    /// large table each unit reads only a part of.
    ///
    /// # Errors
    /// As [`Self::open`].
    pub(crate) async fn open_read(
        catalog: &IcebergRestCatalog,
        committer: Option<&LakehouseDataCommitter>,
        stage: &Mutex<DuckDbParquetStage>,
        contract: &'static LakehouseTableContract,
    ) -> anyhow::Result<Self> {
        Self::opened(catalog, committer, stage, contract, Some(false)).await
    }

    /// `copied`: `None` for a table the units are not compared with, else whether its head is copied.
    /// `committer`: `None` for a run that writes nothing (a verdict run), which builds no current table.
    async fn opened(
        catalog: &IcebergRestCatalog,
        committer: Option<&LakehouseDataCommitter>,
        stage: &Mutex<DuckDbParquetStage>,
        contract: &'static LakehouseTableContract,
        copied: Option<bool>,
    ) -> anyhow::Result<Self> {
        let table = contract.table_name;
        if let (Some(committer), Some(_)) = (committer, contract.current_table()) {
            // Built here when it never was and its history is small: the pass then
            // reads it from its first run on, and never the history.
            committer.follow_current_of(contract).await?;
        }
        let head = head(catalog, table).await?;
        let recorded = catalog
            .load_ingested_batch_objects(table)
            .await?
            .with_context(|| format!("{table} does not exist"))?;
        // The head, read once: the pass compares on it and the commit's row account counts it.
        let head_rows = match head {
            Some(snapshot) => Some(rows_at_head(catalog, contract, snapshot).await?),
            None => None,
        };
        let guard = locked(stage)?;
        let head_rows = head_rows.map(|rows| rows.open(&guard)).transpose()?;
        let rows = match head_rows.as_ref().map(HeadRows::relation).zip(copied) {
            Some((head, false)) => PassRows::open_read(&guard, contract, head)?,
            Some((head, true)) => PassRows::open(&guard, contract, Some(head))?,
            None => PassRows::open(&guard, contract, None)?,
        };
        drop(guard);
        Ok(Self {
            contract,
            head,
            recorded,
            rows,
            objects: Vec::new(),
            derivation: code_change::rebuild()?,
            head_rows,
            said: RowAccount::changing_of(Unit::Rows, contract),
        })
    }

    /// Where a unit counts the rows it read and did not pass on, each under its reason
    /// (`read(group, rows).dropped(group, reason, rows)`): the table's row account adds them to the
    /// rows the commit appends.
    pub(crate) fn said(&mut self) -> &mut RowAccount {
        &mut self.said
    }

    /// Says a unit's rows, all it read and not only the changed ones the pass appends: the day they were asked for and
    /// their cells. A document that finds no day of its 시도 on the table reads this one.
    ///
    /// # Errors
    /// Another text than a snapshot id.
    pub(crate) fn asked(
        &mut self,
        source_snapshot_id: &str,
        cells: &BTreeMap<String, Cells>,
    ) -> anyhow::Result<()> {
        self.said
            .cells(cells)
            .as_of(WHOLE, &day_of_snapshot(source_snapshot_id)?);
        Ok(())
    }

    /// The relation a unit's rows are compared with (`PassRows::current`).
    pub(crate) fn current(&self) -> &str {
        self.rows.current()
    }

    /// Whether the run loads its objects again under a new code version (`code_change::rebuild`).
    pub(crate) const fn rederives(&self) -> bool {
        self.derivation.is_some()
    }

    /// The table's rows at the head the pass commits on, a pinned relation; `None` for a table with no snapshot.
    pub(crate) fn head_rows(&self) -> Option<&str> {
        self.head_rows.as_ref().map(HeadRows::relation)
    }

    /// The snapshot the pass commits on; `None` for a table with none.
    pub(crate) const fn head(&self) -> Option<i64> {
        self.head
    }

    /// Adds a unit built from `objects`: its rows `relation` (none when it holds no row for the table) and the
    /// objects the table does not record, as the run records them (under its re-derivation's code version, if any).
    /// Nothing, and false, when the table records them all (an earlier run's commit landed): those rows are at
    /// the head already.
    ///
    /// # Errors
    /// What `PassRows::add` refuses.
    pub(crate) fn add(
        &mut self,
        stage: &Mutex<DuckDbParquetStage>,
        objects: &[String],
        relation: Option<&str>,
    ) -> anyhow::Result<bool> {
        let names: Vec<String> = objects
            .iter()
            .map(|object| recorded_as(object, self.derivation.as_deref()))
            .collect();
        let unrecorded = unrecorded(&names, &self.recorded);
        if unrecorded.is_empty() {
            return Ok(false);
        }
        if let Some(relation) = relation {
            self.rows.add(&*locked(stage)?, relation)?;
        }
        self.objects.extend(unrecorded);
        Ok(true)
    }

    /// The table's one commit of the pass, on the head the pass opened on: the pass's rows as files named after
    /// its objects, and a snapshot recording every one of them, in its summary and, for after expiry, in a table
    /// property of the same commit, and how far the table has then read what was received. Nothing when the pass
    /// recorded no object for the table.
    ///
    /// # Errors
    /// What `LakehouseDataCommitter::append_at_head` refuses (`HeadMoved` when another commit landed since the
    /// pass opened), and a ledger that cannot be read.
    pub(crate) async fn commit(
        self,
        committer: &LakehouseDataCommitter,
        stage: &Mutex<DuckDbParquetStage>,
    ) -> anyhow::Result<PassCommit> {
        let read = if self.objects.is_empty() {
            None
        } else {
            let held = self.recorded.iter().chain(&self.objects);
            received_through(held.map(String::as_str)).await?
        };
        self.commit_having_read(read, committer, stage).await
    }

    /// [`Self::commit`], `read` being how far the table has then read what was received.
    pub(crate) async fn commit_having_read(
        mut self,
        read: Option<(String, String)>,
        committer: &LakehouseDataCommitter,
        stage: &Mutex<DuckDbParquetStage>,
    ) -> anyhow::Result<PassCommit> {
        if self.objects.is_empty() {
            return Ok(PassCommit {
                appended: false,
                objects: 0,
                rows: 0,
            });
        }
        let table = self.contract.table_name;
        let shape = committer.table_shape(table).await?;
        let files = {
            let stage = &*locked(stage)?;
            // Rows two objects of the pass gave one key at one load instant: one stays, the others
            // are read and dropped as duplicate keys in the account.
            if let Some(folded) = self.rows.fold(stage)? {
                let counts = rows_by_group(stage.connection(), &folded, &self.said)?;
                self.said
                    .read_all(&counts)
                    .dropped_all(Reason::DUPLICATE_KEY, &counts);
            }
            self.rows.write(
                stage,
                &shape,
                &pass_file_name(table.as_str(), &self.objects),
            )?
        };
        // What the pass's rows become: each one read, those another row of its key beat, the head's
        // current rows of their keys, and what the units read and did not pass on.
        let mut account = staged_account(
            locked(stage)?.connection(),
            self.contract,
            &files,
            self.head_rows(),
        )?;
        account.absorb(&self.said)?;
        let outcome = committer
            .append_at_head_keeping_record(
                DataAppend {
                    table_name: table,
                    contract: self.contract,
                    account: &account,
                    files: &files,
                    batch: &self.objects,
                    already_ingested: &self.recorded,
                    summary: self
                        .derivation
                        .iter()
                        .map(|version| (code_change::COMMIT_SUMMARY.to_owned(), version.clone()))
                        .chain(read)
                        .collect(),
                },
                self.head,
            )
            .await?;
        let rows = match outcome {
            AppendOutcome::Appended { added_records, .. } => Some(added_records),
            AppendOutcome::AlreadyIngested => None,
        };
        Ok(PassCommit {
            appended: rows.is_some(),
            objects: self.objects.len(),
            rows: rows.unwrap_or(0),
        })
    }
}

/// The objects of `objects` that `recorded` does not hold, in their order: what a commit records. A batch is
/// appended whole or not at all, so naming an object an earlier commit recorded refuses the commit.
pub(crate) fn unrecorded(objects: &[String], recorded: &BTreeSet<String>) -> Vec<String> {
    objects
        .iter()
        .filter(|object| !recorded.contains(*object))
        .cloned()
        .collect()
}

/// The name a pass's files of `table` get: the same objects always name the same files, so a run that died
/// leaves at most one pass's files behind.
pub(crate) fn pass_file_name(table: &str, objects: &[String]) -> String {
    let sorted = objects.iter().collect::<BTreeSet<_>>();
    let mut digest = Sha256::new();
    for object in sorted {
        digest.update(object.as_bytes());
        digest.update(b"\n");
    }
    let digest = format!("{:x}", digest.finalize());
    format!(
        "{}-{}",
        table.rsplit('.').next().unwrap_or(table).replace('_', "-"),
        &digest[..24]
    )
}

/// A lane contract's `silver_load`: (window days, the most objects one pass loads).
///
/// # Errors
/// The contract is not JSON or names neither.
pub(crate) fn silver_load_settings(
    contract_json: &str,
    name: &str,
) -> anyhow::Result<(i64, usize)> {
    let contract: serde_json::Value =
        serde_json::from_str(contract_json).with_context(|| format!("{name} is not valid"))?;
    let window = contract["silver_load"]["window_days"]
        .as_i64()
        .with_context(|| format!("{name}'s silver_load names no window_days"))?;
    let bound = contract["silver_load"]["max_objects"]
        .as_u64()
        .with_context(|| format!("{name}'s silver_load names no max_objects"))?;
    Ok((window, usize::try_from(bound)?))
}

/// One table a lane plans: the table whose records decide what is owed, its sources, the window and the bound.
pub(crate) struct PlanSource {
    pub(crate) table: String,
    pub(crate) slugs: Vec<String>,
    pub(crate) window_days: i64,
    pub(crate) max_objects: usize,
    /// The keys of the sources' objects no load takes, as a regular expression.
    pub(crate) left_in_bronze: Option<String>,
}

/// One lane's plan: its tables (`PlanSource`), its work directory, and whether its load runs when nothing is owed.
pub(crate) struct LanePlan<'a> {
    pub(crate) name: &'a str,
    pub(crate) sources: Vec<PlanSource>,
    /// One source plans into it; each of several plans into a directory of it named after its table, as the host
    /// scripts' plan roots hold one plan per table.
    pub(crate) work: PathBuf,
    /// Whether the load runs once when nothing is owed: a load that also follows the code changes, which start its
    /// lane as its new Bronze does.
    pub(crate) always_load: bool,
}

/// The objects of a run no pass could load, by key: the run goes on without them, and ends failed naming them.
pub(crate) type Held = BTreeMap<String, HeldObject>;

/// Why an object is held, and the name a person knows it by (its file's slug).
#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct HeldObject {
    pub(crate) name: String,
    pub(crate) why: String,
}

/// What a pass did.
#[derive(Debug, Default)]
pub(crate) struct Pass {
    /// Whether it changed a table.
    pub(crate) changed: bool,
    /// The run's held objects after it: those given to it, less the ones a later edition took the place of, and its
    /// own.
    pub(crate) held: Held,
    /// What a person must see of what it loaded and committed, by a short name (an export whose unmasked lots link
    /// below the contract's bound).
    pub(crate) seen: Vec<(String, String)>,
}

/// A pass of a lane that holds nothing.
impl From<bool> for Pass {
    fn from(changed: bool) -> Self {
        Self {
            changed,
            ..Self::default()
        }
    }
}

/// What the run found that a person must see, by name: its held objects and what its passes saw.
fn to_see(held: &Held, seen: Vec<(String, String)>) -> BTreeMap<String, Vec<String>> {
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (object, reason) in held {
        found
            .entry(reason.name.clone())
            .or_default()
            .push(format!("{object}: not loaded: {}", reason.why));
    }
    for (name, why) in seen {
        found.entry(name).or_default().push(why);
    }
    found
}

/// The objects of one source that waited past their window before this run loaded them.
#[derive(Debug, Eq, PartialEq, serde::Serialize)]
struct LateSource {
    objects: usize,
    /// When the first of their windows ran out.
    since: DateTime<Utc>,
}

/// What the run loaded late, by source: a count and the first window's end, since a lane stopped for weeks owes
/// thousands of objects. A held object is not loaded, so not late: `to_see` names it.
fn loaded_late(
    held: &Held,
    late: &BTreeMap<String, DateTime<Utc>>,
) -> anyhow::Result<BTreeMap<String, LateSource>> {
    let mut found: BTreeMap<String, LateSource> = BTreeMap::new();
    for (object, since) in late
        .iter()
        .filter(|(object, _)| !held.contains_key(*object))
    {
        let source = crate::silver_load_objects::source_of(object)?;
        let entry = found.entry(source.to_owned()).or_insert(LateSource {
            objects: 0,
            since: *since,
        });
        entry.objects += 1;
        entry.since = entry.since.min(*since);
    }
    Ok(found)
}

/// The lane's command: `load(work, held)` after each plan, in passes until nothing is owed, then the outcome line
/// (`<name>-passes`, `foundation-job-outcome`).
///
/// Each object loads or is held on its own: a held one is left out of the run's next plans, so the others, a newer
/// edition of its table among them, still load. What a person must see ([`to_see`]) goes out with the outcome
/// (`findings.to_see`), whose blocking check `load_clean` (`orchestration/foundation_dagster/findings.py`) fails the
/// run once the tables it did load are recorded: a run that ended on an error instead recorded none of them, so
/// what reads them never started. What it loaded late ([`loaded_late`]) goes out apart (`findings.late`): it is loaded,
/// so its check `load_on_time` warns and fails nothing.
///
/// # Errors
/// As the plan and the load; a pass whose plan owes the very objects the pass before loaded (their commits did not
/// record them).
pub(crate) async fn run_passes<F, Fut>(lane: &LanePlan<'_>, mut load: F) -> anyhow::Result<()>
where
    F: FnMut(PathBuf, Held) -> Fut,
    Fut: Future<Output = anyhow::Result<Pass>>,
{
    let (mut passes, mut loaded, mut changed) = (0_usize, 0_usize, false);
    let mut previous: Option<Vec<String>> = None;
    let (mut held, mut seen, mut late) = (Held::new(), Vec::new(), BTreeMap::new());
    loop {
        clear(&lane.work)?;
        let left_out = held.keys().cloned().collect::<BTreeSet<_>>();
        let (mut owed, mut keys) = (0_usize, Vec::new());
        for source in &lane.sources {
            let output_dir = if lane.sources.len() == 1 {
                lane.work.clone()
            } else {
                lane.work.join(&source.table)
            };
            let planned =
                crate::silver_load_objects::plan(&crate::silver_load_objects::PlanRequest {
                    table: &source.table,
                    slugs: &source.slugs,
                    window_days: source.window_days,
                    max_objects: source.max_objects,
                    output_dir: &output_dir,
                    held: &left_out,
                    left_in_bronze: source.left_in_bronze.as_deref(),
                })
                .await?;
            owed += planned.owed;
            late.extend(planned.late);
            keys.extend(planned.keys);
        }
        if owed == 0 && (passes > 0 || !lane.always_load) {
            break;
        }
        anyhow::ensure!(
            owed == 0 || previous.as_ref() != Some(&keys),
            "the plan owes the {owed} object(s) the pass before loaded: their commits did not record them, so this run stops instead of loading them again"
        );
        let pass = load(lane.work.clone(), held).await?;
        changed |= pass.changed;
        held = pass.held;
        seen.extend(pass.seen);
        if owed == 0 {
            break;
        }
        passes += 1;
        loaded += owed;
        previous = Some(keys);
    }
    println!(
        "{}-passes passes={passes} objects={} held={} late={}",
        lane.name,
        loaded.saturating_sub(held.len()),
        held.len(),
        late.len()
    );
    let found = to_see(&held, seen);
    let late = loaded_late(&held, &late)?;
    for (name, reasons) in &found {
        for why in reasons {
            eprintln!("{}: {name}: {why}", lane.name);
        }
    }
    for (source, waited) in &late {
        eprintln!(
            "{}: {source}: {} object(s) waited past their window, the first since {}; loaded now",
            lane.name, waited.objects, waited.since
        );
    }
    // The passes ended with nothing owed under the run's code version but what is held.
    let rebuilt = code_change::rebuild()?.filter(|_| held.is_empty());
    let summary = code_change::settled(
        json!({"findings": {"to_see": found, "late": late}}),
        rebuilt.as_deref(),
    );
    foundation_publisher_core::pipes::outcome(
        if changed { "changed" } else { "unchanged" },
        Some(&summary),
    );
    Ok(())
}

/// One pass's fetched objects at a time on disk.
fn clear(work: &Path) -> anyhow::Result<()> {
    match std::fs::remove_dir_all(work) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error).with_context(|| format!("failed to clear {}", work.display())),
    }
}

#[cfg(test)]
mod tests;
