//! What a source is to the engine.

use anyhow::ensure;
use async_trait::async_trait;

use crate::{bronze::Bronze, http::Http};

/// One thing to receive, by the provider's name of it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Task(pub String);

/// A source, or one dataset of it.
#[async_trait]
pub trait Source: Send + Sync {
    /// The tasks of this run, less what `held` was given before, in the order they land.
    async fn plan(&self, held: &Bronze<'_>, http: &Http) -> anyhow::Result<Vec<Task>>;

    /// Receives one task and lands it, unless it is what landed before. Bronze takes nothing without [`Whole`].
    /// One that fails as [`foundation_publisher_core::provider_outcome::Stopped`] ends its source's run: the next task would only meet it again.
    async fn fetch(&self, task: &Task, http: &Http, out: &mut Bronze<'_>) -> anyhow::Result<()>;
}

/// That what is landed was received to its end. A source that counts its rows makes it of the two counts, so a pass cut
/// short cannot land.
#[derive(Debug)]
pub struct Whole(());

impl Whole {
    /// One HTTP body: the client fails a body shorter than its announced length.
    #[must_use]
    pub const fn body() -> Self {
        Self(())
    }

    /// Every row the provider announced.
    ///
    /// # Errors
    /// The two counts differ.
    pub fn counted(received: u64, announced: u64) -> anyhow::Result<Self> {
        ensure!(
            received == announced,
            "received {received} rows of the {announced} the provider announces"
        );
        Ok(Self(()))
    }
}
