//! `copy-lakehouse-tables`: the files of lakehouse tables to the bucket AWS Glue's catalog reads, for the tables' one
//! move there.
//!
//! The new bucket has the old one's name, so every file keeps its address and a table's metadata is right there as it is:
//! a catalog entry at the new place names the file the old catalog names now. A file the new place has whole is left, so
//! the copy is repeated beside the writers until the day, and what is left then are the files written since.
//!
//! It deletes nothing and changes no catalog. Its caller (`orchestration/foundation_dagster/table_move.py`) registers the
//! tables by the answers, and both go once the tables have moved.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Instant,
};

use anyhow::{ensure, Context};
use clap::Args;
use foundation_publisher_core::{
    lakehouse_catalog::{contract_table, table_ident, CatalogSettings},
    lakehouse_role,
};
use futures_util::{stream, StreamExt as _};
use iceberg::{io::FileIO, spec::TableMetadata, table::Table, Catalog};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::answers_file::{Answers, AnswersFile};

const TABLES_AT_ONCE: usize = 4;
/// Of each table.
const FILES_AT_ONCE: usize = 32;
/// The most of a file held in memory: one read of it, and one part of its upload.
const PART_BYTES: u64 = 16 * 1024 * 1024;

/// What the command is asked.
#[derive(Args, Clone, Debug, Eq, PartialEq)]
pub(crate) struct Asked {
    #[command(flatten)]
    pub(crate) answers: AnswersFile,
    /// The Region of the new bucket.
    #[arg(long)]
    pub(crate) region: String,
    /// The tables, each `<namespace>.<name>`, as the run's catalog names them.
    #[arg(required = true)]
    pub(crate) tables: Vec<String>,
}

/// One table at the new place, as its files there say.
#[derive(Debug, Serialize)]
struct Copied {
    table: String,
    metadata_location: String,
    location: String,
    /// The current schema, as Iceberg writes one.
    schema: Value,
    snapshot_id: Option<i64>,
    /// Its branches and tags.
    refs: Value,
    rows: Option<u64>,
    /// The parts of the metadata that are not what the old catalog says, by their names in Iceberg.
    differs: BTreeSet<String>,
    files: usize,
    bytes: u64,
    copied_files: u64,
    copied_bytes: u64,
    seconds: f64,
}

pub(crate) async fn run(asked: Asked) -> anyhow::Result<()> {
    let (catalog, _) = CatalogSettings::from_env()?.open(&[]).await?;
    let new = lakehouse_role::files(&asked.region).await;
    let (old, new) = (catalog.as_ref(), &new);
    let copies: Vec<_> = asked
        .tables
        .iter()
        .map(|table| async move { (table, copy_table(old, new, table).await) })
        .collect();
    let mut done = stream::iter(copies).buffer_unordered(TABLES_AT_ONCE);
    let mut answers = Answers::open(&asked.answers)?;
    let mut failed = Vec::new();
    while let Some((table, answer)) = done.next().await {
        match answer {
            Ok(answer) => answers.write(&answer)?,
            Err(error) => {
                eprintln!("{table} is not copied: {error:#}");
                failed.push(table.as_str());
            }
        }
    }
    answers.finish()?;
    ensure!(failed.is_empty(), "not copied: {}", failed.join(", "));
    Ok(())
}

/// Copies what `catalog`'s table `name` is made of to `new`, and reads it there.
async fn copy_table(catalog: &dyn Catalog, new: &FileIO, name: &str) -> anyhow::Result<Copied> {
    let started = Instant::now();
    let table = catalog
        .load_table(&table_ident(contract_table(name)?)?)
        .await?;
    let files = files_of(&table).await?;
    let copies: Vec<_> = files
        .iter()
        .map(|path| copy_file(table.file_io(), new, path))
        .collect();
    let mut done = stream::iter(copies).buffer_unordered(FILES_AT_ONCE);
    let (mut bytes, mut copied_files, mut copied_bytes) = (0, 0, 0);
    while let Some(file) = done.next().await {
        let (size, sent) = file?;
        bytes += size;
        if sent {
            copied_files += 1;
            copied_bytes += size;
        }
    }

    let metadata_location = table.metadata_location_result()?.to_owned();
    let there = TableMetadata::read_from(new, &metadata_location).await?;
    let rows = there.current_snapshot().and_then(|snapshot| {
        let summary = &snapshot.summary().additional_properties;
        summary.get("total-records")?.parse().ok()
    });
    Ok(Copied {
        table: name.to_owned(),
        location: there.location().to_owned(),
        schema: serde_json::to_value(there.current_schema())?,
        snapshot_id: there.current_snapshot_id(),
        refs: serde_json::to_value(&there)?["refs"].take(),
        rows,
        differs: differing(&there, table.metadata())?,
        metadata_location,
        files: files.len(),
        bytes,
        copied_files,
        copied_bytes,
        seconds: started.elapsed().as_secs_f64(),
    })
}

