//! Snapshots written on a table's head but not committed: a rebuild's first (no manifest) and a
//! reshape (the head's manifests under the current schema, [`Reshape`]).

use iceberg::{
    spec::{ManifestFile, SnapshotRef},
    table::Table,
};
use lakehouse_infrastructure::iceberg_rest_catalog::{RebuildStart, Reshape};

/// `table`'s head rows under its current schema ([`Reshape`]), written but not committed; `None` when
/// the table has no snapshot or its head was written under its current schema.
///
/// # Errors
/// Returns the store's refusal.
pub async fn reshape_start(table: &Table) -> anyhow::Result<Option<Reshape>> {
    let metadata = table.metadata();
    let Some(head) = metadata
        .current_snapshot()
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
        start,
        totals,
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
