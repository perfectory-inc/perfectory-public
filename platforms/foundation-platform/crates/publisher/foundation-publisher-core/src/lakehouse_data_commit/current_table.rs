//! A versioned table's current table follows each append (SSOT item 2).

use std::{
    any::Any,
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    sync::Arc,
};

use anyhow::Context;
use iceberg::{
    spec::{Operation, Snapshot, TableMetadata},
    transaction::{ApplyTransactionAction, Transaction},
};
use lakehouse_domain::{ComputedCurrentTable, LakehouseTableContract, PAST_EDITION_PROPERTY};
pub use lakehouse_domain::{CURRENT_OF_PROPERTY, CURRENT_SNAPSHOT_PROPERTY};

use super::{
    commit_line, row_account, AppendOutcome, DataAppend, LakehouseDataCommitter, RowAccount,
    StagedFile, TableShape, Unit, INGEST_BATCH_TOKEN_KEY,
};
use crate::partition_states::{PartitionStates, PARTITION_STATE_PROPERTY, VERSION_SEQ_PROPERTY};

/// The rows a table gained since the snapshot its current table stands at: only their keys are chosen
/// again.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Appended {
    /// The files of the one commit since, still on the disk of the run that staged them.
    Files(Vec<PathBuf>),
    /// The commits since, read from the table: their batches' tokens, which name their files
    /// (`batch_file_ending`), and the rows they say they added.
    Commits {
        /// The tokens.
        batches: Vec<String>,
        /// The rows.
        rows: u64,
    },
}

impl Appended {
    /// Whether no key changed.
    fn is_empty(&self) -> bool {
        match self {
            Self::Files(files) => files.is_empty(),
            Self::Commits { rows, .. } => *rows == 0,
        }
    }
}

/// What keeps a versioned table's current table (`<table>__current`) at
/// its parent's head. Called after every append to a table that keeps one: the core has no SQL
/// engine, so the binary registers one ([`register_current_rows`]) and every committer of the
/// process calls it, with no lane wiring it.
#[async_trait::async_trait]
pub trait CurrentRows: Send + Sync {
    /// Brings `current` to the rows `parent`'s rule picks at snapshot `head`.
    ///
    /// `appended` is the rows added since the snapshot the current table stands at: only their keys
    /// are chosen again. `None` when they are not known (its first build, or a commit since that did
    /// more than append): every key is, from the history copied to the keeper's disk, whose size
    /// `history_bytes` is (the snapshot's `total-files-size`, when it records one). Every key too
    /// when the table no longer holds the rows `appended` counts (a compaction since took them into
    /// other files).
    ///
    /// # Errors
    /// When the tables cannot be read, the history does not fit the keeper's disk, or the current
    /// table cannot be written.
    async fn follow(
        &self,
        parent: &LakehouseTableContract,
        current: &LakehouseTableContract,
        head: i64,
        appended: Option<&Appended>,
        history_bytes: Option<u64>,
    ) -> anyhow::Result<()>;

    /// `computed`'s batch over its inputs at `pins` and `today`: its answer, staged in `shape` unless
    /// the table's snapshot `held` holds the same rows. `group` is the SQL of a row's group
    /// ([`RowAccount::group_sql`]).
    ///
    /// # Errors
    /// When the inputs cannot be read, the batch fails, or its rows cannot be staged.
    async fn compute(
        &self,
        computed: &ComputedCurrentTable,
        pins: &[(String, i64)],
        today: &str,
        group: &str,
        shape: &TableShape,
        held: Option<i64>,
    ) -> anyhow::Result<Answer>;
}

/// What [`CurrentRows::compute`] answers.
pub struct Answer {
    /// Its rows per group: the table's rows either way.
    pub rows: BTreeMap<String, u64>,
    /// Its staged file, none when it holds no row; `None` when the table holds the answer already.
    pub files: Option<Vec<StagedFile>>,
    /// What keeps the file on the disk until it is committed.
    pub stage: Box<dyn Any + Send>,
}

