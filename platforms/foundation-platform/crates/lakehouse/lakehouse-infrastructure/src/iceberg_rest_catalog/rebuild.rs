//! A declared rebuild that never leaves readers an empty table (2026-12-10 addendum 3
//! and 2026-12-15 addendum 5): Iceberg's write-audit-publish on a branch of the same table.
//!
//! - The reconciler starts the rebuild ([`IcebergRestCatalog::start_rebuild`]): one commit on branch
//!   `rebuild-<id>` whose snapshot holds no file, made on `main`'s head and marked [`REBUILD_MARK`].
//!   `main` is not touched, so readers keep reading the rows they read.
//! - The lane that writes the table runs with [`REBUILD_BRANCHES_ENV`] naming the branch and sees it
//!   as `main` (this client's loads, `view_branch`, and the committer's, [`onto_branch`]): it loads
//!   from nothing, as into a new table.
//! - Its data contract's checks read the branch the same way. When they pass,
//!   [`IcebergRestCatalog::publish_rebuild`] audits the branch and makes it `main` in one commit.
//!
//! A table's past ends at its rebuild's mark: a lineage walk stops there (`lineage`), and the durable
//! copies of the records of the commits before it are not the rebuilt table's
//! ([`stale_durable_copies`]).

use std::collections::{BTreeMap, BTreeSet};

use foundation_shared_kernel::settings::{self, non_blank};
use lakehouse_domain::{ChangedSource, LakehouseError};
use serde_json::{json, Map, Value};

use super::{
    branch_head, lineage, main_head, main_history, IcebergRefMetadata, IcebergRestCatalog,
    IcebergSnapshotMetadata, IcebergSnapshotSummary, IcebergTableMetadata, COMPACTION_OPERATION,
    EDITION_KEY, EDITION_PROPERTY_PREFIX, INGEST_OBJECTS_PROPERTY_PREFIX, NO_TABLES,
};

/// The variable a run's declared rebuilds arrive in: `<table>=<branch>` pairs, comma separated, or
/// `none` (`collect_lane.rebuild_setting`: the rebuilds of the tables the lane writes).
pub const REBUILD_BRANCHES_ENV: &str =
    foundation_shared_kernel::settings::names::LAKEHOUSE_REBUILD_BRANCHES;

/// The summary key of a rebuild's first commit, and the table property that says which rebuild the
/// table had (the reconciler leaves a table whose property is its declared id).
pub const REBUILD_MARK: &str = "perfectory.rebuild";

/// The `min-snapshots-to-keep` of a rebuild's branch: expiry keeps its whole lineage until it is
/// published, because the branch's view reads the records of all of it.
pub const REBUILD_BRANCH_KEEPS: i32 = 100_000;

/// The summary key of a commit's batch token (`lakehouse_ingest.py` `INGEST_BATCH_TOKEN_KEY`): a
/// durable copy is named by it or by its snapshot.
pub(super) const BATCH_TOKEN_KEY: &str = "foundation.ingest-batch-token";

/// The branch rebuild `id` is built on.
#[must_use]
pub fn rebuild_branch(id: &str) -> String {
    format!("rebuild-{id}")
}

/// The branch of a rebuild of the table that is started and not published ([`rebuild_branch`]).
pub(super) fn started(metadata: &IcebergTableMetadata) -> Option<&str> {
    metadata
        .refs
        .keys()
        .map(String::as_str)
        .find(|name| name.starts_with("rebuild-"))
}

/// The run's declared rebuilds as a setting (`foundation_shared_kernel::settings`).
#[derive(clap::Args, Clone, Debug, Default, Eq, PartialEq)]
pub struct RebuildBranchesSetting {
    /// `<table>=<branch>` pairs, comma separated, or `none`.
    #[arg(long = "lakehouse-rebuild-branches", env = REBUILD_BRANCHES_ENV, value_parser = non_blank)]
    pub branches: Option<String>,
}

