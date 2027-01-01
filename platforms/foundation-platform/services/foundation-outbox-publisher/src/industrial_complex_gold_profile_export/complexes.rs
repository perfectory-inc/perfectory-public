//! The industrial complexes of the customers' edition (`edition_tables`): of each the line the list of them has and its
//! document, which the data API hands on as they are.

use std::collections::{BTreeMap, HashMap};

use anyhow::Context as _;
use foundation_contracts::complexes::Complex;
use foundation_publisher_silver::{
    duckdb::{params, Connection},
    duckdb_parquet_stage::rows_at,
};
use foundation_serving_files::{datasets::COMPLEX, write::Cut};
use lakehouse_infrastructure::{IcebergSnapshotManifestList, SnapshotPin};
use serde_json::{json, Map as JsonMap, Value as JsonValue};

use super::{
    complex_index::{is_part, parts_of},
    document_facts::{register_date, DocumentFacts},
    facts_of, required_row_string,
};
use crate::{
    complex_catalog_current::{current_rows, versions_contract},
    edition_tables::{self, Behind, Says, Table},
    gold_versions_commit::code_version,
};

/// The register's official name.
const SOURCE: &str = "산업단지 개요";

/// A complex is opened alone, and its document is some kilobytes.
const CUT: Cut = Cut {
    group: 0,
    rows_a_block: 16,
};

/// Gives the edition in service the complexes of `profiles` and `facts`, of which `notices` is the snapshot, unless it has
/// them of both; and says what they came to.
///
/// # Errors
/// The lakehouse or the work store refuses, or a complex lacks what each must have.
pub(super) async fn give(
    profiles: &IcebergSnapshotManifestList,
    notices: Option<&IcebergSnapshotManifestList>,
    facts: &HashMap<String, DocumentFacts>,
) -> anyhow::Result<JsonValue> {
    let heads: BTreeMap<String, i64> = [Some(profiles), notices]
        .into_iter()
        .flatten()
        .map(|read| (read.table_name.clone(), read.snapshot_id))
        .collect();
    let writer = edition_tables::writer().await?;
    let edition = writer.in_service().await?;
    let tables = vec![table(&edition, heads.keys().map(String::as_str).collect())];
    let behind = Behind::of(&writer, tables, &heads, &code_version()?).await?;
    if behind.is_empty() {
        return Ok(json!({}));
    }
    let told = {
        let rows = rows_at(
            versions_contract()?,
            SnapshotPin::head(profiles.snapshot_id),
        )?;
        let connection = Connection::open_in_memory()?;
        leave(&connection, &current_rows(&rows)?, facts)?;
        behind.spool(&connection, &std::env::temp_dir())?
    };
    told.put(&writer).await
}

/// The dataset, told of what [`leave`] leaves.
fn table<'a>(edition: &'a str, of: Vec<&'a str>) -> Table<'a> {
    Table {
        dataset: COMPLEX,
        edition,
        of,
        from: vec![(SOURCE, "SELECT max(month) FROM complexes".to_owned())],
        counts: Vec::new(),
        says: Says::Rows(
            CUT,
            "SELECT key, summary, document FROM complexes ORDER BY key".to_owned(),
        ),
    }
}

/// Leaves `complexes`: of each complex of `rows` its id as the `key`, the `month` its source is of, and its two answers.
fn leave(
    connection: &Connection,
    rows: &[JsonMap<String, JsonValue>],
    facts: &HashMap<String, DocumentFacts>,
) -> anyhow::Result<()> {
    let mut complexes = Vec::with_capacity(rows.len());
    for row in rows {
        let id = required_row_string(row, "complex_id")?;
        let month = register_date(row).map(|day| day[.."2090-01".len()].to_owned());
        let of = complex(row, facts_of(facts, row)).with_context(|| format!("complex {id}"))?;
        complexes.push((id, month, of));
    }
    complexes.sort_by(|(a, ..), (b, ..)| a.cmp(b));
    let mut parts = parts_of(complexes.iter().map(|(id, _, Complex { line, .. })| {
        let code = line.official_complex_code.as_str();
        (code, id.as_str(), line.hierarchy_level)
    }));
    connection.execute_batch(
        "CREATE TABLE complexes (key VARCHAR, month VARCHAR, summary VARCHAR, document VARCHAR);",
    )?;
    let mut told = connection.appender("complexes")?;
    for (id, month, mut of) in complexes {
        if !is_part(of.line.hierarchy_level) {
            let parts = parts.remove(&of.line.official_complex_code);
            of.line.part_complex_ids = parts.unwrap_or_default();
        }
        let (summary, document) = (
            serde_json::to_string(&of.line)?,
            serde_json::to_string(&of)?,
        );
        told.append_row(params![id, month, summary, document])?;
    }
    told.flush()?;
    Ok(())
}

/// A complex as its `row` of the register and its notices say.
fn complex(
    row: &JsonMap<String, JsonValue>,
    facts: Option<DocumentFacts>,
) -> anyhow::Result<Complex> {
    let mut complex: Complex = serde_json::from_value(JsonValue::Object(row.clone()))?;
    let facts = facts.map(|facts| serde_json::from_value(JsonValue::Object(facts.kinds)));
    complex.document_facts = facts.transpose().context("its notices")?;
    Ok(complex)
}

#[cfg(test)]
mod tests;
