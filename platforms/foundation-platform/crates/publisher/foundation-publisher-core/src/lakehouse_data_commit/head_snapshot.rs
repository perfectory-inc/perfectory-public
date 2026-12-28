//! Snapshots written on a table's head but not committed: a rebuild's first (no manifest), a
//! reshape (the head's manifests under the current schema, [`Reshape`]) and a forget (only the files
//! the head added).

use std::collections::BTreeMap;

use anyhow::ensure;
use iceberg::{
    spec::{ManifestContentType, ManifestFile, SnapshotRef, MAIN_BRANCH},
    table::Table,
};
use lakehouse_infrastructure::iceberg_rest_catalog::{
    RebuildStart, Reshape, COMPACTION_OPERATION, CURRENT_RECORDS_KEY,
};

/// `table`'s head with only the data files the head itself appended, or with none when `keep_head` is
/// false: Iceberg's `overwrite`, which removes every other file's rows from `main` (their files go
/// when snapshot expiry removes the snapshots that name them). Written but not committed; `None` when
/// the table has no snapshot. A table of appended row versions forgets a version this way: its lane
/// appends every version it keeps once more, then keeps only that file. `current_records` is the
/// kept rows' count of current rows ([`CURRENT_RECORDS_KEY`]).
///
/// # Errors
/// The store's refusal, or a kept manifest of deletes (an append writes data only).
pub async fn forget_start(
    table: &Table,
    keep_head: bool,
    current_records: u64,
) -> anyhow::Result<Option<Reshape>> {
    let metadata = table.metadata();
    let Some(head) = metadata.current_snapshot() else {
        return Ok(None);
    };
    let kept: Vec<ManifestFile> = if keep_head {
        table
            .manifest_list_reader(head)
            .load()
            .await?
            .consume_entries()
            .into_iter()
            .filter(|manifest| manifest.added_snapshot_id == head.snapshot_id())
            .collect()
    } else {
        Vec::new()
    };
    ensure!(
        kept.iter()
            .all(|manifest| manifest.content == ManifestContentType::Data),
        "the head of {} added a manifest of deletes; a forget keeps appended data only",
        table.identifier()
    );
    let records: u64 = kept
        .iter()
        .map(|m| m.added_rows_count.unwrap_or(0) + m.existing_rows_count.unwrap_or(0))
        .sum();
    let files: u64 = kept
        .iter()
        .map(|m| u64::from(m.added_files_count.unwrap_or(0) + m.existing_files_count.unwrap_or(0)))
        .sum();
    let totals = BTreeMap::from(
        [
            ("total-records", records),
            ("total-data-files", files),
            ("total-delete-files", 0),
            ("total-position-deletes", 0),
            ("total-equality-deletes", 0),
            (CURRENT_RECORDS_KEY, current_records),
        ]
        .map(|(key, value)| (key.to_owned(), value.to_string())),
    );
    let moves_current_mark = metadata
        .properties()
        .get(lakehouse_domain::CURRENT_SNAPSHOT_PROPERTY)
        .is_some_and(|mark| *mark == head.snapshot_id().to_string());
    Ok(Some(Reshape {
        branch: MAIN_BRANCH.to_owned(),
        start: snapshot_on_head(table, head, "forget", kept).await?,
        totals,
        operation: "overwrite",
        moves_current_mark,
    }))
}

/// The head rows of `table`'s `branch` under its current schema ([`Reshape`]), written but not committed; `None` when
/// the table has no such branch or its head was written under its current schema.
///
/// # Errors
/// Returns the store's refusal.
pub async fn reshape_start(table: &Table, branch: &str) -> anyhow::Result<Option<Reshape>> {
    let metadata = table.metadata();
    let Some(head) = metadata
        .snapshot_for_ref(branch)
        .filter(|head| head.schema_id() != Some(metadata.current_schema_id()))
    else {
        return Ok(None);
    };
    let manifests = table
        .manifest_list_reader(head)
        .load()
        .await?
        .consume_entries();
    let start = snapshot_on_head(table, head, "reshape", manifests).await?;
    let totals = head
        .summary()
        .additional_properties
        .iter()
        .filter(|(key, _)| key.starts_with("total-"))
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    let moves_current_mark = metadata
        .properties()
        .get(lakehouse_domain::CURRENT_SNAPSHOT_PROPERTY)
        .is_some_and(|mark| *mark == head.snapshot_id().to_string());
    Ok(Some(Reshape {
        branch: branch.to_owned(),
        start,
        totals,
        operation: COMPACTION_OPERATION,
        moves_current_mark,
    }))
}

/// A snapshot on `head` under `table`'s current schema whose manifest list (named for `kind`) holds
/// `manifests`, written to the table's metadata folder but not committed.
pub(super) async fn snapshot_on_head(
    table: &Table,
    head: &SnapshotRef,
    kind: &str,
    manifests: impl IntoIterator<Item = ManifestFile>,
) -> anyhow::Result<RebuildStart> {
    let metadata = table.metadata();
    let snapshot_id = loop {
        let drawn = uuid::Uuid::new_v4().as_u64_pair().0 & 0x7fff_ffff_ffff_ffff;
        let drawn = i64::try_from(drawn)?;
        if drawn != 0 && metadata.snapshot_by_id(drawn).is_none() {
            break drawn;
        }
    };
    let sequence_number = metadata.last_sequence_number() + 1;
    let manifest_list = format!(
        "{}/metadata/snap-{snapshot_id}-{kind}-{}.avro",
        metadata.location().trim_end_matches('/'),
        uuid::Uuid::new_v4()
    );
    let output = table.file_io().new_output(&manifest_list)?;
    let mut writer = iceberg::spec::ManifestListWriter::v2(
        output.writer().await?,
        snapshot_id,
        Some(head.snapshot_id()),
        sequence_number,
    );
    writer.add_manifests(manifests.into_iter())?;
    writer.close().await?;
    Ok(RebuildStart {
        snapshot_id,
        parent_snapshot_id: head.snapshot_id(),
        sequence_number,
        timestamp_ms: chrono::Utc::now().timestamp_millis(),
        manifest_list,
        schema_id: metadata.current_schema_id(),
    })
}
