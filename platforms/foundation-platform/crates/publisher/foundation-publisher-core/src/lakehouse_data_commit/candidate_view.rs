//! The committer's view of a run's candidates (lakehouse-infrastructure
//! `iceberg_rest_catalog/candidate.rs`): the run loads each table's candidate as iceberg-rust's `main`
//! once it has one, and every commit it makes to the table lands on the candidate's branch.

use std::sync::Arc;

use iceberg::table::Table;
use iceberg::{Catalog, TableCommit, TableIdent};
use lakehouse_infrastructure::iceberg_rest_catalog::{
    held_properties, IcebergRestCatalog, TableChange,
};

use super::{
    over_inner::catalog_over_inner,
    rebuild_view::{as_json, declared, landed_on_branch, table_name, with_branch_as_main},
};

/// A catalog that shows each table the run writes a candidate of (`IcebergRestCatalog::candidate_of`)
/// as its candidate, and commits to its branch.
#[derive(Debug)]
pub(super) struct CandidateView {
    inner: Arc<dyn Catalog>,
    rest: IcebergRestCatalog,
}

impl CandidateView {
    pub(super) const fn new(inner: Arc<dyn Catalog>, rest: IcebergRestCatalog) -> Self {
        Self { inner, rest }
    }

    /// The branch of `table`'s candidate, made or not.
    fn branch<'a>(&'a self, table: &Table) -> Option<&'a str> {
        self.rest
            .candidate_of(&table_name(table.identifier()), |branch| {
                table.metadata().snapshot_for_ref(branch).is_some()
            })
    }
}

catalog_over_inner!(CandidateView {
    async fn load_table(&self, table: &TableIdent) -> iceberg::Result<Table> {
        let table = self.inner.load_table(table).await?;
        let Some((branch, head)) = self.branch(&table).and_then(|branch| {
            let head = table.metadata().snapshot_for_ref(branch)?.snapshot_id();
            Some((branch, head))
        }) else {
            return Ok(table);
        };
        let held = held_properties(table.metadata().properties(), branch);
        with_branch_as_main(&table, head, |properties| {
            properties.extend(held.into_iter().map(|(name, value)| (name, value.into())));
        })
    }

    async fn update_table(&self, mut commit: TableCommit) -> iceberg::Result<Table> {
        let ident = commit.identifier().clone();
        if self.branch(&self.inner.load_table(&ident).await?).is_none() {
            return self.inner.update_table(commit).await;
        }
        let change = TableChange {
            table: declared(&ident)?,
            requirements: as_json(&commit.take_requirements())?,
            updates: as_json(&commit.take_updates())?,
        };
        landed_on_branch(self.rest.commit_to_candidate(change).await)?;
        self.load_table(&ident).await
    }
});

#[cfg(test)]
mod tests;