/// The tables whose declared rebuild this run writes, each with its branch.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct RebuildBranches(BTreeMap<String, String>);

impl RebuildBranches {
    /// The rebuilds the process environment names (none when the variable is unset).
    ///
    /// # Errors
    /// `LakehouseError::InvalidContract` when the variable is blank or a pair is not
    /// `<table>=rebuild-<id>`.
    pub fn from_env() -> Result<Self, LakehouseError> {
        let setting = settings::from_env::<RebuildBranchesSetting>()
            .map_err(|error| LakehouseError::InvalidContract(settings::refusal(&error)))?;
        Self::parse(setting.branches.as_deref())
    }

    /// The rebuilds of a value of [`REBUILD_BRANCHES_ENV`].
    ///
    /// # Errors
    /// `LakehouseError::InvalidContract` naming a pair that is not `<table>=rebuild-<id>`.
    pub fn parse(value: Option<&str>) -> Result<Self, LakehouseError> {
        branch_pairs(REBUILD_BRANCHES_ENV, "rebuild-", value).map(Self)
    }

    /// The branch of `table`'s rebuild, when this run writes one.
    #[must_use]
    pub fn branch_of(&self, table: &str) -> Option<&str> {
        self.0.get(table).map(String::as_str)
    }

    /// Whether this run writes no declared rebuild.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Each table with its branch.
    #[must_use = "an iterator does nothing unless consumed"]
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0
            .iter()
            .map(|(table, branch)| (table.as_str(), branch.as_str()))
    }
}

/// The tables of `variable`'s value, each with its branch: `<table>=<prefix><id>` pairs, comma
/// separated, or [`NO_TABLES`].
pub(super) fn branch_pairs(
    variable: &str,
    prefix: &str,
    value: Option<&str>,
) -> Result<BTreeMap<String, String>, LakehouseError> {
    let mut branches = BTreeMap::new();
    for pair in value.unwrap_or_default().split(',').map(str::trim) {
        if pair.is_empty() || pair == NO_TABLES {
            continue;
        }
        let (table, branch) = pair
            .split_once('=')
            .filter(|(table, branch)| {
                table.contains('.') && branch.strip_prefix(prefix).is_some_and(|id| !id.is_empty())
            })
            .ok_or_else(|| {
                LakehouseError::InvalidContract(format!(
                    "{variable}: {pair:?} is not <table>={prefix}<id>"
                ))
            })?;
        branches.insert(table.to_owned(), branch.to_owned());
    }
    Ok(branches)
}

/// `metadata` as the lane rebuilding the table sees it: `branch`'s head as `main`, without the
/// durable copies of the commits before the rebuild's mark. Unchanged when the table has no such
/// branch (not started, or published: then `main` is the rebuilt table).
pub(super) fn view_branch(metadata: &mut IcebergTableMetadata, branch: &str) {
    let Some(head) = branch_head(metadata, branch) else {
        return;
    };
    for key in stale_copies(metadata, head) {
        metadata.properties.remove(&key);
    }
    metadata.refs.insert(
        "main".to_owned(),
        IcebergRefMetadata {
            snapshot_id: head,
            kind: "branch".to_owned(),
        },
    );
    metadata.current_snapshot_id = Value::from(head);
}

/// The durable copies in `metadata` that are not of `head`'s rebuilt lineage; none when that lineage
/// starts at no rebuild's mark.
fn stale_copies(metadata: &IcebergTableMetadata, head: i64) -> Vec<String> {
    let chain: Vec<&IcebergSnapshotMetadata> = lineage(metadata, Some(head)).collect();
    if !chain
        .last()
        .is_some_and(|start| start.summary.contains_key(REBUILD_MARK))
    {
        return Vec::new();
    }
    stale_durable_copies(
        chain.iter().map(|snapshot| {
            (
                snapshot.snapshot_id,
                snapshot
                    .summary
                    .get(BATCH_TOKEN_KEY)
                    .and_then(Value::as_str),
            )
        }),
        metadata
            .properties
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str())),
    )
}

