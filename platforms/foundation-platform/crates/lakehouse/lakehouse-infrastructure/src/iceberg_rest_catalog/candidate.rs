//! A run's candidate: the rows a lane writes stand on a branch of each table, `candidate-<run>`, until
//! the lane's checks pass, and then every table's `main` takes its branch. A load that fails its
//! checks never reaches a reader.
//!
//! - The lane runs with [`CANDIDATE_BRANCHES_ENV`] naming each table's branch and sees the branch as
//!   `main` once it exists ([`view_candidate`]). Its first commit to a table makes the branch on
//!   `main`'s head, and removes what an earlier run that died left ([`onto_candidate`]).
//! - A table property is the table's, not a branch's: a record of a batch a refused candidate loaded
//!   would say it is loaded. So a candidate's commit sets each property under its branch's name
//!   (`candidate-<run>/<property>`), and the publishing commit gives it its own.
//! - [`IcebergRestCatalog::publish_candidates`] makes every branch its table's `main`, one table at a
//!   time: readers follow the release mark, which moves once all of them stand (`release.rs`).
//!   [`IcebergRestCatalog::discard_candidates`] removes them.

use std::collections::{BTreeMap, BTreeSet};

use foundation_shared_kernel::settings::{self, non_blank};
use lakehouse_domain::{LakehouseError, LakehouseTableContract, TableName};
use serde_json::{json, Map, Value};

use super::{
    branch_head, lineage, main_head,
    rebuild::{branch_pairs, only_compacted_since, BATCH_TOKEN_KEY, REBUILD_BRANCH_KEEPS},
    release::stand_at,
    IcebergRestCatalog, IcebergTableMetadata, TableChange,
};

/// The variable a run's candidates arrive in: `<table>=<branch>` pairs, comma separated, or `none`
/// (`collect_lane.candidate_setting`: the tables the lane writes and its checks judge).
pub const CANDIDATE_BRANCHES_ENV: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_CANDIDATE_BRANCHES;

const PREFIX: &str = "candidate-";

/// How long a candidate no run came back to stands: Iceberg's expiry then removes the branch.
const MAX_REF_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// The run's candidates as a setting (`foundation_shared_kernel::settings`).
#[derive(clap::Args, Clone, Debug, Default, Eq, PartialEq)]
pub struct CandidateBranchesSetting {
    /// `<table>=<branch>` pairs, comma separated, or `none`.
    #[arg(long = "lakehouse-candidate-branches", env = CANDIDATE_BRANCHES_ENV, value_parser = non_blank)]
    pub candidates: Option<String>,
}

/// The tables this run writes a candidate of, each with its branch.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct CandidateBranches(BTreeMap<String, String>);

impl CandidateBranches {
    /// The candidates the process environment names (none when the variable is unset).
    ///
    /// # Errors
    /// `LakehouseError::InvalidContract` when the variable is blank or a pair is not
    /// `<table>=candidate-<run>`.
    pub fn from_env() -> Result<Self, LakehouseError> {
        let setting = settings::from_env::<CandidateBranchesSetting>()
            .map_err(|error| LakehouseError::InvalidContract(settings::refusal(&error)))?;
        Self::parse(setting.candidates.as_deref())
    }

    /// The candidates of a value of [`CANDIDATE_BRANCHES_ENV`].
    ///
    /// # Errors
    /// `LakehouseError::InvalidContract` naming a pair that is not `<table>=candidate-<run>`.
    pub fn parse(value: Option<&str>) -> Result<Self, LakehouseError> {
        branch_pairs(CANDIDATE_BRANCHES_ENV, PREFIX, value).map(Self)
    }

    /// The branch of `table`'s candidate, when this run writes one.
    #[must_use]
    pub fn branch_of(&self, table: &str) -> Option<&str> {
        self.0.get(table).map(String::as_str)
    }

    /// Whether this run writes no candidate.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The run, as its branches name it; `None` when it writes none.
    #[must_use]
    pub fn run(&self) -> Option<&str> {
        self.0.values().next()?.strip_prefix(PREFIX)
    }

    /// Each table this run writes a candidate of, with its branch.
    ///
    /// # Errors
    /// `LakehouseError::InvalidContract` when one is no contract's table.
    pub fn tables(&self) -> Result<Vec<(TableName, &str)>, LakehouseError> {
        self.0
            .iter()
            .map(|(table, branch)| {
                let name = TableName::declared(table).ok_or_else(|| {
                    LakehouseError::InvalidContract(format!(
                        "{CANDIDATE_BRANCHES_ENV}: {table} is no contract's table"
                    ))
                })?;
                Ok((name, branch.as_str()))
            })
            .collect()
    }
}

