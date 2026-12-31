//! A table copied between two stores held in memory.

use std::{collections::HashMap, sync::Arc};

use foundation_publisher_core::lakehouse_data_commit::LakehouseDataCommitter;
use iceberg::{
    memory::{MemoryCatalogBuilder, MEMORY_CATALOG_WAREHOUSE},
    CatalogBuilder, NamespaceIdent,
};

use super::*;
use crate::lakehouse_catalog_writes_check::{append, SMOKE};

/// The old place: a catalog with one table that holds no row yet.
async fn old_place() -> anyhow::Result<(Arc<dyn Catalog>, LakehouseDataCommitter)> {
    let warehouse = HashMap::from([(
        MEMORY_CATALOG_WAREHOUSE.to_owned(),
        "memory:///warehouse".to_owned(),
    )]);
    let catalog: Arc<dyn Catalog> = Arc::new(
        MemoryCatalogBuilder::default()
            .load("memory", warehouse)
            .await?,
    );
    catalog
        .create_namespace(&NamespaceIdent::new("silver".to_owned()), HashMap::new())
        .await?;
    let committer = LakehouseDataCommitter::new(Arc::clone(&catalog));
    committer.create_table_if_absent(&SMOKE).await?;
    Ok((catalog, committer))
}

#[tokio::test]
async fn a_copy_is_the_table_and_sends_only_what_the_new_place_lacks() -> anyhow::Result<()> {
    let (catalog, committer) = old_place().await?;
    let new = FileIO::new_with_memory();
    let staging = tempfile::tempdir()?;
    let table = SMOKE.table_name;
    let copy = || copy_table(catalog.as_ref(), &new, table.as_str());

    let empty = copy().await?;
    assert_eq!(
        (empty.files, empty.copied_files, empty.snapshot_id),
        (1, 1, None),
        "a table without a row is its metadata file"
    );

    append(&committer, staging.path(), table, "one", 0, None).await?;
    append(&committer, staging.path(), table, "two", 3, None).await?;
    let first = copy().await?;
    let old = catalog.load_table(&table_ident(table)?).await?;
    let held = files_of(&old).await?;
    for path in &held {
        assert_eq!(
            new.new_input(path)?.read().await?,
            old.file_io().new_input(path)?.read().await?,
            "{path}"
        );
    }
    assert_eq!(
        (first.files, first.rows, first.snapshot_id),
        (held.len(), Some(6), old.metadata().current_snapshot_id())
    );
    assert_eq!(
        first.refs["main"]["snapshot-id"],
        serde_json::json!(first.snapshot_id)
    );
    assert!(first.differs.is_empty(), "{:?}", first.differs);

    let again = copy().await?;
    assert_eq!((again.files, again.copied_files), (first.files, 0));

    append(&committer, staging.path(), table, "three", 6, None).await?;
    let old = catalog.load_table(&table_ident(table)?).await?;
    let written = files_of(&old).await?.difference(&held).count();
    let later = copy().await?;
    assert_eq!(usize::try_from(later.copied_files)?, written);
    assert_eq!(later.rows, Some(9));
    Ok(())
}

#[tokio::test]
async fn a_file_that_arrived_in_part_is_sent_again() -> anyhow::Result<()> {
    let (catalog, committer) = old_place().await?;
    let new = FileIO::new_with_memory();
    let staging = tempfile::tempdir()?;
    let table = SMOKE.table_name;
    append(&committer, staging.path(), table, "one", 0, None).await?;
    copy_table(catalog.as_ref(), &new, table.as_str()).await?;

    let old = catalog.load_table(&table_ident(table)?).await?;
    let list = old.metadata().current_snapshot().context("a snapshot")?;
    let cut = new.new_output(list.manifest_list())?;
    cut.write(b"cut".as_slice().into()).await?;
    let mended = copy_table(catalog.as_ref(), &new, table.as_str()).await?;
    assert_eq!(mended.copied_files, 1);
    assert_eq!(
        new.new_input(list.manifest_list())?.read().await?,
        old.file_io()
            .new_input(list.manifest_list())?
            .read()
            .await?
    );
    Ok(())
}

#[tokio::test]
async fn metadata_that_differ_say_in_what() -> anyhow::Result<()> {
    let (catalog, committer) = old_place().await?;
    let staging = tempfile::tempdir()?;
    let ident = table_ident(SMOKE.table_name)?;
    let before = catalog.load_table(&ident).await?;
    append(&committer, staging.path(), SMOKE.table_name, "one", 0, None).await?;
    let after = catalog.load_table(&ident).await?;
    assert!(differing(after.metadata(), after.metadata())?.is_empty());
    let named = differing(before.metadata(), after.metadata())?;
    assert!(
        named.contains("snapshots") && named.contains("refs") && !named.contains("schemas"),
        "{named:?}"
    );
    Ok(())
}