/// Of `properties`, the durable copies that name no commit of `commits`.
///
/// `commits` is a rebuilt lineage, each commit's snapshot and batch token. The copies are a batch record's (`foundation.ingest-batch-objects.<snapshot
/// or token>`) and an edition's (`foundation.edition.<edition>` naming its snapshot). The committer's view of a rebuild's branch drops the same ones.
#[must_use]
pub fn stale_durable_copies<'a, 'b>(
    commits: impl IntoIterator<Item = (i64, Option<&'a str>)>,
    properties: impl IntoIterator<Item = (&'b str, &'b str)>,
) -> Vec<String> {
    let mut named = BTreeSet::new();
    let mut snapshots = BTreeSet::new();
    for (snapshot, token) in commits {
        snapshots.insert(snapshot.to_string());
        named.insert(snapshot.to_string());
        if let Some(token) = token {
            named.insert(token.to_owned());
        }
    }
    properties
        .into_iter()
        .filter(|(key, value)| {
            key.strip_prefix(INGEST_OBJECTS_PROPERTY_PREFIX)
                .map_or_else(
                    || key.starts_with(EDITION_PROPERTY_PREFIX) && !snapshots.contains(*value),
                    |name| !named.contains(name),
                )
        })
        .map(|(key, _)| key.to_owned())
        .collect()
}

/// The committer's iceberg-rust commit for `main`, made a commit of a rebuild's branch.
///
/// The commit was built over the view of the branch (`lakehouse_data_commit.rs`): each requirement and update that names `main`
/// names `branch`, and a reference set on it keeps the branch's whole lineage
/// ([`REBUILD_BRANCH_KEEPS`]).
#[must_use]
pub fn onto_branch(
    requirements: Vec<Value>,
    updates: Vec<Value>,
    branch: &str,
) -> (Vec<Value>, Vec<Value>) {
    let requirements = requirements
        .into_iter()
        .map(|mut requirement| {
            if requirement["type"] == "assert-ref-snapshot-id" && requirement["ref"] == "main" {
                requirement["ref"] = Value::from(branch);
            }
            requirement
        })
        .collect();
    let updates = updates
        .into_iter()
        .map(|mut update| {
            if update.get("ref-name").is_some_and(|name| *name == "main") {
                update["ref-name"] = Value::from(branch);
                if update["action"] == "set-snapshot-ref" {
                    update["min-snapshots-to-keep"] = Value::from(REBUILD_BRANCH_KEEPS);
                }
            }
            update
        })
        .collect();
    (requirements, updates)
}

/// A rebuild's first commit, written but not committed (`LakehouseDataCommitter::rebuild_start`): a
/// snapshot whose manifest list holds no manifest, on `main`'s head.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RebuildStart {
    /// The new snapshot.
    pub snapshot_id: i64,
    /// `main`'s head it is made on.
    pub parent_snapshot_id: i64,
    /// The table's next sequence number.
    pub sequence_number: i64,
    /// Its commit instant.
    pub timestamp_ms: i64,
    /// Its empty manifest list.
    pub manifest_list: String,
    /// The table's current schema.
    pub schema_id: i32,
}

/// What [`IcebergRestCatalog::publish_rebuild`] published.
#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize)]
pub struct RebuildPublished {
    /// The table.
    pub table: String,
    /// The rebuild's branch, removed.
    pub branch: String,
    /// The branch's head, now `main`.
    pub head: i64,
    /// `main`'s head before.
    pub replaced: Option<i64>,
    /// The rows of the published table.
    pub records: u64,
    /// The editions it holds.
    pub editions: usize,
    /// The durable copies of the commits before the rebuild, removed.
    pub removed_copies: usize,
}

/// The publishing commit of a rebuild's branch and what it publishes.
#[derive(Debug)]
struct Publication {
    body: Value,
    published: RebuildPublished,
}

