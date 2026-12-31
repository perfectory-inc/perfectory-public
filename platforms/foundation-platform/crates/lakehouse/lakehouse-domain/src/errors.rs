//! Lakehouse domain errors.

use thiserror::Error;

/// Error returned by Lakehouse domain and application operations.
#[derive(Debug, Error)]
pub enum LakehouseError {
    /// A Lakehouse contract failed validation.
    #[error("invalid lakehouse contract: {0}")]
    InvalidContract(String),

    /// The active Gold version differed from the caller expectation.
    #[error(
        "industrial-complex gold pointer version mismatch (expected_current_version={expected:?}, current={current:?})"
    )]
    IndustrialComplexGoldPointerVersionConflict {
        /// Active version expected by the caller.
        expected: Option<String>,
        /// Active version currently stored.
        current: Option<String>,
    },

    /// The canonical industrial complex required by a Lakehouse operation was not found.
    #[error("industrial complex not found (id={0})")]
    IndustrialComplexNotFound(String),

    /// A Lakehouse publication attempted to reuse an existing object key.
    #[error("file asset object key already exists ({0})")]
    ObjectKeyConflict(String),

    /// Persistence failed behind the Lakehouse boundary.
    #[error("lakehouse persistence error: {0}")]
    Persistence(String),

    /// An upstream adapter failed.
    #[error("lakehouse upstream error: {0}")]
    Upstream(String),

    /// A declared rebuild's audit refused its branch, which it does again until the branch or `main` changes.
    #[error("{0}")]
    RebuildRefused(String),

    /// A declared rebuild of an input table is not published: `main` still holds the rows it replaces.
    #[error(
        "{table} is being rebuilt on branch {branch}: its own lane loads and publishes that first"
    )]
    InputRebuilding {
        /// The table.
        table: String,
        /// The rebuild's branch.
        branch: String,
    },
}
