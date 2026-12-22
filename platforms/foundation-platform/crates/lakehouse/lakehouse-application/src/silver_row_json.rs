//! A Silver row as its JSON line, and the checksum of that line without the checksum itself.

use chrono::{DateTime, SecondsFormat, Utc};
use foundation_shared_kernel::Sha256Hex;
use serde::{Serialize, Serializer};

/// The row's line. Its keys are sorted (a `serde_json` object is a `BTreeMap`), as the checksums of
/// the rows already loaded were taken.
///
/// # Errors
/// The row cannot be written as JSON.
pub fn row_to_jsonl(row: &impl Serialize) -> Result<String, String> {
    serde_json::to_value(row)
        .and_then(|value| serde_json::to_string(&value))
        .map_err(|error| error.to_string())
}

/// The lowercase SHA-256 of the row's line without `row_checksum_sha256`.
///
/// # Errors
/// The row cannot be written as JSON.
pub fn row_checksum(row: &impl Serialize) -> Result<String, String> {
    let mut value = serde_json::to_value(row).map_err(|error| error.to_string())?;
    if let Some(record) = value.as_object_mut() {
        record.remove("row_checksum_sha256");
    }
    let line = serde_json::to_string(&value).map_err(|error| error.to_string())?;
    Ok(Sha256Hex::of(line.as_bytes()).into())
}

/// An instant to the second, `2099-01-02T03:04:05Z`.
pub fn utc_seconds<S: Serializer>(value: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_rfc3339_opts(SecondsFormat::Secs, true))
}

/// An instant with its own precision and a numeric offset, `2099-01-02T03:04:05.678+00:00`.
pub fn utc_offset<S: Serializer>(value: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_rfc3339())
}