fn operation(snapshot: &IcebergSnapshotMetadata) -> Option<&str> {
    snapshot.summary.get("operation").and_then(Value::as_str)
}

fn editions<'a>(
    lineage: impl Iterator<Item = &'a IcebergSnapshotMetadata>,
    properties: impl Iterator<Item = &'a String>,
) -> BTreeSet<String> {
    lineage
        .filter_map(|snapshot| snapshot.summary.get(EDITION_KEY)?.as_str())
        .filter(|edition| !edition.is_empty())
        .map(str::to_owned)
        .chain(
            properties
                .filter_map(|key| key.strip_prefix(EDITION_PROPERTY_PREFIX).map(str::to_owned)),
        )
        .collect()
}

/// The audit and commit that publish `branch` of `table` as `main`; `None` when the table has no
/// such branch.
///
/// The audit: the branch starts at a rebuild's mark on a snapshot `main` has, and `main` took no
/// commit since but compactions (`replace`, which change no row); the branch holds rows; and it
/// holds every edition `main` holds (a rebuild loads a table's history again, it loses none of it),
/// but those of a source the table's contract says another took the place of
/// ([`ChangedSource`]), once the branch holds an edition of that other.
fn publication(
    table: lakehouse_domain::TableName,
    metadata: &IcebergTableMetadata,
    branch: &str,
) -> Result<Option<Publication>, LakehouseError> {
    let refuse = |reason: String| {
        LakehouseError::Upstream(format!(
            "{table}: rebuild branch {branch} is not published, main is left as it is and the \
             branch stays for the lane's next run: {reason}"
        ))
    };
    let Some(head) = branch_head(metadata, branch) else {
        return Ok(None);
    };
    let chain: Vec<&IcebergSnapshotMetadata> = lineage(metadata, Some(head)).collect();
    let start = chain
        .last()
        .filter(|start| start.summary.contains_key(REBUILD_MARK))
        .ok_or_else(|| refuse("its lineage does not start at a rebuild's mark".to_owned()))?;
    let main = main_head(metadata);
    only_compacted_since(metadata, main, start.parent_snapshot_id).map_err(refuse)?;
    let records = IcebergRestCatalog::record_count_at(table, metadata, head)?;
    if records == 0 {
        return Err(refuse("it holds no row".to_owned()));
    }
    let stale: BTreeSet<String> = stale_copies(metadata, head).into_iter().collect();
    let on_branch = editions(
        chain.iter().copied(),
        metadata
            .properties
            .keys()
            .filter(|key| !stale.contains(*key)),
    );
    let on_main = editions(lineage(metadata, main), metadata.properties.keys());
    let changed = ChangedSource::of(table)
        .filter(|changed| on_branch.iter().any(|edition| changed.reads(edition)));
    let lost: Vec<&String> = on_main
        .difference(&on_branch)
        .filter(|edition| !changed.is_some_and(|changed| changed.left(edition)))
        .collect();
    if !lost.is_empty() {
        return Err(refuse(format!("it lacks editions main holds: {lost:?}")));
    }
    let recorded = recopied_editions(&chain, metadata, &stale);
    let removals: Vec<&String> = stale
        .iter()
        .filter(|key| !recorded.contains_key(key.as_str()))
        .collect();
    let mut updates = vec![
        json!({"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": head}),
        json!({"action": "remove-snapshot-ref", "ref-name": branch}),
    ];
    if !removals.is_empty() {
        updates.push(json!({"action": "remove-properties", "removals": removals}));
    }
    if !recorded.is_empty() {
        updates.push(json!({"action": "set-properties", "updates": recorded}));
    }
    Ok(Some(Publication {
        body: json!({
            "requirements": [
                {"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": main},
                {"type": "assert-ref-snapshot-id", "ref": branch, "snapshot-id": head}
            ],
            "updates": updates
        }),
        published: RebuildPublished {
            table: table.to_string(),
            branch: branch.to_owned(),
            head,
            replaced: main,
            records,
            editions: on_branch.len(),
            removed_copies: removals.len(),
        },
    }))
}