/// Every file the metadata of `table` leads to: what a reader of any snapshot it keeps opens.
async fn files_of(table: &Table) -> anyhow::Result<BTreeSet<String>> {
    let metadata = table.metadata();
    let mut files = BTreeSet::from([table.metadata_location_result()?.to_owned()]);
    let statistics = metadata.statistics_iter();
    files.extend(statistics.map(|file| file.statistics_path.clone()));
    let statistics = metadata.partition_statistics_iter();
    files.extend(statistics.map(|file| file.statistics_path.clone()));

    let reads: Vec<_> = metadata
        .snapshots()
        .map(|snapshot| async move {
            let list = table.manifest_list_reader(snapshot).load().await?;
            anyhow::Ok((snapshot.manifest_list().to_owned(), list))
        })
        .collect();
    let mut lists = stream::iter(reads).buffer_unordered(FILES_AT_ONCE);
    let mut manifests = BTreeMap::new();
    while let Some(list) = lists.next().await {
        let (path, list) = list?;
        files.insert(path);
        for manifest in list.consume_entries() {
            manifests.insert(manifest.manifest_path.clone(), manifest);
        }
    }
    files.extend(manifests.keys().cloned());

    let reads: Vec<_> = manifests
        .values()
        .map(|manifest| table.manifest_reader().read(manifest))
        .collect();
    let mut read = stream::iter(reads).buffer_unordered(FILES_AT_ONCE);
    while let Some(manifest) = read.next().await {
        let manifest = manifest?;
        let held = manifest.entries().iter().filter(|entry| entry.is_alive());
        files.extend(held.map(|entry| entry.file_path().to_owned()));
    }
    Ok(files)
}

/// Copies the file `path` unless `new` has it whole: its size, and whether it was sent.
async fn copy_file(old: &FileIO, new: &FileIO, path: &str) -> anyhow::Result<(u64, bool)> {
    let (from, to) = (old.new_input(path)?, new.new_input(path)?);
    let size = from
        .metadata()
        .await
        .with_context(|| format!("{path} at the old place"))?
        .size;
    if to.exists().await? && to.metadata().await?.size == size {
        return Ok((size, false));
    }
    let reader = from.reader().await?;
    let mut writer = new.new_output(path)?.writer().await?;
    let mut at = 0;
    while at < size {
        let end = size.min(at + PART_BYTES);
        writer.write(reader.read(at..end).await?).await?;
        at = end;
    }
    writer.close().await?;
    let arrived = to.metadata().await?.size;
    ensure!(
        arrived == size,
        "{path} arrived with {arrived} of its {size} bytes"
    );
    Ok((size, true))
}

/// The parts in which two metadata of a table differ, by their names in Iceberg.
fn differing(one: &TableMetadata, other: &TableMetadata) -> anyhow::Result<BTreeSet<String>> {
    if one == other {
        return Ok(BTreeSet::new());
    }
    let (one, other) = (parts(one)?, parts(other)?);
    Ok(one
        .keys()
        .chain(other.keys())
        .filter(|name| one.get(*name) != other.get(*name))
        .cloned()
        .collect())
}

/// The parts of `metadata`. A list among them is a set (its snapshots, its schemas): it is written in no order.
fn parts(metadata: &TableMetadata) -> anyhow::Result<Map<String, Value>> {
    let mut parts: Map<String, Value> = serde_json::from_value(serde_json::to_value(metadata)?)?;
    for part in parts.values_mut() {
        if let Value::Array(items) = part {
            items.sort_by_cached_key(ToString::to_string);
        }
    }
    Ok(parts)
}

#[cfg(test)]
mod tests;
