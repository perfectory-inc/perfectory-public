//! The staged rows are the rows the Spark job built (root ADR-0559 §3).
//!
//! `fixtures/object.jsonl` is a synthetic object (notice numbers `99…`, complex codes `99…`, 2099
//! dates) with the cases the job's own test held and the values a provider may send: a line with
//! no notice number or no readable time, a failed read, a result or file list of the wrong kind,
//! numbers with commas, blank and boolean fields, times to the nanosecond and with offsets, files
//! outside the store, a hash listed twice. `fixtures/spark_reads.txt` and
//! `fixtures/spark_attachments.txt` are what `industryland_or_kr.rows_of` built from it before the
//! job was removed, one row per line, its columns joined by `|`, sorted. The engine-equality
//! verdict the move was made on ran `rows.sql` and `changed.sql` over every object production
//! holds; this keeps the binary on the job's rows.

use std::io::Write as _;

use anyhow::Context;
use chrono::DateTime;
use foundation_publisher_core::lakehouse_data_commit::{TableField, TableShape};
use lakehouse_domain::{industrial_complex_lakehouse_contracts, LakehouseTableContract};
use serde_json::Value;

use super::{
    notice_source, planned_objects, stage_object, PlannedObject, ATTACHMENT_TABLE,
    CHANGED_ATTACHMENTS, DETAIL_TABLE, PLAN_SCHEMA, READS,
};
use crate::duckdb_parquet_stage::DuckDbParquetStage;
use crate::silver_load_pass::PassRows;

const OBJECT: &str = include_str!("fixtures/object.jsonl");
const META: &str = include_str!("fixtures/object.json");
const SPARK_READS: &str = include_str!("fixtures/spark_reads.txt");
const SPARK_ATTACHMENTS: &str = include_str!("fixtures/spark_attachments.txt");

fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("the {table} contract"))
}

fn shape(table: &str) -> anyhow::Result<TableShape> {
    Ok(TableShape {
        location: String::new(),
        fields: contract(table)?
            .columns
            .iter()
            .enumerate()
            .map(|(index, column)| {
                Ok(TableField {
                    id: i32::try_from(index + 1)?,
                    name: column.name.to_owned(),
                    required: column.required,
                    element_id: None,
                })
            })
            .collect::<anyhow::Result<_>>()?,
    })
}

/// The fixture object as a plan would have fetched it.
fn object(directory: &std::path::Path) -> anyhow::Result<PlannedObject> {
    let meta: Value = serde_json::from_str(META)?;
    let path = directory.join("object.gz");
    let mut gzip = flate2::write::GzEncoder::new(
        std::fs::File::create(&path)?,
        flate2::Compression::default(),
    );
    gzip.write_all(OBJECT.as_bytes())?;
    gzip.finish()?;
    Ok(PlannedObject {
        object_key: meta["object_key"]
            .as_str()
            .context("object_key")?
            .to_owned(),
        source_snapshot_id: meta["run"].as_str().context("run")?.to_owned(),
        path,
    })
}