/// The owner's approval of a national run (Dagster's `perfectory-platform/approved-national` tag,
/// passed as its reason): a current table never built is built only in a run that carries it
/// (owner 2026-12-17: national first fills wait for a cost estimate and approval).
pub const FIRST_BUILD_ENV: &str =
    foundation_shared_kernel::settings::names::CURRENT_TABLE_FIRST_BUILD;

/// A versioned table's current table stands at no snapshot of the rows a run reads.
///
/// Its history is never read in its place, so the run is held until the table is built
/// ([`FIRST_BUILD_ENV`] past the first-fill ceiling). The text says which and why.
#[derive(Debug)]
pub struct CurrentTableUnbuilt(pub String);

impl std::fmt::Display for CurrentTableUnbuilt {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "current-table-unbuilt {}", self.0)
    }
}

impl std::error::Error for CurrentTableUnbuilt {}

/// The property of a computed current table that names the input heads and the day its rows were
/// computed from: a run with the same ones computes nothing.
pub const COMPUTED_FROM_PROPERTY: &str = "foundation.computed-from";

/// What [`LakehouseDataCommitter::compute_current`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Computed {
    /// The input holds no snapshot yet: nothing to compute from.
    WaitingFor(lakehouse_domain::TableName),
    /// The rows stand at the inputs' heads and today already.
    Unchanged,
    /// The rows were computed again.
    Changed,
}

static CURRENT_ROWS: std::sync::OnceLock<Arc<dyn CurrentRows>> = std::sync::OnceLock::new();

/// The process's [`CurrentRows`], once registered.
pub(super) fn keeper() -> Option<&'static Arc<dyn CurrentRows>> {
    CURRENT_ROWS.get()
}

/// Registers the process's [`CurrentRows`]; a second registration is ignored (one per process).
pub fn register_current_rows(keeper: Arc<dyn CurrentRows>) {
    let _ = CURRENT_ROWS.set(keeper);
}

impl LakehouseDataCommitter {
    /// After an append of `files` to `contract`'s table made `head` on `after`: brings along its
    /// current table, when the process registered a [`CurrentRows`]. A computed table that reads
    /// it is its own lane's ([`Self::compute_current`]).
    pub(super) async fn follow_append(
        &self,
        contract: &LakehouseTableContract,
        head: i64,
        after: Option<i64>,
        files: &[StagedFile],
    ) -> anyhow::Result<()> {
        let appended: Vec<PathBuf> = files
            .iter()
            .map(|staged| staged.local_path.clone())
            .collect();
        self.follow_all(contract, Some(head), after, &appended)
            .await
    }

    /// Brings `contract`'s current table to its table's head when it stands behind: a run that
    /// committed nothing (a lane whose source has no new release) still builds it.
    ///
    /// # Errors
    /// When the current table cannot follow.
    pub async fn follow_current_of(&self, contract: &LakehouseTableContract) -> anyhow::Result<()> {
        self.follow_all(contract, None, None, &[]).await
    }

    /// The run fails when a current table cannot follow: its parent's append stays
    /// committed, the current table stands behind it, and readers read the rule over the history
    /// until a later run of the lane brings it along (it then chooses every key again).
    async fn follow_all(
        &self,
        contract: &LakehouseTableContract,
        head: Option<i64>,
        after: Option<i64>,
        appended: &[PathBuf],
    ) -> anyhow::Result<()> {
        let Some(keeper) = keeper() else {
            return Ok(());
        };
        if let Some(current) = contract.current_table() {
            let head = match head {
                Some(head) => Ok(Some(head)),
                // A candidate's rows are followed once it is published: until then the current table
                // stands at what readers read.
                None => self
                    .load_published(contract.table_name)
                    .await
                    .map(|table| table.metadata().current_snapshot_id()),
            };
            let followed = match head {
                Ok(Some(head)) => {
                    self.follow(keeper.as_ref(), contract, current, head, after, appended)
                        .await
                }
                Ok(None) => Ok(()),
                Err(error) => Err(error),
            };
            followed.with_context(|| {
                format!(
                    "{} did not follow {}",
                    current.table_name, contract.table_name
                )
            })?;
        }
        Ok(())
    }

