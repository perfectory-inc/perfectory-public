use thiserror::Error;

/// Why an object was not stored or read.
#[derive(Debug, Error)]
pub enum StoreError {
    /// The provider refused, or could not be reached.
    #[error("object storage error: {0}")]
    Provider(String),
    /// The settings, the request or the local side.
    #[error("infrastructure error: {0}")]
    Infrastructure(String),
    /// A create-only write found the key taken (R2's 412 under `If-None-Match: *`, or an existing file), so that the
    /// caller compares what is there instead of failing.
    #[error("object already exists: {key}")]
    ObjectAlreadyExists {
        /// The key that already existed.
        key: String,
    },
}