/// A table's candidate as it stands.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Candidate {
    /// Its branch.
    pub branch: String,
    /// The branch's head.
    pub head: i64,
    /// The snapshot of `main` its first commit was made on; `None` for a table that had none.
    pub base: Option<i64>,
    /// Its own commits, newest first.
    pub commits: Vec<CandidateCommit>,
}

/// One commit of a candidate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CandidateCommit {
    /// Its snapshot.
    pub snapshot_id: i64,
    /// The token of the batch it appended, which names its data files.
    pub batch: Option<String>,
    /// Whether it set an edition under the ones held, whose rows are no current ones.
    pub past: bool,
}

/// Where a versioned table's current rows stand ([`IcebergRestCatalog::load_current_rows`]).
///
/// The contract's rule over both parts is the current rows: every older version of a key a commit
/// added is outranked by the key's current row or by the added one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CurrentRowsAt {
    /// The snapshot of its current table; `None` while it has none, so the rule is over every row.
    pub current: Option<i64>,
    /// The batches the candidate added since, by their tokens.
    pub batches: Vec<String>,
}

/// What [`IcebergRestCatalog::publish_candidates`] published of one table.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct CandidatePublished {
    /// The table.
    pub table: String,
    /// The candidate's branch, removed.
    pub branch: String,
    /// The branch's head, now `main`.
    pub head: i64,
    /// `main`'s head before.
    pub replaced: Option<i64>,
    /// The snapshot of `main` the candidate was made on.
    pub base: Option<i64>,
}

/// A run's candidate that stands on the table, published by no one yet.
pub(super) fn standing(metadata: &IcebergTableMetadata) -> Option<&str> {
    metadata
        .refs
        .keys()
        .map(String::as_str)
        .find(|name| name.starts_with(PREFIX))
}

/// The name a candidate's commit gives `property`.
fn held_name(branch: &str, property: &str) -> String {
    format!("{branch}/{property}")
}

/// The properties `branch`'s commits set, each under its own name.
///
/// The committer's view of the candidate reads them the same way.
pub fn held_properties<'a>(
    properties: impl IntoIterator<Item = (&'a String, &'a String)>,
    branch: &str,
) -> Vec<(String, String)> {
    properties
        .into_iter()
        .filter_map(|(key, value)| {
            let name = key.strip_prefix(branch)?.strip_prefix('/')?;
            Some((name.to_owned(), value.clone()))
        })
        .collect()
}

/// `metadata` as the run that writes the candidate sees it: `branch`'s head as `main`, with the
/// properties its commits set. Unchanged when the table has no such branch: the run wrote nothing
/// there yet, or it is published.
pub(super) fn view_candidate(metadata: &mut IcebergTableMetadata, branch: &str) {
    let Some(head) = branch_head(metadata, branch) else {
        return;
    };
    for (name, value) in held_properties(&metadata.properties, branch) {
        metadata.properties.insert(name, value);
    }
    stand_at(metadata, Some(head));
}

/// The table's candidate `branch`, `None` when it has no such branch.
fn candidate(metadata: &IcebergTableMetadata, branch: &str) -> Result<Option<Candidate>, String> {
    let Some(head) = branch_head(metadata, branch) else {
        return Ok(None);
    };
    let on_main: BTreeSet<i64> = lineage(metadata, main_head(metadata))
        .map(|snapshot| snapshot.snapshot_id)
        .collect();
    let mut commits = Vec::new();
    let mut base = None;
    let mut parent = Some(head);
    for snapshot in lineage(metadata, Some(head)) {
        if on_main.contains(&snapshot.snapshot_id) {
            base = Some(snapshot.snapshot_id);
            break;
        }
        commits.push(CandidateCommit {
            snapshot_id: snapshot.snapshot_id,
            batch: snapshot
                .summary
                .get(BATCH_TOKEN_KEY)
                .and_then(Value::as_str)
                .map(str::to_owned),
            past: snapshot
                .summary
                .contains_key(lakehouse_domain::PAST_EDITION_PROPERTY),
        });
        parent = snapshot.parent_snapshot_id;
    }
    if base.is_none() && (parent.is_some() || main_head(metadata).is_some()) {
        return Err(format!(
            "{branch} does not start on a snapshot of main ({:?})",
            main_head(metadata)
        ));
    }
    Ok(Some(Candidate {
        branch: branch.to_owned(),
        head,
        base,
        commits,
    }))
}

