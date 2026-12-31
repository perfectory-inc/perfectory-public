//! The catalog commits this repository makes itself through the Iceberg REST spec's
//! `POST .../tables/{table}` and `POST .../transactions/commit`, for what iceberg-rust has no public
//! action for: its newest release (0.11.0, and its main on 2026-12-10) keeps `TableCommit` and
//! `TransactionAction` crate-private, has no action that sets a reference, commits one table at a
//! time, and adds a column only at a schema's end. The one place such a commit is made (second
//! 2026-12-10 addendum).

use std::collections::BTreeMap;

use reqwest::StatusCode;
use serde_json::{json, Map, Value};

use lakehouse_domain::{LakehouseError, CURRENT_SNAPSHOT_PROPERTY};
use outbound_http_infrastructure::redact_transport_error;

use super::{
    branch_head, lineage, main_head, onto_branch, parse_table_name, unrecorded_editions,
    IcebergRestCatalog, IcebergSnapshotRefs, RebuildStart, TableAt,
};
use crate::lakehouse_config::LakehouseCatalogProvider;

/// One table's part of a commit of several ([`IcebergRestCatalog::commit_tables`]), in the REST
/// spec's JSON forms.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TableChange {
    /// The table it changes.
    pub table: lakehouse_domain::TableName,
    /// What must still hold of the table.
    pub requirements: Vec<Value>,
    /// What becomes of it.
    pub updates: Vec<Value>,
}

impl TableChange {
    fn body(&self) -> Value {
        json!({"requirements": self.requirements, "updates": self.updates})
    }
}

/// The head rows of `main`, or of a rebuild's branch, under the table's current schema, written but not committed.
///
/// `lakehouse_data_commit::reshape_start` writes it: a snapshot of the head's manifests whose schema
/// is the current one. A schema commit makes no snapshot, and `DuckDB` reads a pinned snapshot under the
/// schema it was written with (duckdb-iceberg `IcebergTable::GetSchemaVersion`): a pin on the head
/// would not see a column added since (2026-12-18: the first build of
/// `silver.industrial_complex__current` read the head of 12-15 and found no `hierarchy_level`).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Reshape {
    /// The branch it is made on: `main`, or a rebuild's.
    pub branch: String,
    /// The snapshot, its manifest list the head's manifests.
    pub start: RebuildStart,
    /// The snapshot's `total-*` summary counts: the head's, unchanged, for a compaction.
    pub totals: BTreeMap<String, String>,
    /// Iceberg's operation: [`COMPACTION_OPERATION`](super::COMPACTION_OPERATION), or `overwrite` for a snapshot that keeps only some of the
    /// head's files (`lakehouse_data_commit::forget_start`).
    pub operation: &'static str,
    /// Whether the table's [`CURRENT_SNAPSHOT_PROPERTY`] names the head: its readers' pin moves too.
    pub moves_current_mark: bool,
}

impl Reshape {
    /// Its commit on its branch (the REST spec's requirements and updates), while the branch is still at the
    /// head it was made on. A compaction to every reader of the table (Iceberg's `replace`: no row
    /// changed, no pin moves), or an `overwrite` that removes rows.
    #[must_use]
    pub fn body(&self) -> Value {
        let (requirements, updates) = self.parts();
        json!({"requirements": requirements, "updates": updates})
    }

    /// [`Self::body`] as `table`'s change, for a caller that adds to it.
    #[must_use]
    pub fn change(&self, table: lakehouse_domain::TableName) -> TableChange {
        let (requirements, updates) = self.parts();
        TableChange {
            table,
            requirements,
            updates,
        }
    }