/// The rows of a staged file as the fixture writes them: each column as text, `NULL` for none,
/// a time as UTC to the microsecond.
fn lines(
    stage: &DuckDbParquetStage,
    table: &str,
    file: &std::path::Path,
) -> anyhow::Result<Vec<String>> {
    let path = file.to_str().context("UTF-8")?.replace('\\', "/");
    let parts = contract(table)?
        .columns
        .iter()
        .map(|column| {
            if column.logical_type == "timestamp" {
                format!(
                    "coalesce(strftime(make_timestamp(epoch_us({})), '%Y-%m-%d %H:%M:%S.%f'), 'NULL')",
                    column.name
                )
            } else {
                format!("coalesce(CAST({} AS VARCHAR), 'NULL')", column.name)
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    let mut found = stage
        .connection()
        .prepare(&format!(
            "SELECT concat_ws('|', {parts}) FROM read_parquet('{path}')"
        ))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    found.sort();
    Ok(found)
}

fn ingested_at() -> anyhow::Result<chrono::DateTime<chrono::Utc>> {
    let meta: Value = serde_json::from_str(META)?;
    DateTime::from_timestamp(
        meta["ingested_at_epoch_seconds"]
            .as_i64()
            .context("ingested_at_epoch_seconds")?,
        0,
    )
    .context("an instant")
}

/// The one file a pass wrote.
fn only(
    files: Vec<foundation_publisher_core::lakehouse_data_commit::StagedFile>,
) -> anyhow::Result<std::path::PathBuf> {
    let [file] = <[_; 1]>::try_from(files)
        .map_err(|files: Vec<_>| anyhow::anyhow!("{} files", files.len()))?;
    Ok(file.local_path)
}

#[test]
fn the_staged_rows_are_the_rows_the_spark_job_built() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let object = object(root.path())?;
    let attachments_pass = PassRows::open(&stage, contract(ATTACHMENT_TABLE)?, None)?;
    let reads_pass = PassRows::open(&stage, contract(DETAIL_TABLE)?, None)?;
    let staged = stage_object(
        &stage,
        &notice_source()?,
        contract(ATTACHMENT_TABLE)?,
        &object,
        attachments_pass.current(),
        ingested_at()?,
    )?;
    let reads = SPARK_READS.lines().collect::<Vec<_>>();
    let attachments = SPARK_ATTACHMENTS.lines().collect::<Vec<_>>();
    assert_eq!(staged.reads, u64::try_from(reads.len())?);
    assert_eq!(staged.attachments, u64::try_from(attachments.len())?);
    // With no snapshot every attachment is new.
    assert_eq!(staged.changed_attachments, staged.attachments);
    reads_pass.add(&stage, READS)?;
    attachments_pass.add(&stage, CHANGED_ATTACHMENTS)?;
    let file = only(reads_pass.write(&stage, &shape(DETAIL_TABLE)?, "reads")?)?;
    assert_eq!(lines(&stage, DETAIL_TABLE, &file)?, reads);
    let file = only(attachments_pass.write(&stage, &shape(ATTACHMENT_TABLE)?, "attachments")?)?;
    assert_eq!(lines(&stage, ATTACHMENT_TABLE, &file)?, attachments);
    Ok(())
}

/// Root ADR-0631: a later object of a pass is compared with the rows an earlier one added, as a
/// commit per object would have shown them.
#[test]
fn an_object_after_another_in_one_pass_is_compared_with_its_rows() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let first = object(root.path())?;
    let later = PlannedObject {
        object_key: format!("{}-later", first.object_key),
        ..first.clone()
    };
    let pass = PassRows::open(&stage, contract(ATTACHMENT_TABLE)?, None)?;
    let stage_one = |object: &PlannedObject| {
        stage_object(
            &stage,
            &notice_source()?,
            contract(ATTACHMENT_TABLE)?,
            object,
            pass.current(),
            ingested_at()?,
        )
    };
    let staged = stage_one(&first)?;
    assert!(staged.changed_attachments > 0);
    assert_eq!(
        pass.add(&stage, CHANGED_ATTACHMENTS)?,
        staged.changed_attachments
    );
    assert_eq!(stage_one(&later)?.changed_attachments, 0);
    Ok(())
}

#[test]
fn a_plan_is_read_oldest_run_first_and_refuses_what_is_not_this_loads() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let source = notice_source()?;
    // Run-free keys (root ADR-0626 G5): the run is the ledger's collected_at the plan carries.
    let key = |run: &str, part: &str| {
        format!(
            "bronze/source={}/detail-{part}--sha256-{run:0<64}.gz",
            source.source_slug
        )
    };
    let collected = |run: &str| format!("{}-{}-{}T00:00:00Z", &run[..4], &run[4..6], &run[6..8]);
    let write = |objects: Value, schema: &str| -> anyhow::Result<()> {
        std::fs::write(
            root.path().join("plan.json"),
            serde_json::to_vec(&serde_json::json!({"schema_version": schema, "objects": objects}))?,
        )?;
        Ok(())
    };
    let entry = |run: &str, part: &str, slug: &str, local: &str| serde_json::json!({"object_key": key(run, part), "source_slug": slug, "local_path": local, "collected_at": collected(run)});
    write(
        serde_json::json!([
            entry("20990103", "000", &source.source_slug, "objects/b.gz"),
            entry("20990102", "001", &source.source_slug, "objects/a1.gz"),
            entry("20990102", "000", &source.source_slug, "objects/a0.gz"),
        ]),
        PLAN_SCHEMA,
    )?;
    let objects = planned_objects(root.path(), &source)?;
    assert_eq!(
        objects
            .iter()
            .map(|o| o.path.file_name())
            .collect::<Vec<_>>(),
        ["a0.gz", "a1.gz", "b.gz"].map(|name| Some(std::ffi::OsStr::new(name)))
    );
    assert_eq!(objects[0].source_snapshot_id, "20990102T000000Z");
    write(
        serde_json::json!([entry(
            "20990102",
            "000",
            "industrylandorkr__other",
            "objects/a.gz"
        )]),
        PLAN_SCHEMA,
    )?;
    assert!(planned_objects(root.path(), &source).is_err());
    write(
        serde_json::json!([entry("20990102", "000", &source.source_slug, "../a.gz")]),
        PLAN_SCHEMA,
    )?;
    assert!(planned_objects(root.path(), &source).is_err());
    let mut unstamped = entry("20990102", "000", &source.source_slug, "objects/a.gz");
    unstamped["collected_at"] = Value::Null;
    write(serde_json::json!([unstamped]), PLAN_SCHEMA)?;
    assert!(
        planned_objects(root.path(), &source).is_err(),
        "an entry without the ledger's collected_at is refused, never read from the key"
    );
    assert!(planned_objects(root.path(), &source).is_err());
    write(serde_json::json!([]), "another.v1")?;
    assert!(planned_objects(root.path(), &source).is_err());
    Ok(())
}