    /// Recomputes `computed` ([`CurrentRows::compute`]) when an input head moved, or the run's day where it follows the day,
    /// since its rows ([`COMPUTED_FROM_PROPERTY`]), or `whole` (its lane's code moved, and the mark
    /// records no code version), then marks it: the one writer of a computed
    /// current table, its own lane's command (owner 2026-12-17). The batch says what became of the
    /// table's rows as every commit does ([`RowAccount`]): its answer is the whole table, written or
    /// already held, so the table's `contract_rows_by_sido` check holds it to the answer's rows.
    ///
    /// # Errors
    /// When an input cannot be read, or the table cannot be computed or marked.
    pub async fn compute_current(
        &self,
        keeper: &dyn CurrentRows,
        computed: &ComputedCurrentTable,
        whole: bool,
    ) -> anyhow::Result<Computed> {
        let mut pins = Vec::with_capacity(computed.inputs.len());
        for input in computed.inputs {
            let Some(head) = self.load(*input).await?.metadata().current_snapshot_id() else {
                return Ok(Computed::WaitingFor(*input));
            };
            pins.push((input.to_string(), head));
        }
        // The run's day in Korea (UTC+9), as the batches compare dates.
        let today = (chrono::Utc::now() + chrono::Duration::hours(9))
            .format("%Y%m%d")
            .to_string();
        let mut mark = serde_json::json!({"inputs": pins});
        if computed.follows_day {
            mark["today"] = today.clone().into();
        }
        let mark = mark.to_string();
        let name = computed.contract.table_name;
        let table = self.load(name).await?;
        if !whole && table.metadata().properties().get(COMPUTED_FROM_PROPERTY) == Some(&mark) {
            return Ok(Computed::Unchanged);
        }
        let held = table.metadata().current_snapshot_id();
        let shape = self.table_shape(name).await?;
        let mut account = RowAccount::replacing_all_of(Unit::Rows, computed.contract);
        let answer = keeper
            .compute(computed, &pins, &today, &account.group_sql(), &shape, held)
            .await?;
        account.read_all(&answer.rows);
        if let Some(files) = &answer.files {
            self.replace_rows(computed.contract, held, files, &account, mark)
                .await?;
            return Ok(Computed::Changed);
        }
        // A batch that found its answer held still says the table is its answer, so the check
        // judges the rows it stands at rather than expecting none.
        row_account::record(name.as_str(), &account, row_snapshots(table.metadata()))?;
        record_rows_head(name.as_str(), table.metadata());
        // A candidate starts with a commit of rows. With none the rows are the published ones, which
        // their checks passed, and so is what they were computed from.
        let catalog = if held.is_some_and(|held| self.is_candidate(&table, held)) {
            &self.catalog
        } else {
            &self.published
        };
        let transaction = Transaction::new(&table);
        transaction
            .update_table_properties()
            .set(COMPUTED_FROM_PROPERTY.to_owned(), mark)
            .apply(transaction)?
            .commit(catalog.as_ref())
            .await
            .with_context(|| format!("failed to mark {name} with what it was computed from"))?;
        Ok(Computed::Changed)
    }

