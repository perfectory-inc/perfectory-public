//! AWS Glue's tables, opened by the metadata file its catalog names.
//!
//! Glue answers with metadata it rebuilds from its own entry of a table, not with the file's: a table registered without
//! its columns comes with no `schemas`, and a nested field without its id (duckdb-iceberg #1359).
//! iceberg-catalog-rest takes that answer for the table's metadata. Every commit writes the file, so only its address is
//! taken from an answer, to a load and to a commit alike.

use std::sync::Arc;

use iceberg::{
    io::FileIO, spec::TableMetadata, table::Table, Catalog, Error, ErrorKind, TableCommit,
    TableIdent,
};
use lakehouse_infrastructure::iceberg_rest_catalog::{IcebergRestCatalog, TableChange};

use super::{
    over_inner::catalog_over_inner,
    rebuild_view::{as_json, declared, landed, table_name},
};

/// iceberg-catalog-rest's catalog at AWS Glue, its tables read from their own metadata files.
#[derive(Debug)]
pub(crate) struct GlueTables {
    inner: Arc<dyn Catalog>,
    /// The client that asks where a table's metadata file is, and commits to the table.
    rest: IcebergRestCatalog,
    files: FileIO,
}

impl GlueTables {
    pub(crate) const fn new(
        inner: Arc<dyn Catalog>,
        rest: IcebergRestCatalog,
        files: FileIO,
    ) -> Self {
        Self { inner, rest, files }
    }

    async fn at(&self, table: &TableIdent, metadata_file: String) -> iceberg::Result<Table> {
        Table::builder()
            .identifier(table.clone())
            .metadata(TableMetadata::read_from(&self.files, &metadata_file).await?)
            .metadata_location(metadata_file)
            .file_io(self.files.clone())
            .runtime(iceberg::Runtime::try_current()?)
            .build()
    }
}

catalog_over_inner!(GlueTables {
    async fn load_table(&self, table: &TableIdent) -> iceberg::Result<Table> {
        let metadata_file = self
            .rest
            .load_metadata_location(&table_name(table))
            .await
            .map_err(|error| Error::new(ErrorKind::Unexpected, error.to_string()))?
            .ok_or_else(|| {
                Error::new(ErrorKind::TableNotFound, format!("the catalog holds no table {table}"))
            })?;
        self.at(table, metadata_file).await
    }

    async fn update_table(&self, mut commit: TableCommit) -> iceberg::Result<Table> {
        let table = commit.identifier().clone();
        let change = TableChange {
            table: declared(&table)?,
            requirements: as_json(&commit.take_requirements())?,
            updates: as_json(&commit.take_updates())?,
        };
        let metadata_file = landed(self.rest.commit_change(&change).await)?;
        self.at(&table, metadata_file).await
    }
});

#[cfg(test)]
mod tests;
