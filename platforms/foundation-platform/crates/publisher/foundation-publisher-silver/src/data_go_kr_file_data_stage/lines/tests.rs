//! A JSON lines entry stages the rows its lane's retired stage built.
//!
//! `fixtures/industrial_complex_notice.jsonl` is a synthetic object (notice numbers `99…`, complex
//! codes `99…`, 2099 dates) with the cases the Spark job's own test held and the values a provider
//! may send: a line with no notice number or no readable time, a failed read, a result or file list
//! of the wrong kind, numbers with commas, blank and boolean fields, times to the nanosecond and with
//! offsets, files outside the store, a hash listed twice. `*.spark_reads.txt` and
//! `*.spark_attachments.txt` are what `industryland_or_kr.rows_of` built from it before the job was
//! removed, one row per line, its columns joined by `|`, sorted.
//!
//! `fixtures/industrial_land_sale_notice.jsonl` (notice ids `999…`, a fake host, 2099 dates) has one
//! line of each source and the cases a read may hold: files stored, already stored, withdrawn and
//! failed; a failed read; a time to the nanosecond; a size with a comma; and the same notice read
//! twice in one object with a hash both reads name.

use std::{collections::BTreeMap, io::Write as _};

use anyhow::Context;
use chrono::{DateTime, Utc};
use foundation_publisher_core::lakehouse_data_commit::{Cells, StagedFile, TableField, TableShape};
use lakehouse_domain::{industrial_complex_lakehouse_contracts, LakehouseTableContract};
use serde_json::{json, Value};

use super::{changed, changed_relation, stage_lines, RelationRows};
use crate::data_go_kr_file_data_stage::{planned_files, FileDataSource, FileEntry, PlannedFile};
use crate::duckdb_parquet_stage::{DuckDbParquetStage, PYTHON_VALUES_SQL};
use crate::silver_load_pass::PassRows;
use crate::silver_load_plan::PLAN_SCHEMA;

const NOTICE: &str = include_str!("../fixtures/industrial_complex_notice.jsonl");
const NOTICE_META: &str = include_str!("../fixtures/industrial_complex_notice.json");
const SPARK_READS: &str = include_str!("../fixtures/industrial_complex_notice.spark_reads.txt");
const SPARK_ATTACHMENTS: &str =
    include_str!("../fixtures/industrial_complex_notice.spark_attachments.txt");
const SALE: &str = include_str!("../fixtures/industrial_land_sale_notice.jsonl");

const NOTICE_JOB: &str = "industrial_complex_notice";
const NOTICE_DETAIL: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_INDUSTRIAL_COMPLEX_NOTICE_DETAIL.table_name;
const NOTICE_ATTACHMENT: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_INDUSTRIAL_COMPLEX_NOTICE_ATTACHMENT.table_name;
const SALE_JOB: &str = "industrial_land_sale_notice";
const SALE_ATTACHMENT: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_INDUSTRIAL_LAND_SALE_NOTICE_ATTACHMENT.table_name;
const SALE_KEY: &str = "bronze/source=industrylandorkr__industrial_land_sale_notice_detail/industrial-land-sale-notice-detail-000--sha256-0000000000000000000000000000000000000000000000000000000000000000.gz";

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
                })
            })
            .collect::<anyhow::Result<_>>()?,
    })
}

fn stage() -> anyhow::Result<(tempfile::TempDir, DuckDbParquetStage)> {
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(PYTHON_VALUES_SQL)?;
    Ok((directory, stage))
}

/// The one entry of `job` in the contracts compiled into the publisher.
fn entry(job: &str) -> anyhow::Result<FileEntry> {
    let source = FileDataSource::compiled_for(Some(job))?;
    let [file] = <[_; 1]>::try_from(source.files)
        .map_err(|files: Vec<_>| anyhow::anyhow!("{job}: {} entries", files.len()))?;
    Ok(file)
}

