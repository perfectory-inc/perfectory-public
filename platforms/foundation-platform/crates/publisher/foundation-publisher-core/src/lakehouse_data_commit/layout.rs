//! What a table's contract says of its columns, its partitioning and its order, as Iceberg writes them, and the commit
//! that brings a table's partitioning and order to them.

use std::sync::Arc;

use anyhow::Context as _;
use iceberg::{
    spec::{
        NestedField, NullOrder, Schema, SortDirection, SortField, SortOrder, Transform, Type,
        UnboundPartitionSpec,
    },
    table::Table,
};
use lakehouse_domain::LakehouseTableContract;
use lakehouse_infrastructure::iceberg_rest_catalog::TableChange;
use serde_json::json;

use super::column_type::iceberg_type;

/// A contract's schema (field ids in column order), partition spec and sort order: the shape
/// [`super::LakehouseDataCommitter::create_table_if_absent`] creates, and the one the catalog's reconciler
/// holds a declared table to.
///
/// # Errors
/// Refuses a column type or partition entry this has no Iceberg form for.
pub fn contract_layout(
    contract: &LakehouseTableContract,
) -> anyhow::Result<(Schema, UnboundPartitionSpec, SortOrder)> {
    let mut fields = Vec::with_capacity(contract.columns.len());
    for (index, column) in contract.columns.iter().enumerate() {
        let id = i32::try_from(index + 1)?;
        let kind = Type::Primitive(iceberg_type(column.logical_type)?);
        fields.push(Arc::new(if column.required {
            NestedField::required(id, column.name, kind)
        } else {
            NestedField::optional(id, column.name, kind)
        }));
    }
    let schema = Schema::builder().with_fields(fields).build()?;
    let (partition, order) = layout_over(contract, &schema)?.with_context(|| {
        format!(
            "{} is divided or ordered by a column it does not have",
            contract.table_name
        )
    })?;
    Ok((schema, partition, order))
}

/// The contract's partition spec and sort order over the columns `schema` has under its names, or `None` when it lacks
/// one they name: a table that lived through changes gives its columns other ids than a new one.
fn layout_over(
    contract: &LakehouseTableContract,
    schema: &Schema,
) -> anyhow::Result<Option<(UnboundPartitionSpec, SortOrder)>> {
    // iceberg-rust leaves an id no one gave out of its request, and AWS Glue's reader of one (Iceberg 1.6.1's
    // PartitionSpecParser) takes no spec without it.
    let mut partition = UnboundPartitionSpec::builder().with_spec_id(0);
    for entry in contract.partition_spec {
        // `truncate(width, column)` and `bucket(count, column)`, the transforms the contracts name, as Iceberg
        // names their fields (`<column>_trunc`, `<column>_bucket`); anything else is the column itself. Incident:
        // the first Lakekeeper reconcile of B2's tables (2026-12-04) read `bucket(32, mgm_bldrgst_pk)` as a column.
        let transformed = [("truncate(", "_trunc"), ("bucket(", "_bucket")]
            .into_iter()
            .find_map(|(prefix, suffix)| {
                entry
                    .strip_prefix(prefix)
                    .and_then(|rest| rest.strip_suffix(')'))
                    .map(|arguments| (prefix, suffix, arguments))
            });
        let (column, transform, name) = match transformed {
            Some((prefix, suffix, arguments)) => {
                let (width, column) = arguments
                    .split_once(',')
                    .with_context(|| format!("{entry} is not {prefix}n, column)"))?;
                let column = column.trim();
                let width = width.trim().parse()?;
                let transform = if prefix == "bucket(" {
                    Transform::Bucket(width)
                } else {
                    Transform::Truncate(width)
                };
                (column, transform, format!("{column}{suffix}"))
            }
            None => (*entry, Transform::Identity, (*entry).to_owned()),
        };
        let Some(id) = schema.field_id_by_name(column) else {
            return Ok(None);
        };
        partition = partition.add_partition_field(id, name, transform)?;
    }
    let mut order = SortOrder::builder();
    for column in contract.sort_order {
        let Some(id) = schema.field_id_by_name(column) else {
            return Ok(None);
        };
        order.with_sort_field(
            SortField::builder()
                .source_id(id)
                .transform(Transform::Identity)
                .direction(SortDirection::Ascending)
                .null_order(NullOrder::First)
                .build(),
        );
    }
    let order = if contract.sort_order.is_empty() {
        SortOrder::unsorted_order()
    } else {
        order.with_order_id(1).build_unbound()?
    };
    Ok(Some((partition.build(), order)))
}

/// The commit that gives `live` its contract's partitioning and order, or `None` when it has them, or still lacks a
/// column they name.
///
/// What is written from then on takes them, and a file that is there keeps the ones it was written under (Iceberg's
/// spec, "Partition Evolution"). The partition fields are sent with their ids: a catalog left to number a new one could
/// give it an id an older field has.
///
/// # Errors
/// The contract names a layout this has no Iceberg form for.
pub fn relaid(
    live: &Table,
    contract: &LakehouseTableContract,
) -> anyhow::Result<Option<TableChange>> {
    let held = live.metadata();
    let Some((partition, order)) = layout_over(contract, held.current_schema())? else {
        return Ok(None);
    };
    let made = held
        .clone()
        .into_builder(None)
        .add_default_partition_spec(partition)?
        .add_sort_order(order)?
        .set_default_sort_order(-1)?
        .build()?
        .metadata;
    let mut updates = Vec::new();
    if made.default_partition_spec_id() != held.default_partition_spec_id() {
        updates.push(json!({"action": "add-spec", "spec": made.default_partition_spec().as_ref()}));
        updates.push(json!({"action": "set-default-spec", "spec-id": -1}));
    }
    if made.default_sort_order_id() != held.default_sort_order_id() {
        updates.push(
            json!({"action": "add-sort-order", "sort-order": made.default_sort_order().as_ref()}),
        );
        updates.push(json!({"action": "set-default-sort-order", "sort-order-id": -1}));
    }
    Ok((!updates.is_empty()).then(|| TableChange {
        table: contract.table_name,
        requirements: vec![
            json!({"type": "assert-current-schema-id", "current-schema-id": held.current_schema_id()}),
            json!({"type": "assert-last-assigned-partition-id", "last-assigned-partition-id": held.last_partition_id()}),
            json!({"type": "assert-default-spec-id", "default-spec-id": held.default_partition_spec_id()}),
            json!({"type": "assert-default-sort-order-id", "default-sort-order-id": held.default_sort_order_id()}),
        ],
        updates,
    }))
}

#[cfg(test)]
mod tests;