    /// Makes `files` every row of `contract`'s table, which stands at `held`, computed from `mark`
    /// ([`COMPUTED_FROM_PROPERTY`]).
    ///
    /// iceberg-rust 0.11 has no commit that replaces rows, so the files are appended and then every
    /// other file is dropped (`forget_start`): on the run's candidate, for between the two a reader
    /// of `main` would read both. The mark is of the last commit, so a run cut between them computes
    /// again.
    async fn replace_rows(
        &self,
        contract: &LakehouseTableContract,
        held: Option<i64>,
        files: &[StagedFile],
        account: &RowAccount,
        mark: String,
    ) -> anyhow::Result<()> {
        let name = contract.table_name;
        let rest = self
            .rest
            .as_ref()
            .filter(|rest| rest.candidate_branches().branch_of(name.as_str()).is_some())
            .with_context(|| {
                format!("{name} is replaced on its run's candidate, and it has none")
            })?;
        let batch = [format!("computed-{}", uuid::Uuid::new_v4())];
        let append = DataAppend {
            table_name: name,
            contract,
            files,
            batch: &batch,
            already_ingested: &BTreeSet::new(),
            summary: BTreeMap::new(),
            account,
        };
        if held.is_none() {
            let mark = BTreeMap::from([(COMPUTED_FROM_PROPERTY.to_owned(), mark)]);
            self.append_at_head_recording(append, held, mark).await?;
            return Ok(());
        }
        let AppendOutcome::Appended { added_records, .. } =
            self.append_at_head(append, held).await?
        else {
            anyhow::bail!("{name} already records the new batch {batch:?}");
        };
        let only_these = self
            .forget_start(name, true, added_records)
            .await?
            .with_context(|| format!("{name} has no snapshot after the append"))?;
        let mut change = only_these.change(name);
        change.updates.push(serde_json::json!({
            "action": "set-properties", "updates": {COMPUTED_FROM_PROPERTY: mark}
        }));
        rest.commit_to_candidate(change)
            .await
            .with_context(|| format!("failed to drop the rows {name} held before"))?;
        let table = self.load(name).await?;
        let snapshot = table
            .metadata()
            .snapshot_by_id(only_these.start.snapshot_id)
            .with_context(|| format!("{name} does not hold the rows just computed"))?;
        // The append reported the rows of both versions.
        commit_line::report(
            name.as_str(),
            snapshot,
            snapshot.snapshot_id(),
            added_records,
        );
        Ok(())
    }

    /// Why the current table of `contract`, never built, is not built from its table at `head` by this
    /// run ([`FirstBuildWaits`]); `None` when it is. A check of a candidate that would be its first
    /// rows asks it too: what the run would not build it does not rank either.
    ///
    /// # Errors
    /// When the table cannot be read, or records its 시도 states in no known way.
    pub async fn first_build_waits(
        &self,
        contract: &LakehouseTableContract,
        head: i64,
    ) -> anyhow::Result<Option<FirstBuildWaits>> {
        first_build_waits(self.load(contract.table_name).await?.metadata(), head)
    }

