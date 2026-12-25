use thiserror::Error;

#[derive(Debug, Error)]
/// Error returned while publishing or polling outbox events.
pub enum PublishError {
    /// Adapter-level publication failure.
    #[error("broadcaster error: {0}")]
    Broadcaster(String),
    /// Infrastructure failure such as DB, configuration, or object storage setup.
    #[error("infrastructure error: {0}")]
    Infrastructure(String),
    /// An object of the event was not stored.
    #[error(transparent)]
    Store(#[from] object_store::StoreError),
}
