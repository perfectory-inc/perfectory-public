//! What every Silver plan needs beside its own rows: the counts its contract asks for, and the text
//! forms its rows are written in.

use std::{collections::BTreeMap, fmt::Write as _};

use chrono::{DateTime, SecondsFormat, Utc};
use lakehouse_domain::LakehouseTableContract;
use serde_json::Value as JsonValue;

/// A zero for each count the contract's required columns are judged by.
pub fn required_quality_metrics(contract: &LakehouseTableContract) -> BTreeMap<String, u64> {
    let mut metrics = BTreeMap::from([("row_count".to_owned(), 0)]);
    for column in contract.columns.iter().filter(|column| column.required) {
        metrics.insert(format!("{}__null_count", column.name), 0);
        if column.logical_type == "string" {
            metrics.insert(format!("{}__empty_count", column.name), 0);
        }
    }
    metrics
}

/// Counts an empty value of a required text column.
pub fn record_required_string_quality(
    name: &'static str,
    value: &str,
    quality_metrics: &mut BTreeMap<String, u64>,
) {
    if value.is_empty() {
        increment_metric(quality_metrics, &format!("{name}__empty_count"));
    }
}

/// Adds one to a count.
pub fn increment_metric(metrics: &mut BTreeMap<String, u64>, name: &str) {
    *metrics.entry(name.to_owned()).or_insert(0) += 1;
}

/// The contract's columns, in order.
pub fn column_names(contract: &LakehouseTableContract) -> Vec<String> {
    contract
        .columns
        .iter()
        .map(|column| column.name.to_owned())
        .collect()
}

/// Checks that an id or key the rows will carry is text without surrounding whitespace.
///
/// # Errors
/// The value is empty or padded.
pub fn validate_lineage_part(label: &'static str, value: &str) -> Result<(), String> {
    if value.trim() == value && !value.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{label} must be non-empty text without surrounding whitespace"
    ))
}

/// An instant to the second, `2099-01-02T03:04:05Z`.
pub fn timestamp_json(value: DateTime<Utc>) -> String {
    value.to_rfc3339_opts(SecondsFormat::Secs, true)
}

/// One line of JSON per record, each ended by a newline.
pub fn json_lines(records: &[JsonValue]) -> String {
    records.iter().fold(String::new(), |mut lines, record| {
        let _ = writeln!(&mut lines, "{record}");
        lines
    })
}

/// The text, or JSON null.
pub fn optional_string_json(value: Option<&String>) -> JsonValue {
    value.map_or(JsonValue::Null, |value| JsonValue::String(value.clone()))
}

/// Bytes as lowercase hexadecimal text.
pub fn hex_lower(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(bytes.len() * 2), |mut hex, byte| {
            let _ = write!(&mut hex, "{byte:02x}");
            hex
        })
}