    /// Brings `current` to `parent`'s snapshot `head` ([`CurrentRows::follow`]), then marks it with
    /// `head` ([`CURRENT_OF_PROPERTY`]).
    ///
    /// Nothing when it stands at rows `head` holds unchanged; only the keys of `appended` when it
    /// stands at `after`'s rows (the snapshot `head` was appended on), and those of the commits
    /// since when it stands further back and they only appended ([`appended_since`]: a published
    /// candidate, or commits it missed); the mark alone when they appended nothing (a commit that
    /// records what the rows were built from); every key otherwise.
    /// A table never built is built when the parent's history at `head` holds at most the maintenance
    /// contract's `current_table_first_fill.max_history_rows`, a larger one only in a run the owner
    /// approved ([`FIRST_BUILD_ENV`]): its first build ranks the whole history. Every key at once waits
    /// for the last 시도 of a parent that commits a 시도 at a time ([`part_way`]): before it, a table
    /// rebuilt under another key holds some 시도 alone.
    /// The reconciler makes the table from its contract.
    pub(super) async fn follow(
        &self,
        keeper: &dyn CurrentRows,
        parent: &LakehouseTableContract,
        current: &LakehouseTableContract,
        head: i64,
        after: Option<i64>,
        appended: &[PathBuf],
    ) -> anyhow::Result<()> {
        let name = current.table_name;
        let table = self.load(name).await?;
        let stands_at = table
            .metadata()
            .properties()
            .get(CURRENT_OF_PROPERTY)
            .and_then(|value| value.parse::<i64>().ok());
        let history = self.load_published(parent.table_name).await?;
        if stands_at.is_none() {
            if let Some(waits) = first_build_waits(history.metadata(), head)? {
                // Its readers and writer are held until it is built (`load_current_pin`).
                println!(
                    "current-table-unbuilt table={name} parent={} head={head} {waits}",
                    parent.table_name,
                );
                return Ok(());
            }
        }
        let rows_of = |at: Option<i64>| {
            at.zip(stands_at)
                .is_some_and(|(from, to)| same_rows(history.metadata(), from, to))
        };
        if rows_of(Some(head)) {
            return Ok(());
        }
        let only = if rows_of(after) {
            Some(Appended::Files(appended.to_vec()))
        } else {
            stands_at.and_then(|stands_at| appended_since(history.metadata(), head, stands_at))
        };
        if only.is_none() && part_way(history.metadata(), head)? {
            println!(
                "current-table-waits table={name} parent={} head={head} {}",
                parent.table_name,
                FirstBuildWaits::PartWay,
            );
            return Ok(());
        }
        // Every key again for a commit of no row wrote the whole table back out (7 GB of the parcel
        // boundaries for each 시도 whose content stood).
        if !only.as_ref().is_some_and(Appended::is_empty) {
            let history_bytes = history
                .metadata()
                .snapshot_by_id(head)
                .and_then(|snapshot| {
                    snapshot
                        .summary()
                        .additional_properties
                        .get("total-files-size")
                })
                .and_then(|bytes| bytes.parse::<u64>().ok());
            keeper
                .follow(parent, current, head, only.as_ref(), history_bytes)
                .await?;
        }
        let table = self.load(name).await?;
        record_rows_head(name.as_str(), table.metadata());
        // A current table of no row may hold no snapshot: readers then read the rule (no pin).
        let left = table.metadata().current_snapshot_id();
        let transaction = Transaction::new(&table);
        let marks = transaction
            .update_table_properties()
            .set(CURRENT_OF_PROPERTY.to_owned(), head.to_string());
        let marks = match left {
            Some(left) => marks.set(CURRENT_SNAPSHOT_PROPERTY.to_owned(), left.to_string()),
            None => marks,
        };
        marks
            .apply(transaction)?
            .commit(self.catalog.as_ref())
            .await
            .with_context(|| format!("failed to mark {name} with the snapshot it stands at"))?;
        Ok(())
    }
}

/// Records for `name`'s Dagster materialization the newest snapshot that changed its rows, its
/// data version on the table asset model (`commit_line::SNAPSHOT_ID`). The batch wrote through
/// DuckDB, not the committer's append; a batch that found its answer held wrote nothing, so the
/// head, and with it the version, stays. A compaction since is passed over ([`row_snapshots`]).
fn record_rows_head(name: &str, metadata: &TableMetadata) {
    if let Some(head) = row_snapshots(metadata).last() {
        crate::pipes::record(
            name,
            [(
                super::commit_line::SNAPSHOT_ID.to_owned(),
                serde_json::json!(head.to_string()),
            )],
        );
    }
}

/// Whether `snapshot` left the table's current rows as they were: a compaction (`replace`, the one R2 and Spark run),
/// or an edition set under the ones held ([`PAST_EDITION_PROPERTY`]).
fn keeps_current(snapshot: &Snapshot) -> bool {
    let summary = snapshot.summary();
    summary.operation == Operation::Replace
        || summary
            .additional_properties
            .contains_key(PAST_EDITION_PROPERTY)
}

/// The snapshots that hold a table's current rows, newest first: each at the head that left them as they were
/// ([`keeps_current`]), then the newest snapshot that changed them. None of an empty table.
pub(super) fn row_snapshots(metadata: &TableMetadata) -> Vec<i64> {
    let mut held = Vec::new();
    let mut at = metadata.current_snapshot();
    while let Some(snapshot) = at {
        held.push(snapshot.snapshot_id());
        if !keeps_current(snapshot) {
            break;
        }
        at = snapshot
            .parent_snapshot_id()
            .and_then(|parent| metadata.snapshot_by_id(parent));
    }
    held
}

/// Why a current table never built is not built yet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FirstBuildWaits {
    /// Its parent commits a 시도 at a time and the last of them has not landed ([`part_way`]).
    PartWay,
    /// The history is over the first-fill ceiling and the run carries no approval
    /// ([`FIRST_BUILD_ENV`]): its rows, when the snapshot records them.
    Approval(Option<u64>),
}