    fn parts(&self) -> (Vec<Value>, Vec<Value>) {
        let reshape = self;
        let start = &reshape.start;
        let mut summary: Map<String, Value> = reshape
            .totals
            .iter()
            .map(|(key, value)| (key.clone(), Value::from(value.as_str())))
            .collect();
        summary.insert("operation".to_owned(), Value::from(reshape.operation));
        let mut updates = vec![
            json!({"action": "add-snapshot", "snapshot": {
                "snapshot-id": start.snapshot_id,
                "parent-snapshot-id": start.parent_snapshot_id,
                "sequence-number": start.sequence_number,
                "timestamp-ms": start.timestamp_ms,
                "manifest-list": start.manifest_list,
                "schema-id": start.schema_id,
                "summary": summary
            }}),
            json!({"action": "set-snapshot-ref", "ref-name": "main", "type": "branch",
               "snapshot-id": start.snapshot_id}),
        ];
        if reshape.moves_current_mark {
            updates.push(json!({"action": "set-properties", "updates": {
                CURRENT_SNAPSHOT_PROPERTY: start.snapshot_id.to_string()
            }}));
        }
        let requirements = vec![
            json!({"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": start.parent_snapshot_id}),
        ];
        if reshape.branch == "main" {
            (requirements, updates)
        } else {
            onto_branch(requirements, updates, &reshape.branch)
        }
    }
}

impl IcebergRestCatalog {
    /// Publishes branch `branch` of `table_name` as `main` in one catalog commit and removes the
    /// branch: readers see every batch the branch staged at once, or none.
    ///
    /// The same commit copies every edition the published lineage records
    /// (`foundation.edition` in a snapshot summary) into a table property
    /// `foundation.edition.<edition>` the table does not hold yet: summaries expire
    /// after 30 days, and an edition with no changed key has no row that says so.
    ///
    /// Only a fast-forward is published: `main` must still be a snapshot in the branch's lineage,
    /// so nothing committed to `main` since the branch was made is lost. The commit asserts both
    /// references, so a commit racing it is refused rather than overwritten. A commit whose answer
    /// was lost is judged by the table afterwards.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the table or the branch is missing, `main` moved off the
    /// branch's lineage, or the catalog refuses the commit.
    pub async fn publish_branch(
        &self,
        table_name: lakehouse_domain::TableName,
        branch: &str,
    ) -> Result<i64, LakehouseError> {
        let payload = self.load_table_response(table_name).await?.ok_or_else(|| {
            LakehouseError::Upstream(format!(
                "{table_name} does not exist; branch {branch} cannot be published"
            ))
        })?;
        let metadata = &payload.metadata;
        let head = branch_head(metadata, branch).ok_or_else(|| {
            LakehouseError::Upstream(format!("{table_name} has no branch {branch} to publish"))
        })?;
        let main = main_head(metadata);
        if let Some(main) = main {
            if !lineage(metadata, Some(head)).any(|snapshot| snapshot.snapshot_id == main) {
                return Err(LakehouseError::Upstream(format!(
                    "{table_name}'s main ({main}) is not in branch {branch}'s lineage: main moved \
                     after the load began, and publishing would drop that commit"
                )));
            }
        }
        let mut updates = vec![
            serde_json::json!({"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": head}),
            serde_json::json!({"action": "remove-snapshot-ref", "ref-name": branch}),
        ];
        let editions = unrecorded_editions(metadata, head);
        if !editions.is_empty() {
            updates.push(serde_json::json!({"action": "set-properties", "updates": editions}));
        }
        let outcome = self
            .commit_table(
                table_name,
                serde_json::json!({
                    "requirements": [
                        {"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": main},
                        {"type": "assert-ref-snapshot-id", "ref": branch, "snapshot-id": head}
                    ],
                    "updates": updates
                }),
            )
            .await;
        if outcome.is_err() {
            let after = self.require_refs(table_name).await?;
            if after
                .refs
                .get("main")
                .is_some_and(|main| main.snapshot_id == head)
                && !after.refs.contains_key(branch)
            {
                return Ok(head);
            }
        }
        outcome.map(|()| head)
    }