/// The committer's iceberg-rust commit for `main`, made a commit of the candidate `branch`.
///
/// The commit was built over the view of the branch, or of `main` while there is none: that first
/// one makes the branch, on condition that `main` is still where it was built, and removes every
/// other run's candidate. A table has one writing lane and a lane one run at a time, so another
/// run's candidate is a dead one's.
fn onto_candidate(
    metadata: &IcebergTableMetadata,
    requirements: Vec<Value>,
    updates: Vec<Value>,
    branch: &str,
) -> Result<(Vec<Value>, Vec<Value>), String> {
    let exists = branch_head(metadata, branch).is_some();
    let mut held = Vec::with_capacity(requirements.len() + 1);
    for mut requirement in requirements {
        if requirement["type"] == "assert-ref-snapshot-id" && requirement["ref"] == "main" {
            if exists {
                requirement["ref"] = Value::from(branch);
            } else {
                held.push(
                    json!({"type": "assert-ref-snapshot-id", "ref": branch, "snapshot-id": null}),
                );
            }
        }
        held.push(requirement);
    }
    let mut made = Vec::with_capacity(updates.len() + 2);
    let mut moves = false;
    for mut update in updates {
        if update.get("ref-name").is_some_and(|name| *name == "main") {
            update["ref-name"] = Value::from(branch);
            if update["action"] == "set-snapshot-ref" {
                moves = true;
                update["min-snapshots-to-keep"] = Value::from(REBUILD_BRANCH_KEEPS);
                update["max-ref-age-ms"] = Value::from(MAX_REF_AGE_MS);
            }
        } else if update["action"] == "set-properties" {
            let named: Map<String, Value> = update["updates"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(key, value)| (held_name(branch, key), value.clone()))
                .collect();
            update["updates"] = Value::Object(named);
        } else if update["action"] == "remove-properties" {
            // iceberg-rust sends one with every change of properties, naming none.
            if update["removals"].as_array().is_some_and(Vec::is_empty) {
                continue;
            }
            return Err(
                "a candidate's commit removes no property: it is the table's until published"
                    .to_owned(),
            );
        }
        made.push(update);
    }
    if !exists {
        if !moves {
            return Err("a candidate starts with a commit of rows".to_owned());
        }
        let dead: Vec<&String> = metadata
            .refs
            .keys()
            .filter(|name| name.starts_with(PREFIX))
            .collect();
        made.extend(
            dead.iter()
                .map(|name| json!({"action": "remove-snapshot-ref", "ref-name": name})),
        );
        // A candidate the expiry removed leaves its properties, so they are found by their own name.
        let left: Vec<&String> = metadata
            .properties
            .keys()
            .filter(|key| key.starts_with(PREFIX))
            .collect();
        if !left.is_empty() {
            made.push(json!({"action": "remove-properties", "removals": left}));
        }
    }
    Ok((held, made))
}

/// The change that removes `branch` with its properties, while it is still at `head`.
fn removal(metadata: &IcebergTableMetadata, branch: &str, head: i64) -> (Vec<Value>, Vec<Value>) {
    let requirements =
        vec![json!({"type": "assert-ref-snapshot-id", "ref": branch, "snapshot-id": head})];
    let mut updates = vec![json!({"action": "remove-snapshot-ref", "ref-name": branch})];
    let properties: Vec<String> = held_properties(&metadata.properties, branch)
        .into_iter()
        .map(|(name, _)| held_name(branch, &name))
        .collect();
    if !properties.is_empty() {
        updates.push(json!({"action": "remove-properties", "removals": properties}));
    }
    (requirements, updates)
}