/// `lines` as the gzip object a plan fetched, collected by the run `collected_at`.
fn planned(
    directory: &std::path::Path,
    slug: &str,
    object_key: &str,
    lines: &str,
    collected_at: &str,
) -> anyhow::Result<PlannedFile> {
    let path = directory.join(format!("{slug}.gz"));
    let mut gzip = flate2::write::GzEncoder::new(
        std::fs::File::create(&path)?,
        flate2::Compression::default(),
    );
    gzip.write_all(lines.as_bytes())?;
    gzip.finish()?;
    Ok(PlannedFile {
        object_key: object_key.to_owned(),
        landing: String::new(),
        slug: slug.to_owned(),
        path,
        ledger: json!({"object_key": object_key, "collected_at": collected_at}),
    })
}

/// The ILIS fixture object, and the instant its rows were ingested at.
fn notice(directory: &std::path::Path) -> anyhow::Result<(PlannedFile, DateTime<Utc>)> {
    let meta: Value = serde_json::from_str(NOTICE_META)?;
    let key = meta["object_key"].as_str().context("object_key")?;
    let ingested_at = DateTime::from_timestamp(
        meta["ingested_at_epoch_seconds"]
            .as_i64()
            .context("ingested_at_epoch_seconds")?,
        0,
    )
    .context("an instant")?;
    Ok((
        planned(directory, NOTICE_JOB, key, NOTICE, "2099-01-02T03:04:05Z")?,
        ingested_at,
    ))
}

/// The rows of a staged file as the fixture writes them: each column as text, `NULL` for none,
/// a time as UTC to the microsecond.
fn file_lines(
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
    let mut found = rows(
        stage,
        &format!("SELECT concat_ws('|', {parts}) FROM read_parquet('{path}')"),
    )?;
    found.sort();
    Ok(found)
}

fn rows(stage: &DuckDbParquetStage, query: &str) -> anyhow::Result<Vec<String>> {
    Ok(stage
        .connection()
        .prepare(query)?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?)
}

/// The cells of the one column of a relation read from a text.
fn cells(column: &str, written: u64, unread: u64) -> BTreeMap<String, Cells> {
    BTreeMap::from([(column.to_owned(), Cells { written, unread })])
}

/// The one file a pass wrote.
fn only(files: Vec<StagedFile>) -> anyhow::Result<std::path::PathBuf> {
    let [file] = <[_; 1]>::try_from(files)
        .map_err(|files: Vec<_>| anyhow::anyhow!("{} files", files.len()))?;
    Ok(file.local_path)
}

#[test]
fn the_notice_entry_stages_the_rows_the_spark_job_built() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let file = entry(NOTICE_JOB)?;
    let (object, ingested_at) = notice(directory.path())?;
    let reads = PassRows::open(&stage, contract(NOTICE_DETAIL.as_str())?, None)?;
    let attachments = PassRows::open(&stage, contract(NOTICE_ATTACHMENT.as_str())?, None)?;
    assert_eq!(
        stage_lines(&stage, &file, &object, ingested_at)?,
        "20990102T030405Z"
    );
    let spark_reads = SPARK_READS.lines().collect::<Vec<_>>();
    let spark_attachments = SPARK_ATTACHMENTS.lines().collect::<Vec<_>>();
    // With no rows before, every row is new.
    assert_eq!(
        changed(
            &stage,
            "notice_reads",
            contract(NOTICE_DETAIL.as_str())?,
            reads.current()
        )?,
        RelationRows {
            rows: u64::try_from(spark_reads.len())?,
            appended: u64::try_from(spark_reads.len())?,
            cells: cells("notice_date", 6, 1),
        }
    );
    assert_eq!(
        changed(
            &stage,
            "notice_attachments",
            contract(NOTICE_ATTACHMENT.as_str())?,
            attachments.current()
        )?,
        RelationRows {
            rows: u64::try_from(spark_attachments.len())?,
            appended: u64::try_from(spark_attachments.len())?,
            cells: cells("provider_file_size", 4, 0),
        }
    );
    reads.add(&stage, &changed_relation("notice_reads"))?;
    attachments.add(&stage, &changed_relation("notice_attachments"))?;
    let written = only(reads.write(&stage, &shape(NOTICE_DETAIL.as_str())?, "reads")?)?;
    assert_eq!(
        file_lines(&stage, NOTICE_DETAIL.as_str(), &written)?,
        spark_reads
    );
    let written =
        only(attachments.write(&stage, &shape(NOTICE_ATTACHMENT.as_str())?, "attachments")?)?;
    assert_eq!(
        file_lines(&stage, NOTICE_ATTACHMENT.as_str(), &written)?,
        spark_attachments
    );
    Ok(())
}