    /// Removes branch `branch` of `table_name` when it cannot be published any more because
    /// `main` moved off its lineage, so the next load stages from the current
    /// `main`. Returns whether it removed one. A branch `main` is still in the lineage of is kept:
    /// a resumed load continues on it.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the name is a tag or the catalog refuses the commit.
    pub async fn remove_stale_branch(
        &self,
        table_name: lakehouse_domain::TableName,
        branch: &str,
    ) -> Result<bool, LakehouseError> {
        let Some(payload) = self.load_table_response(table_name).await? else {
            return Ok(false);
        };
        let metadata = &payload.metadata;
        let Some(reference) = metadata.refs.get(branch) else {
            return Ok(false);
        };
        if reference.kind != "branch" {
            return Err(LakehouseError::Upstream(format!(
                "{table_name}'s {branch} is a {}, not a load branch",
                reference.kind
            )));
        }
        let head = reference.snapshot_id;
        let current = main_head(metadata).is_none_or(|main| {
            lineage(metadata, Some(head)).any(|snapshot| snapshot.snapshot_id == main)
        });
        if current {
            return Ok(false);
        }
        self.commit_table(
            table_name,
            serde_json::json!({
                "requirements": [{"type": "assert-ref-snapshot-id", "ref": branch, "snapshot-id": head}],
                "updates": [{"action": "remove-snapshot-ref", "ref-name": branch}]
            }),
        )
        .await
        .map(|()| true)
    }

    /// Commits one tag `tag_name` on `snapshot_id` of `table_name`, only where no reference of
    /// that name exists yet (requirement `assert-ref-snapshot-id` with a null snapshot).
    ///
    /// A tag without `max-ref-age-ms` never expires: Iceberg's snapshot expiry keeps every
    /// snapshot a live reference names. A tag already on the same snapshot is left as it is (a
    /// re-run); one on another snapshot is refused, never moved.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the table or the snapshot is gone, the name is taken by
    /// another snapshot or by a branch, or the catalog refuses the commit.
    pub async fn create_tag(
        &self,
        table_name: lakehouse_domain::TableName,
        tag_name: &str,
        snapshot_id: i64,
    ) -> Result<(), LakehouseError> {
        self.create_ref(table_name, tag_name, "tag", snapshot_id)
            .await
    }

    /// Commits one branch `branch` on `snapshot_id` of `table_name`, as [`Self::create_tag`]
    /// commits a tag: only where no reference of that name exists yet. The lanes' load branches come
    /// from the engine that loads them; this is the writes check's.
    ///
    /// # Errors
    ///
    /// As [`Self::create_tag`].
    pub async fn create_branch(
        &self,
        table_name: lakehouse_domain::TableName,
        branch: &str,
        snapshot_id: i64,
    ) -> Result<(), LakehouseError> {
        self.create_ref(table_name, branch, "branch", snapshot_id)
            .await
    }

    /// One reference `name` of `kind` (`tag` or `branch`) on `snapshot_id`, made where none of
    /// that name exists; the same one already there is a re-run, another is refused, never moved.
    async fn create_ref(
        &self,
        table_name: lakehouse_domain::TableName,
        name: &str,
        kind: &str,
        snapshot_id: i64,
    ) -> Result<(), LakehouseError> {
        let refs = self.require_refs(table_name).await?;
        if let Some(existing) = refs.refs.get(name) {
            return if existing.kind == kind && existing.snapshot_id == snapshot_id {
                Ok(())
            } else {
                Err(LakehouseError::Upstream(format!(
                    "{table_name} already has a {} named {name} on snapshot {}; a reference is \
                     never moved",
                    existing.kind, existing.snapshot_id
                )))
            };
        }
        if !refs.snapshot_ids.contains(&snapshot_id) {
            return Err(LakehouseError::Upstream(format!(
                "{table_name} no longer holds snapshot {snapshot_id}; no {kind} can name it"
            )));
        }
        let outcome = self
            .commit_table(
                table_name,
                serde_json::json!({
                    "requirements": [
                        {"type": "assert-ref-snapshot-id", "ref": name, "snapshot-id": null}
                    ],
                    "updates": [
                        {
                            "action": "set-snapshot-ref",
                            "ref-name": name,
                            "type": kind,
                            "snapshot-id": snapshot_id
                        }
                    ]
                }),
            )
            .await;
        // A commit whose answer was lost may still have landed: the table is the record.
        if outcome.is_err() {
            let after = self.require_refs(table_name).await?;
            if after
                .refs
                .get(name)
                .is_some_and(|found| found.kind == kind && found.snapshot_id == snapshot_id)
            {
                return Ok(());
            }
        }
        outcome
    }