impl std::fmt::Display for FirstBuildWaits {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::PartWay => formatter.write_str(
                "(some 시도 stand at another code version or edition: built once, after the last)",
            ),
            Self::Approval(rows) => write!(
                formatter,
                "history_rows={} (over the first-fill ceiling a first build needs {FIRST_BUILD_ENV})",
                rows.map_or_else(|| "unrecorded".to_owned(), |rows| rows.to_string()),
            ),
        }
    }
}

/// [`LakehouseDataCommitter::first_build_waits`] of a parent of `metadata`.
fn first_build_waits(
    metadata: &TableMetadata,
    head: i64,
) -> anyhow::Result<Option<FirstBuildWaits>> {
    if part_way(metadata, head)? {
        return Ok(Some(FirstBuildWaits::PartWay));
    }
    let rows = metadata
        .snapshot_by_id(head)
        .and_then(|snapshot| {
            snapshot
                .summary()
                .additional_properties
                .get("total-records")
        })
        .and_then(|rows| rows.parse::<u64>().ok());
    let approved = foundation_shared_kernel::settings::one(FIRST_BUILD_ENV)?.is_some();
    Ok((!lakehouse_infrastructure::may_first_fill(rows, approved)?)
        .then_some(FirstBuildWaits::Approval(rows)))
}

/// Whether the newest commit at `head` or before it left some 시도 at another code version or served
/// edition than the rest ([`PartitionStates::settled`]).
///
/// A run of the others follows and writes their rows again, so a first build now would write them
/// twice. Never for a table committed whole.
fn part_way(metadata: &TableMetadata, head: i64) -> anyhow::Result<bool> {
    let mut at = metadata.snapshot_by_id(head);
    while let Some(snapshot) = at {
        let summary = &snapshot.summary().additional_properties;
        if summary.contains_key(VERSION_SEQ_PROPERTY) {
            let Some(text) = summary.get(PARTITION_STATE_PROPERTY) else {
                return Ok(false);
            };
            let states: PartitionStates = serde_json::from_str(text)
                .with_context(|| format!("{PARTITION_STATE_PROPERTY} is not the 시도 states"))?;
            return Ok(!states.settled());
        }
        at = snapshot
            .parent_snapshot_id()
            .and_then(|parent| metadata.snapshot_by_id(parent));
    }
    Ok(false)
}

/// The commits after `stands_at`'s rows up to `head`, when each only appended a batch it records;
/// `None` when one did anything else, or `head` does not descend from `stands_at`.
fn appended_since(metadata: &TableMetadata, head: i64, stands_at: i64) -> Option<Appended> {
    let (mut batches, mut rows) = (Vec::new(), 0);
    let mut at = metadata.snapshot_by_id(head)?;
    while !same_rows(metadata, at.snapshot_id(), stands_at) {
        let summary = &at.summary().additional_properties;
        match at.summary().operation {
            _ if keeps_current(at) => {}
            Operation::Append => {
                batches.push(summary.get(INGEST_BATCH_TOKEN_KEY)?.clone());
                rows += summary
                    .get("added-records")
                    .map_or(Some(0), |added| added.parse().ok())?;
            }
            _ => return None,
        }
        at = metadata.snapshot_by_id(at.parent_snapshot_id()?)?;
    }
    Some(Appended::Commits { batches, rows })
}

/// Whether a table holds the same current rows at snapshot `from` as at its ancestor `to`: every snapshot
/// after `to` up to `from` left them as they were ([`keeps_current`]).
fn same_rows(metadata: &TableMetadata, from: i64, to: i64) -> bool {
    let mut at = from;
    while at != to {
        let Some(snapshot) = metadata.snapshot_by_id(at) else {
            return false;
        };
        if !keeps_current(snapshot) {
            return false;
        }
        let Some(parent) = snapshot.parent_snapshot_id() else {
            return false;
        };
        at = parent;
    }
    true
}

#[cfg(test)]
mod tests;
