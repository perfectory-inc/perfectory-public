//! A Silver row as its JSON line.

use chrono::{DateTime, SecondsFormat, Utc};
use serde::{Serialize, Serializer};

/// The row's line. Its keys are sorted (a `serde_json` object is a `BTreeMap`).
///
/// # Errors
/// The row cannot be written as JSON.
pub fn row_to_jsonl(row: &impl Serialize) -> Result<String, String> {
    serde_json::to_value(row)
        .and_then(|value| serde_json::to_string(&value))
        .map_err(|error| error.to_string())
}

/// An instant to the second, `2099-01-02T03:04:05Z`.
pub fn utc_seconds<S: Serializer>(value: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_rfc3339_opts(SecondsFormat::Secs, true))
}

/// An instant with its own precision and a numeric offset, `2099-01-02T03:04:05.678+00:00`.
pub fn utc_offset<S: Serializer>(value: &DateTime<Utc>, serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&value.to_rfc3339())
}