    /// Makes `schema` (the Iceberg REST spec's JSON of a schema, its field ids assigned) the current
    /// schema of `table_name` while its current schema is `current_schema_id`: one commit of
    /// `add-schema` and `set-current-schema` -1 under `assert-current-schema-id` (Iceberg REST spec,
    /// `open-api/rest-catalog-open-api.yaml`). iceberg-rust's newest release (0.11.0, and its main on
    /// 2026-12-10) adds a column only at a schema's end and keeps a positioned commit crate-private,
    /// so a column the contract places between two (second 2026-12-10 addendum) is
    /// committed here, the one REST path this repository keeps for what iceberg-rust lacks.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the run may not touch the table or the catalog refuses the
    /// commit (a conflict when the current schema moved meanwhile).
    pub async fn set_current_schema(
        &self,
        table_name: lakehouse_domain::TableName,
        current_schema_id: i32,
        schema: serde_json::Value,
    ) -> Result<(), LakehouseError> {
        self.allowed.check(table_name.as_str())?;
        self.commit_table(
            table_name,
            serde_json::json!({
                "requirements": [
                    {"type": "assert-current-schema-id", "current-schema-id": current_schema_id}
                ],
                "updates": [
                    {"action": "add-schema", "schema": schema},
                    {"action": "set-current-schema", "schema-id": -1}
                ]
            }),
        )
        .await
    }

    /// Removes tag `tag_name` of `table_name`, only while it still names `snapshot_id`
    /// (requirement `assert-ref-snapshot-id`). An absent tag is already removed. Never removes a
    /// branch.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the name is a branch or another snapshot's tag, or the
    /// catalog refuses the commit.
    pub async fn remove_tag(
        &self,
        table_name: lakehouse_domain::TableName,
        tag_name: &str,
        snapshot_id: i64,
    ) -> Result<(), LakehouseError> {
        let refs = self.require_refs(table_name).await?;
        let Some(existing) = refs.refs.get(tag_name) else {
            return Ok(());
        };
        if existing.kind != "tag" || existing.snapshot_id != snapshot_id {
            return Err(LakehouseError::Upstream(format!(
                "{table_name}'s {} {tag_name} names snapshot {}, not the tag on {snapshot_id} \
                 this release expected; it is left in place",
                existing.kind, existing.snapshot_id
            )));
        }
        self.commit_table(
            table_name,
            serde_json::json!({
                "requirements": [
                    {"type": "assert-ref-snapshot-id", "ref": tag_name, "snapshot-id": snapshot_id}
                ],
                "updates": [{"action": "remove-snapshot-ref", "ref-name": tag_name}]
            }),
        )
        .await
    }

    /// Commits `reshape` to `table_name` ([`Reshape::body`]). A commit whose answer was lost is judged
    /// by the table afterwards.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the run may not touch the table, `main` moved, or the catalog
    /// refuses the commit.
    pub async fn reshape(
        &self,
        table_name: lakehouse_domain::TableName,
        reshape: &Reshape,
    ) -> Result<(), LakehouseError> {
        self.allowed.check(table_name.as_str())?;
        let outcome = self.commit_table(table_name, reshape.body()).await;
        if outcome.is_err()
            && self
                .require_refs(table_name)
                .await?
                .refs
                .get(&reshape.branch)
                .is_some_and(|head| head.snapshot_id == reshape.start.snapshot_id)
        {
            return Ok(());
        }
        outcome
    }