/// A later object of a pass is compared with the rows an earlier one added, as a
/// commit per object would have shown them; the load's own columns are no change.
#[test]
fn an_object_after_another_in_one_pass_is_compared_with_its_rows() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let file = entry(NOTICE_JOB)?;
    let (first, ingested_at) = notice(directory.path())?;
    let later = PlannedFile {
        object_key: format!("{}-later", first.object_key),
        ..first.clone()
    };
    let pass = PassRows::open(&stage, contract(NOTICE_ATTACHMENT.as_str())?, None)?;
    stage_lines(&stage, &file, &first, ingested_at)?;
    let found = changed(
        &stage,
        "notice_attachments",
        contract(NOTICE_ATTACHMENT.as_str())?,
        pass.current(),
    )?;
    assert!(found.appended > 0);
    assert_eq!(
        pass.add(&stage, &changed_relation("notice_attachments"))?,
        found.appended
    );
    stage_lines(&stage, &file, &later, ingested_at)?;
    assert_eq!(
        changed(
            &stage,
            "notice_attachments",
            contract(NOTICE_ATTACHMENT.as_str())?,
            pass.current()
        )?
        .appended,
        0
    );
    Ok(())
}

#[test]
fn every_sale_source_s_line_stages_its_read_and_its_stored_files() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let file = entry(SALE_JOB)?;
    let object = planned(
        directory.path(),
        SALE_JOB,
        SALE_KEY,
        SALE,
        "2099-01-02T03:04:05Z",
    )?;
    let pass = PassRows::open(&stage, contract(SALE_ATTACHMENT.as_str())?, None)?;
    stage_lines(
        &stage,
        &file,
        &object,
        DateTime::from_timestamp(4_070_908_800, 0).context("an instant")?,
    )?;
    assert_eq!(
        changed(
            &stage,
            "sale_attachments",
            contract(SALE_ATTACHMENT.as_str())?,
            pass.current()
        )?,
        RelationRows {
            rows: 3,
            appended: 3,
            cells: cells("provider_file_size", 2, 0),
        }
    );
    assert_eq!(
        rows(
            &stage,
            "SELECT concat_ws('|', notice_source, notice_id, list_fingerprint, \
             strftime(make_timestamp(epoch_us(requested_at_utc)), '%Y-%m-%d %H:%M:%S.%f'), \
             coalesce(CAST(http_status AS VARCHAR), 'NULL'), read_outcome, \
             coalesce(CAST(file_count AS VARCHAR), 'NULL'), coalesce(CAST(files_stored AS VARCHAR), 'NULL'), \
             source_line_number, source_snapshot_id) FROM sale_reads ORDER BY source_line_number"
        )?,
        [
            "ilis|99901|f1|2099-01-02 03:04:05.123456|200|read|3|2|1|20990102T030405Z",
            "kicox|99902|f2|2099-01-02 03:05:00.000000|200|incomplete|2|1|2|20990102T030405Z",
            "lh|9999999999|f3|2099-01-02 03:06:00.000000|NULL|failed|NULL|NULL|3|20990102T030405Z",
            "ilis|99901|f1b|2099-01-02 04:00:00.000000|200|read|1|1|4|20990102T030405Z",
        ]
    );
    let (a, b, c) = ("a".repeat(64), "b".repeat(64), "c".repeat(64));
    assert_eq!(
        rows(
            &stage,
            "SELECT concat_ws('|', notice_source, notice_id, sha256, file_sequence, file_title, \
             provider_file_id, coalesce(CAST(provider_file_size AS VARCHAR), 'NULL'), media_format, size_bytes, \
             strftime(make_timestamp(epoch_us(fetched_at_utc)), '%Y-%m-%d %H:%M:%S'), source_line_number) \
             FROM sale_attachments_changed ORDER BY notice_source, notice_id, file_sequence"
        )?,
        [
            // The second read of the notice names the hash again: its row is the one kept.
            format!("ilis|99901|{a}|1|붙임01. 공고문(정정)|u1|1234|pdf|1234|2099-01-02 04:00:01|4"),
            // No fetch time: the read's.
            format!("ilis|99901|{b}|2|붙임02. 리플렛|u2|20|pdf|20|2099-01-02 03:04:05|1"),
            format!(
                "kicox|99902|{c}|1|01. 분양공고문.hwp [hwp, 1 KB]|99999/uuid-1|NULL|hwp|999|2099-01-02 03:05:01|2"
            ),
        ]
    );
    Ok(())
}

