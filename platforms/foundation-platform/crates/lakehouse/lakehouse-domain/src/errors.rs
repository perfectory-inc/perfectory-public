//! Lakehouse domain errors.

use thiserror::Error;

/// Error returned by Lakehouse domain and application operations.
#[derive(Debug, Error)]
pub enum LakehouseError {
    /// A Lakehouse contract failed validation.
    #[error("invalid lakehouse contract: {0}")]
    InvalidContract(String),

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
