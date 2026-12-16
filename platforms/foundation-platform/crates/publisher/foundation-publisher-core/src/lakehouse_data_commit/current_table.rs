//! A versioned table's current table follows each append (root ADR-0656, SSOT item 2).

use std::{path::PathBuf, sync::Arc};

use anyhow::Context;
use iceberg::transaction::{ApplyTransactionAction, Transaction};
use lakehouse_domain::LakehouseTableContract;

use super::{LakehouseDataCommitter, StagedFile};

/// The property of a current table that names the snapshot of its parent its rows stand at
/// (root ADR-0656): the commit that follows the parent sets it, and the next one reads it.
pub const CURRENT_OF_PROPERTY: &str = "foundation.current-of-snapshot";

/// What keeps a versioned table's current table (`<table>__current`, root ADR-0656, SSOT item 2) at
/// its parent's head. Called after every append to a table that keeps one: the core has no SQL
/// engine, so the binary registers one ([`register_current_rows`]) and every committer of the
/// process calls it, with no lane wiring it.
#[async_trait::async_trait]
pub trait CurrentRows: Send + Sync {
    /// Brings `current` to the rows `parent`'s rule picks at snapshot `head`.
    ///
    /// `appended` names the local files of the rows `head` added when the current table stands at
    /// `head`'s parent: only their keys are chosen again. `None` when it stands anywhere else (its
    /// first build, or a commit it missed): every key is.
    ///
    /// # Errors
    /// When the tables cannot be read or the current table cannot be written.
    async fn follow(
        &self,
        parent: &LakehouseTableContract,
        current: &LakehouseTableContract,
        head: i64,
        appended: Option<&[PathBuf]>,
    ) -> anyhow::Result<()>;
}

static CURRENT_ROWS: std::sync::OnceLock<Arc<dyn CurrentRows>> = std::sync::OnceLock::new();

/// The process's [`CurrentRows`], once registered.
pub(super) fn keeper() -> Option<&'static Arc<dyn CurrentRows>> {
    CURRENT_ROWS.get()
}

/// Registers the process's [`CurrentRows`]; a second registration is ignored (one per process).
pub fn register_current_rows(keeper: Arc<dyn CurrentRows>) {
    let _ = CURRENT_ROWS.set(keeper);
}

impl LakehouseDataCommitter {
    /// After an append of `files` to `contract`'s table made `head` on `after`: brings its current
    /// table along when it keeps one and the process registered a [`CurrentRows`].
    pub(super) async fn follow_append(
        &self,
        contract: &LakehouseTableContract,
        head: i64,
        after: Option<i64>,
        files: &[StagedFile],
    ) {
        let (Some(keeper), Some(current)) = (keeper(), contract.current_table()) else {
            return;
        };
        let appended: Vec<PathBuf> = files
            .iter()
            .map(|staged| staged.local_path.clone())
            .collect();
        // temporary (root ADR-0656 §shadow): while the current table is compared, a failure to
        // follow is reported and leaves it behind, and the next commit builds it again; the
        // versioned table's run does not fail for it. At the switch this is the run's error.
        if let Err(error) = self
            .follow(keeper.as_ref(), contract, current, head, after, &appended)
            .await
        {
            eprintln!(
                "WARNING {} committed, but {} did not follow: {error:#}",
                contract.table_name, current.table_name
            );
        }
    }

    /// Brings `current` to `parent`'s snapshot `head` ([`CurrentRows::follow`]): only the keys of
    /// `appended` when it stands at `head`'s parent (`after`), every key otherwise; then marks it
    /// with `head` ([`CURRENT_OF_PROPERTY`]). The reconciler makes the table from its contract.
    pub(super) async fn follow(
        &self,
        keeper: &dyn CurrentRows,
        parent: &LakehouseTableContract,
        current: &LakehouseTableContract,
        head: i64,
        after: Option<i64>,
        appended: &[PathBuf],
    ) -> anyhow::Result<()> {
        let name = current.table_name.as_str();
        let table = self.load(name).await?;
        let stands_at = table
            .metadata()
            .properties()
            .get(CURRENT_OF_PROPERTY)
            .and_then(|value| value.parse::<i64>().ok());
        let only = (stands_at.is_some() && stands_at == after).then_some(appended);
        keeper.follow(parent, current, head, only).await?;
        let table = self.load(name).await?;
        let transaction = Transaction::new(&table);
        transaction
            .update_table_properties()
            .set(CURRENT_OF_PROPERTY.to_owned(), head.to_string())
            .apply(transaction)?
            .commit(self.catalog.as_ref())
            .await
            .with_context(|| format!("failed to mark {name} with the snapshot it stands at"))?;
        Ok(())
    }
}
