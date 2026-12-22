//! The `DuckDB` errors a retry with the same code and data meets again.
//!
//! `DuckDB` names each error's kind before its message. An allow list: a kind not here, and an error that is not the
//! engine's, is retried as before, since a retry too many costs minutes and one too few leaves a table stale.

use duckdb::Error;

/// The kinds, as `DuckDB` writes them: a statement it cannot parse, a value it cannot convert or hold, and a statement
/// that needs more memory than the task has.
///
/// Not here, though most are the code's: `Catalog Error` and `Binder Error`, since a table or a column the reconciler
/// has not made yet reads the same (2026-12-09), and `IO Error` and `HTTP Error`, the stores' own.
const KINDS: [&str; 5] = [
    "Parser Error:",
    "Conversion Error:",
    "Out of Range Error:",
    "Mismatch Type Error:",
    "Out of Memory Error:",
];

/// Whether `error`, or any error it wraps, is one of [`KINDS`].
#[must_use]
pub fn is_one(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        matches!(cause.downcast_ref::<Error>(), Some(Error::DuckDBFailure(_, Some(message)))
            if KINDS.iter().any(|kind| message.starts_with(kind)))
    })
}

#[cfg(test)]
mod tests;
