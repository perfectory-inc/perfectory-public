//! The catalog commits this repository makes itself through the Iceberg REST spec's
//! `POST .../tables/{table}`, for what iceberg-rust has no public action for: its newest release
//! (0.11.0, and its main on 2026-12-10) keeps `TableCommit` and `TransactionAction` crate-private,
//! has no action that sets a reference, and adds a column only at a schema's end. The one place
//! such a commit is made (root ADR-0124, second 2026-12-10 addendum).

use reqwest::StatusCode;

use lakehouse_domain::LakehouseError;
use outbound_http_infrastructure::redact_transport_error;

use super::{
    branch_head, lineage, main_head, unrecorded_editions, IcebergRestCatalog, IcebergSnapshotRefs,
};

impl IcebergRestCatalog {
    /// Publishes branch `branch` of `table_name` as `main` in one catalog commit and removes the
    /// branch (root ADR-0183): readers see every batch the branch staged at once, or none.
    ///
    /// The same commit copies every edition the published lineage records
    /// (`foundation.edition` in a snapshot summary, root ADR-0317) into a table property
    /// `foundation.edition.<edition>` the table does not hold yet (ADR-0328): summaries expire
    /// after 30 days (root ADR-0237), and an edition with no changed key has no row that says so.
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
    /// `main` moved off its lineage (root ADR-0183), so the next load stages from the current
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
    /// so a column the contract places between two (root ADR-0124, second 2026-12-10 addendum) is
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

    pub(super) async fn require_refs(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<IcebergSnapshotRefs, LakehouseError> {
        self.load_snapshot_refs(table_name).await?.ok_or_else(|| {
            LakehouseError::Upstream(format!("lakehouse table not found: {table_name}"))
        })
    }

    /// One `POST .../tables/{table}` commit. Not retried: its requirements make a lost answer
    /// detectable by reading the table again, which the callers do.
    pub(super) async fn commit_table(
        &self,
        table_name: lakehouse_domain::TableName,
        body: serde_json::Value,
    ) -> Result<(), LakehouseError> {
        let catalog_prefix = self.catalog_prefix().await?;
        let url = self.load_table_url(&catalog_prefix, table_name)?;
        let response = self
            .with_catalog_headers(self.client.post(url))
            .await?
            .json(&body)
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
            return Ok(());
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