    pub(super) async fn require_refs(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<IcebergSnapshotRefs, LakehouseError> {
        self.load_snapshot_refs(table_name).await?.ok_or_else(|| {
            LakehouseError::Upstream(format!("lakehouse table not found: {table_name}"))
        })
    }

    /// Commits `changes`, one of each table, as one: the catalog makes every table's new snapshot
    /// current or none (the REST spec's `POST .../transactions/commit`). The change of a table this
    /// run writes a candidate of goes to its branch (`candidate.rs`). Not retried, as
    /// [`Self::commit_table`]: after a lost answer the tables say whether it landed.
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the run may not touch a table, one is a rebuild this run writes
    /// (its commits go to the rebuild's branch), a requirement no longer holds or the catalog refuses.
    pub async fn commit_tables(&self, changes: Vec<TableChange>) -> Result<(), LakehouseError> {
        let mut placed = Vec::with_capacity(changes.len());
        for change in changes {
            if self.rebuilds.branch_of(change.table.as_str()).is_some() {
                return Err(LakehouseError::InvalidContract(format!(
                    "{} is a rebuild this run writes: its commits go to the rebuild's branch, one table at a time",
                    change.table
                )));
            }
            placed.push(self.for_candidate(change).await?);
        }
        self.send_changes(placed).await
    }

    /// The commit of [`Self::commit_tables`], each change on the branch it names. AWS Glue commits a table at a
    /// time: there one change is its table's own commit, and several are refused before any is sent.
    pub(super) async fn send_changes(
        &self,
        changes: Vec<TableChange>,
    ) -> Result<(), LakehouseError> {
        if self.config.provider == LakehouseCatalogProvider::AwsGlue {
            let [change] = changes.as_slice() else {
                return Err(LakehouseError::InvalidContract(format!(
                    "AWS Glue commits a table at a time, not {} as one",
                    changes.len()
                )));
            };
            return self.commit_change(change).await.map(drop);
        }
        let mut names = Vec::with_capacity(changes.len());
        let mut table_changes = Vec::with_capacity(changes.len());
        for change in changes {
            self.allowed.check(change.table.as_str())?;
            let (namespace, name) = parse_table_name(change.table.as_str())?;
            table_changes.push(json!({
                "identifier": {"namespace": namespace, "name": name},
                "requirements": change.requirements,
                "updates": change.updates,
            }));
            names.push(change.table.as_str());
        }
        let mut url = self.base_v1_url()?;
        let prefix = self.catalog_prefix().await?;
        url.path_segments_mut()
            .map_err(|()| LakehouseError::Upstream("catalog URI cannot be a base".into()))?
            .extend([prefix.as_str(), "transactions", "commit"]);
        self.post_commit(
            url,
            &names.join(", "),
            json!({"table-changes": table_changes}),
        )
        .await
        .map(drop)
    }

    /// Commits `change` to its table as it is, on whatever branch it names, and says where the catalog's answer has
    /// the table's metadata file since. For the transport of a whole catalog (AWS Glue's); a run's own commits go
    /// where its candidates and rebuilds are. Not retried, as [`Self::commit_table`].
    ///
    /// # Errors
    ///
    /// Returns `LakehouseError` when the run may not touch the table, a requirement no longer holds or the catalog
    /// refuses.
    pub async fn commit_change(&self, change: &TableChange) -> Result<String, LakehouseError> {
        self.allowed.check(change.table.as_str())?;
        let answer = self.post_table(change.table, change.body()).await?;
        let table: TableAt = answer.json().await.map_err(|error| {
            LakehouseError::Upstream(format!(
                "Iceberg REST commit to {} landed, but its answer names no metadata file: {}",
                change.table,
                redact_transport_error(&error)
            ))
        })?;
        Ok(table.metadata_location)
    }

    /// One `POST .../tables/{table}` commit. Not retried: its requirements make a lost answer
    /// detectable by reading the table again, which the callers do.
    pub(super) async fn commit_table(
        &self,
        table_name: lakehouse_domain::TableName,
        body: serde_json::Value,
    ) -> Result<(), LakehouseError> {
        self.post_table(table_name, body).await.map(drop)
    }

    async fn post_table(
        &self,
        table_name: lakehouse_domain::TableName,
        body: serde_json::Value,
    ) -> Result<reqwest::Response, LakehouseError> {
        let catalog_prefix = self.catalog_prefix().await?;
        let url = self.load_table_url(&catalog_prefix, table_name)?;
        self.post_commit(url, table_name.as_str(), body).await
    }

    async fn post_commit(
        &self,
        url: reqwest::Url,
        table_name: &str,
        body: serde_json::Value,
    ) -> Result<reqwest::Response, LakehouseError> {
        let response = self
            .with_catalog_headers(self.client.post(url).json(&body))
            .await?
            .send()
            .await
            .map_err(|error| {
                LakehouseError::Upstream(format!(
                    "Iceberg REST commit to {table_name} failed: {}",
                    redact_transport_error(&error)
                ))
            })?;
        let status = response.status();
        if status.is_success() {
            return Ok(response);
        }
        Err(LakehouseError::Upstream(match status {
            StatusCode::CONFLICT => format!(
                "Iceberg REST commit to {table_name} conflicted: a requirement no longer holds"
            ),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => format!(
                "Iceberg REST commit to {table_name} was refused with status {status}: the catalog \
                 token may read the catalog but not commit to it. Pinning a snapshot with a tag \
                 is a table commit and needs a token with catalog write permission"
            ),
            _ => format!("Iceberg REST commit to {table_name} failed with status {status}"),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::iceberg_rest_catalog::{COMPACTION_OPERATION, REBUILD_BRANCH_KEEPS};

    fn reshape(moves_current_mark: bool) -> Reshape {
        Reshape {
            branch: "main".to_owned(),
            start: RebuildStart {
                snapshot_id: 22,
                parent_snapshot_id: 21,
                sequence_number: 9,
                timestamp_ms: 1_000,
                manifest_list: "s3://lake/t/metadata/snap-22-reshape.avro".to_owned(),
                schema_id: 3,
            },
            totals: BTreeMap::from([("total-records".to_owned(), "1442".to_owned())]),
            operation: COMPACTION_OPERATION,
            moves_current_mark,
        }
    }

    #[test]
    fn a_reshape_is_a_compaction_of_the_heads_rows_under_the_current_schema() {
        let body = reshape(false).body();
        assert_eq!(
            body["requirements"],
            json!([{"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": 21}])
        );
        let added = &body["updates"][0]["snapshot"];
        assert_eq!(added["parent-snapshot-id"], 21);
        assert_eq!(added["schema-id"], 3);
        assert_eq!(added["summary"]["operation"], COMPACTION_OPERATION);
        assert_eq!(added["summary"]["total-records"], "1442");
        assert_eq!(
            body["updates"][1],
            json!({"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": 22})
        );
        assert_eq!(body["updates"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn a_rebuilds_branch_is_reshaped_without_touching_main() {
        let branch = "rebuild-2026-12-26-one-row-an-address";
        let body = Reshape {
            branch: branch.to_owned(),
            ..reshape(false)
        }
        .body();
        assert_eq!(
            body["requirements"],
            json!([{"type": "assert-ref-snapshot-id", "ref": branch, "snapshot-id": 21}])
        );
        assert_eq!(
            body["updates"][1],
            json!({"action": "set-snapshot-ref", "ref-name": branch, "type": "branch", "snapshot-id": 22,
                   "min-snapshots-to-keep": REBUILD_BRANCH_KEEPS})
        );
        assert_eq!(body["updates"].as_array().map(Vec::len), Some(2));
    }

    #[test]
    fn a_current_tables_readers_pin_moves_with_its_head() {
        let body = reshape(true).body();
        assert_eq!(
            body["updates"][2],
            json!({"action": "set-properties", "updates": {CURRENT_SNAPSHOT_PROPERTY: "22"}})
        );
    }
}