/// Whether `main` took no commit since `base`, the snapshot a branch started from, but compactions
/// (`replace`, which change no row); the reason when it did, or does not descend from it.
pub(super) fn only_compacted_since(
    metadata: &IcebergTableMetadata,
    main: Option<i64>,
    base: Option<i64>,
) -> Result<(), String> {
    let by_id: BTreeMap<i64, &IcebergSnapshotMetadata> = metadata
        .snapshots
        .iter()
        .map(|snapshot| (snapshot.snapshot_id, snapshot))
        .collect();
    let mut at = main;
    for _ in 0..=metadata.snapshots.len() {
        if at == base {
            return Ok(());
        }
        let commit = at.and_then(|id| by_id.get(&id)).ok_or_else(|| {
            format!("main ({main:?}) is not on the snapshot ({base:?}) the branch started from")
        })?;
        if operation(commit) != Some(COMPACTION_OPERATION) {
            return Err(format!(
                "main took commit {} ({}) after the branch started",
                commit.snapshot_id,
                operation(commit).unwrap_or("no operation")
            ));
        }
        at = commit.parent_snapshot_id;
    }
    Err(format!("main ({main:?}) does not descend from {base:?}"))
}

/// The edition copies the publishing commit sets: each edition the rebuilt lineage `chain` records
/// (newest first) whose copy is missing or is one of the `stale` ones, naming the snapshot that
/// recorded it.
fn recopied_editions(
    chain: &[&IcebergSnapshotMetadata],
    metadata: &IcebergTableMetadata,
    stale: &BTreeSet<String>,
) -> Map<String, Value> {
    let mut recorded = Map::new();
    for snapshot in chain {
        let Some(edition) = snapshot.summary.get(EDITION_KEY).and_then(Value::as_str) else {
            continue;
        };
        let property = format!("{EDITION_PROPERTY_PREFIX}{edition}");
        if !edition.is_empty()
            && (stale.contains(&property) || !metadata.properties.contains_key(&property))
            && !recorded.contains_key(&property)
        {
            recorded.insert(property, Value::from(snapshot.snapshot_id.to_string()));
        }
    }
    recorded
}

/// The commit that starts rebuild `id` with `start`: its snapshot, the branch at it, and the table
/// property that names the rebuild, on condition that `main` is still the snapshot it was made on
/// and the branch does not exist yet.
fn start_body(id: &str, start: &RebuildStart) -> Value {
    let branch = rebuild_branch(id);
    let mut summary = Map::new();
    summary.insert("operation".to_owned(), Value::from("delete"));
    summary.insert(REBUILD_MARK.to_owned(), Value::from(id));
    for total in [
        "total-records",
        "total-data-files",
        "total-delete-files",
        "total-position-deletes",
        "total-equality-deletes",
        "total-files-size",
    ] {
        summary.insert(total.to_owned(), Value::from("0"));
    }
    let mut marked = Map::new();
    marked.insert(REBUILD_MARK.to_owned(), Value::from(id));
    json!({
        "requirements": [
            {"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": start.parent_snapshot_id},
            {"type": "assert-ref-snapshot-id", "ref": branch, "snapshot-id": null}
        ],
        "updates": [
            {"action": "add-snapshot", "snapshot": {
                "snapshot-id": start.snapshot_id,
                "parent-snapshot-id": start.parent_snapshot_id,
                "sequence-number": start.sequence_number,
                "timestamp-ms": start.timestamp_ms,
                "manifest-list": start.manifest_list,
                "schema-id": start.schema_id,
                "summary": summary
            }},
            {"action": "set-snapshot-ref", "ref-name": branch, "type": "branch",
             "snapshot-id": start.snapshot_id, "min-snapshots-to-keep": REBUILD_BRANCH_KEEPS},
            {"action": "set-properties", "updates": marked}
        ]
    })
}

