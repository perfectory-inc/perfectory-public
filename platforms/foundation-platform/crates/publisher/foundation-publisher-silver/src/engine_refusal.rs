//! The `DuckDB` errors a retry with the same code and data meets again, and those a larger task passes.
//!
//! `DuckDB` names each error's kind before its message. An allow list: a kind not here, and an error that is not the
//! engine's, is retried as before, since a retry too many costs minutes and one too few leaves a table stale.

use std::io::ErrorKind;

use duckdb::Error;
use foundation_publisher_core::refusal::Short;

/// The kinds, as `DuckDB` writes them: a statement it cannot parse, and a value it cannot convert or hold.
///
/// Not here, though most are the code's: `Catalog Error` and `Binder Error`, since a table or a column the reconciler
/// has not made yet reads the same (2026-12-09), and `IO Error` and `HTTP Error`, the stores' own.
const KINDS: [&str; 4] = [
    "Parser Error:",
    "Conversion Error:",
    "Out of Range Error:",
    "Mismatch Type Error:",
];

/// The kind of a statement that needs more than the engine may take, of memory or, where it spills, of the disk.
const OUT_OF_MEMORY: &str = "Out of Memory Error:";

/// The setting its message names when the disk is what ran out (v2.0.1 `TemporaryFileManager`).
const SPILL_CEILING: &str = "max_temp_directory_size";

/// The words of a full disk (`ENOSPC`), which the engine repeats in its own `IO Error`.
const DISK_FULL: &str = "No space left on device";

/// Whether `error`, or any error it wraps, is one of [`KINDS`].
#[must_use]
pub fn is_one(error: &anyhow::Error) -> bool {
    messages(error).any(|message| KINDS.iter().any(|kind| message.starts_with(kind)))
}

/// What the task has too little of for the run that stopped with `error`, if that is why.
#[must_use]
pub fn short_of(error: &anyhow::Error) -> Option<Short> {
    let full = error.chain().any(|cause| {
        cause
            .downcast_ref::<std::io::Error>()
            .is_some_and(|cause| cause.kind() == ErrorKind::StorageFull)
    });
    if full || messages(error).any(|message| message.contains(DISK_FULL)) {
        return Some(Short::Disk);
    }
    let message = messages(error).find(|message| message.starts_with(OUT_OF_MEMORY))?;
    Some(if message.contains(SPILL_CEILING) {
        Short::Disk
    } else {
        Short::Memory
    })
}

/// What the engine said in `error` and in the errors it wraps.
fn messages(error: &anyhow::Error) -> impl Iterator<Item = &str> {
    error
        .chain()
        .filter_map(|cause| match cause.downcast_ref::<Error>() {
            Some(Error::DuckDBFailure(_, Some(message))) => Some(message.as_str()),
            _ => None,
        })
}

#[cfg(test)]
mod tests;