#[test]
fn a_line_the_sale_collector_does_not_write_is_refused() -> anyhow::Result<()> {
    let (directory, stage) = stage()?;
    let file = entry(SALE_JOB)?;
    for refused in [
        r#"{"notice_source":"ilis","list_fingerprint":"f","requested_at_utc":"2099-01-02T00:00:00Z"}"#,
        r#"{"notice_source":"ilis","notice_id":"1","list_fingerprint":"f","requested_at_utc":"2099-01-02T00:00:00Z","attachments":{"a":1}}"#,
        r#"{"notice_source":"ilis","notice_id":"1","list_fingerprint":"f","requested_at_utc":"2099-01-02T00:00:00Z","attachments":[1]}"#,
    ] {
        let object = planned(
            directory.path(),
            SALE_JOB,
            SALE_KEY,
            refused,
            "2099-01-02T03:04:05Z",
        )?;
        assert!(
            stage_lines(&stage, &file, &object, Utc::now()).is_err(),
            "{refused}"
        );
    }
    Ok(())
}

/// An entry reads every source it names, and a plan's object goes to the entry whose source it is;
/// the entry's own table, the read record, is one its SQL loads.
#[test]
fn a_plan_s_objects_go_to_the_entry_of_their_source() -> anyhow::Result<()> {
    let sale = entry(SALE_JOB)?;
    assert_eq!(
        sale.source_slugs()?,
        [
            "factoryongokr__industrial_land_sale_notice_detail",
            "industrylandorkr__industrial_land_sale_notice_detail",
            "kicoxorkr__industrial_land_sale_notice_detail",
            "datagokr__korea_land_housing_land_notice_detail",
        ]
    );
    assert_eq!(
        entry(NOTICE_JOB)?.source_slugs()?,
        ["industrylandorkr__industrial_complex_notice_detail"]
    );
    for job in [NOTICE_JOB, SALE_JOB] {
        let file = entry(job)?;
        assert!(file.json_lines()?);
        assert!(file
            .relations()?
            .iter()
            .all(|(_, table)| contract(table)
                .is_ok_and(|table| table.current_row_latest().is_some())));
    }
    let directory = tempfile::tempdir()?;
    let item = |slug: &str| json!({"object_key": format!("bronze/source={slug}/a.gz"), "landing": "a", "source_slug": slug, "local_path": "objects/a.gz", "collected_at": "2099-01-02T00:00:00Z"});
    let write = |objects: Value| -> anyhow::Result<()> {
        std::fs::write(
            directory.path().join("plan.json"),
            serde_json::to_vec(&json!({"schema_version": PLAN_SCHEMA, "objects": objects}))?,
        )?;
        Ok(())
    };
    let source = FileDataSource::compiled_for(Some(SALE_JOB))?;
    write(json!([item(
        "kicoxorkr__industrial_land_sale_notice_detail"
    )]))?;
    let found = planned_files(&[directory.path().to_path_buf()], &source)?;
    assert_eq!(
        found
            .iter()
            .map(|file| file.slug.as_str())
            .collect::<Vec<_>>(),
        [SALE_JOB]
    );
    write(json!([item(
        "industrylandorkr__industrial_complex_notice_detail"
    )]))?;
    assert!(planned_files(&[directory.path().to_path_buf()], &source).is_err());
    Ok(())
}