/// The change that publishes `branch` of `table` as `main`, and what it publishes; `None` when the
/// table has no such branch.
///
/// `main` must stand where the candidate started, but for compactions (`replace`, which change no
/// row): a commit since is not in the candidate, and publishing would lose it.
fn publication(
    table: TableName,
    metadata: &IcebergTableMetadata,
    branch: &str,
) -> Result<Option<(TableChange, CandidatePublished)>, LakehouseError> {
    let refuse = |reason: String| {
        LakehouseError::Upstream(format!(
            "{table}: {branch} is not published and main is left as it is: {reason}"
        ))
    };
    let Some(found) = candidate(metadata, branch).map_err(refuse)? else {
        return Ok(None);
    };
    let main = main_head(metadata);
    only_compacted_since(metadata, main, found.base).map_err(refuse)?;
    let (mut requirements, removed) = removal(metadata, branch, found.head);
    requirements
        .push(json!({"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": main}));
    let mut updates = vec![
        json!({"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": found.head}),
    ];
    updates.extend(removed);
    let named: Map<String, Value> = held_properties(&metadata.properties, branch)
        .into_iter()
        .map(|(name, value)| (name, Value::from(value)))
        .collect();
    if !named.is_empty() {
        updates.push(json!({"action": "set-properties", "updates": named}));
    }
    Ok(Some((
        TableChange {
            table,
            requirements,
            updates,
        },
        CandidatePublished {
            table: table.to_string(),
            branch: branch.to_owned(),
            head: found.head,
            replaced: main,
            base: found.base,
        },
    )))
}

impl IcebergRestCatalog {
    /// This client with `candidates` as the run's in place of its environment's.
    #[must_use]
    pub fn with_candidates(mut self, candidates: CandidateBranches) -> Self {
        self.candidates = candidates;
        self
    }

    /// The run's candidates.
    #[must_use]
    pub const fn candidate_branches(&self) -> &CandidateBranches {
        &self.candidates
    }

    /// The branch of `table`'s candidate, when this run writes one; `holds` says whether the table has
    /// a branch. None for a table still being rebuilt: its lane loads it on the rebuild's branch, whose
    /// own publication audits it.
    #[must_use]
    pub fn candidate_of(&self, table: &str, holds: impl Fn(&str) -> bool) -> Option<&str> {
        if self.rebuilds.branch_of(table).is_some_and(holds) {
            return None;
        }
        self.candidates.branch_of(table)
    }

    /// `table_name`'s candidate this run writes, `None` before its first commit and once published.
    ///
    /// # Errors
    /// Returns `LakehouseError` when the catalog cannot be reached or the branch starts nowhere on
    /// `main`.
    pub async fn load_candidate(
        &self,
        table_name: TableName,
    ) -> Result<Option<Candidate>, LakehouseError> {
        let Some(branch) = self.candidates.branch_of(table_name.as_str()) else {
            return Ok(None);
        };
        let Some(stored) = self.load_table_as_stored(table_name).await? else {
            return Ok(None);
        };
        candidate(&stored.metadata, branch)
            .map_err(|reason| LakehouseError::Upstream(format!("{table_name}: {reason}")))
    }

    /// Where `parent`'s current rows at its snapshot `pin` stand: in its current table
    /// ([`Self::load_current_pin`]), and, for a snapshot of this run's candidate, in the current
    /// table of the snapshot the candidate was made on and the batches it added since. A candidate's
    /// own current table does not exist: it follows once the candidate is published.
    ///
    /// `Ok(None)` when `parent` keeps no current table, or it stands at neither.
    ///
    /// # Errors
    /// Returns `LakehouseError` when the catalog cannot be reached, or a commit of the candidate
    /// records no batch.
    pub async fn load_current_rows(
        &self,
        parent: &LakehouseTableContract,
        pin: i64,
    ) -> Result<Option<CurrentRowsAt>, LakehouseError> {
        if parent.current_table().is_none() {
            return Ok(None);
        }
        if let Some(current) = self.load_current_pin(parent, pin).await? {
            return Ok(Some(CurrentRowsAt {
                current: Some(current),
                batches: Vec::new(),
            }));
        }
        let Some(candidate) = self.load_candidate(parent.table_name).await? else {
            return Ok(None);
        };
        let Some(at) = candidate
            .commits
            .iter()
            .position(|commit| commit.snapshot_id == pin)
        else {
            return Ok(None);
        };
        let batches = candidate.commits[at..]
            .iter()
            .filter(|commit| !commit.past)
            .map(|commit| {
                commit.batch.clone().ok_or_else(|| {
                    LakehouseError::Upstream(format!(
                        "{}: commit {} of {} records no batch",
                        parent.table_name, commit.snapshot_id, candidate.branch
                    ))
                })
            })
            .collect::<Result<_, _>>()?;
        let current = match candidate.base {
            None => None,
            Some(base) => self.load_current_pin(parent, base).await?,
        };
        Ok(Some(CurrentRowsAt { current, batches }))
    }