impl IcebergRestCatalog {
    /// Starts rebuild `id` of `table_name` with `start` in one commit (`start_body`). A commit whose
    /// answer was lost is judged by the table afterwards.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when `main` moved, the branch exists, or the catalog refuses.
    pub async fn start_rebuild(
        &self,
        table_name: lakehouse_domain::TableName,
        id: &str,
        start: &RebuildStart,
    ) -> Result<(), LakehouseError> {
        let branch = rebuild_branch(id);
        let outcome = self.commit_table(table_name, start_body(id, start)).await;
        if outcome.is_err() {
            let after = self.require_refs(table_name).await?;
            if after
                .refs
                .get(&branch)
                .is_some_and(|reference| reference.snapshot_id == start.snapshot_id)
            {
                return Ok(());
            }
        }
        outcome
    }

    /// The snapshots readers of `table_name` see, newest first: `main` as the catalog holds it, where
    /// the lane that rebuilds the table is shown its branch (`view_branch`). What a rebuild is held to
    /// before it takes `main`'s place. Empty when the table has none.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the catalog cannot be reached.
    pub async fn load_served_snapshot_history(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Vec<IcebergSnapshotSummary>, LakehouseError> {
        Ok(self
            .load_table_as_stored(table_name)
            .await?
            .map(|payload| main_history(&payload.metadata))
            .unwrap_or_default())
    }

    /// Publishes rebuild branch `branch` of `table_name` as its `main` after its audit
    /// (`publication`), in one commit that also removes the branch and the durable copies of the
    /// commits before the rebuild, and copies the editions the branch recorded. `Ok(None)` when the
    /// table has no such branch: never started (the table had no snapshot) or published already.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the table is missing, the audit refuses (the branch stays), or
    /// the catalog refuses the commit.
    pub async fn publish_rebuild(
        &self,
        table_name: lakehouse_domain::TableName,
        branch: &str,
    ) -> Result<Option<RebuildPublished>, LakehouseError> {
        let payload = self
            .load_table_as_stored(table_name)
            .await?
            .ok_or_else(|| {
                LakehouseError::Upstream(format!("lakehouse table not found: {table_name}"))
            })?;
        let Some(publication) = publication(table_name, &payload.metadata, branch)? else {
            return Ok(None);
        };
        let outcome = self.commit_table(table_name, publication.body).await;
        if outcome.is_err() {
            let after = self.require_refs(table_name).await?;
            if after
                .refs
                .get("main")
                .is_some_and(|main| main.snapshot_id == publication.published.head)
                && !after.refs.contains_key(branch)
            {
                return Ok(Some(publication.published));
            }
        }
        outcome.map(|()| Some(publication.published))
    }

    /// One commit of iceberg-rust's `requirements` and `updates` for `main` (the REST spec's JSON
    /// forms) to the branch of `table_name`'s rebuild this run writes ([`onto_branch`]): the
    /// committer's view of the branch commits through it.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when this run writes no rebuild of the table or the catalog refuses.
    pub async fn commit_to_rebuild_branch(
        &self,
        table_name: lakehouse_domain::TableName,
        requirements: Vec<Value>,
        updates: Vec<Value>,
    ) -> Result<(), LakehouseError> {
        let branch = self
            .rebuilds
            .branch_of(table_name.as_str())
            .ok_or_else(|| {
                LakehouseError::InvalidContract(format!(
                    "{table_name} is no rebuild this run writes ({REBUILD_BRANCHES_ENV})"
                ))
            })?;
        let (requirements, updates) = onto_branch(requirements, updates, branch);
        self.commit_table(
            table_name,
            json!({"requirements": requirements, "updates": updates}),
        )
        .await
    }

    /// The run's declared rebuilds.
    #[must_use]
    pub const fn rebuild_branches(&self) -> &RebuildBranches {
        &self.rebuilds
    }
}

#[cfg(test)]
mod tests;