    /// `change`, built for `main` over this client's view, as a change of the table's candidate; as
    /// it is for a table this run writes no candidate of.
    ///
    /// # Errors
    /// Returns `LakehouseError` when the table is missing or the change is no candidate's
    /// ([`onto_candidate`]).
    pub(super) async fn for_candidate(
        &self,
        change: TableChange,
    ) -> Result<TableChange, LakehouseError> {
        let table = change.table;
        if self.candidates.branch_of(table.as_str()).is_none() {
            return Ok(change);
        }
        let stored = self.load_table_as_stored(table).await?.ok_or_else(|| {
            LakehouseError::Upstream(format!("lakehouse table not found: {table}"))
        })?;
        let Some(branch) = self.candidate_of(table.as_str(), |branch| {
            branch_head(&stored.metadata, branch).is_some()
        }) else {
            return Ok(change);
        };
        let (requirements, updates) = onto_candidate(
            &stored.metadata,
            change.requirements,
            change.updates,
            branch,
        )
        .map_err(|reason| LakehouseError::InvalidContract(format!("{table}: {reason}")))?;
        Ok(TableChange {
            table,
            requirements,
            updates,
        })
    }

    /// One commit of iceberg-rust's for `main` to the table's candidate: the committer's view of the
    /// candidate commits through it.
    ///
    /// # Errors
    /// What [`Self::for_candidate`] refuses, and the catalog's refusal.
    pub async fn commit_to_candidate(&self, change: TableChange) -> Result<(), LakehouseError> {
        let change = self.for_candidate(change).await?;
        self.commit_table(change.table, change.body()).await
    }

    /// Publishes every candidate of the run, a table at a time: readers follow the release mark, which
    /// moves once all of them stand (`release.rs`). Empty when no table has one (the run wrote nothing,
    /// or it is published). A commit whose answer was lost is judged by the table afterwards.
    ///
    /// In the order the lane wrote them: a run cut off between two leaves what one cut off between the
    /// lane's own commits did, which its next run goes on from.
    ///
    /// # Errors
    /// Returns `LakehouseError` when one candidate cannot be published ([`publication`]), before any is,
    /// or the catalog refuses one: the run's next try publishes the rest.
    pub async fn publish_candidates(&self) -> Result<Vec<CandidatePublished>, LakehouseError> {
        let mut changes = Vec::new();
        for (table, branch) in self.candidates.tables()? {
            let Some(stored) = self.load_table_as_stored(table).await? else {
                continue;
            };
            if let Some((change, of)) = publication(table, &stored.metadata, branch)? {
                let written = lineage(&stored.metadata, Some(of.head))
                    .next()
                    .and_then(|head| head.timestamp_ms);
                changes.push((written, change, of));
            }
        }
        changes.sort_by_key(|(written, ..)| *written);
        let mut published = Vec::with_capacity(changes.len());
        for (_, change, of) in changes {
            let table = change.table;
            if let Err(refused) = self.commit_table(table, change.body()).await {
                let after = self.require_stored_refs(table).await?;
                if after.get("main") != Some(&of.head) || after.contains_key(&of.branch) {
                    return Err(refused);
                }
            }
            published.push(of);
        }
        Ok(published)
    }

    /// Removes every candidate of the run, and gives the tables that had one: their checks refused
    /// the load. The rows stay readable by snapshot until the expiry.
    ///
    /// # Errors
    /// Returns `LakehouseError` when the catalog refuses.
    pub async fn discard_candidates(&self) -> Result<Vec<String>, LakehouseError> {
        let mut tables = Vec::new();
        for (table, branch) in self.candidates.tables()? {
            let Some(stored) = self.load_table_as_stored(table).await? else {
                continue;
            };
            if let Some(head) = branch_head(&stored.metadata, branch) {
                let (requirements, updates) = removal(&stored.metadata, branch, head);
                let change = TableChange {
                    table,
                    requirements,
                    updates,
                };
                self.commit_table(table, change.body()).await?;
                tables.push(table.to_string());
            }
        }
        Ok(tables)
    }

    /// Each reference of the table as the catalog holds it, with its snapshot.
    async fn require_stored_refs(
        &self,
        table: TableName,
    ) -> Result<BTreeMap<String, i64>, LakehouseError> {
        let stored = self.load_table_as_stored(table).await?.ok_or_else(|| {
            LakehouseError::Upstream(format!("lakehouse table not found: {table}"))
        })?;
        Ok(stored
            .metadata
            .refs
            .into_iter()
            .map(|(name, reference)| (name, reference.snapshot_id))
            .collect())
    }
}

#[cfg(test)]
mod tests;
