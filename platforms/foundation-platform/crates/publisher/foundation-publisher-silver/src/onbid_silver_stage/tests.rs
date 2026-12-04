//! The staged rows are the rows the Spark job built (root ADR-0559 §3).
//!
//! `fixtures/` holds synthetic objects (item numbers `99…`, PNUs under the synthetic 99999 code,
//! 2099 dates) with the cases the job's own tests held and the values a provider may send, and
//! `spark_<role>.txt`: what `data_go_kr_onbid.rows_of` / `photo_rows_of` built from them before the
//! job was removed, one row per line, its columns joined by `|`, sorted, with one correction: a
//! provider time is read as its fixed 12 or 14 digits (`onbid_kst`), not as the job's `strptime`
//! misread a 12-digit minute (09:30 as 09:03:00). The engine-equality verdict
//! the move was made on ran the same SQL over the production objects; this keeps the binary on the
//! job's rows. `fixtures/rows_<role>.sql` is the row SQL the verdict ran: the binary renders the same
//! text.

use std::io::Write as _;

use anyhow::Context;
use foundation_publisher_core::lakehouse_data_commit::{TableField, TableShape};
use lakehouse_domain::{
    industrial_complex_lakehouse_contract_by_table_name, LakehouseTableContract,
};

use super::{
    item_changes, planned_objects, read_object, write, OnbidSource, PlannedObject, Role,
    PLAN_SCHEMA, ROLES,
};
use crate::duckdb_parquet_stage::{contract_table, DuckDbParquetStage};
use crate::silver_load_pass::PassRows;

fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contract_by_table_name(table)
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

fn fixture(name: &str) -> anyhow::Result<String> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/onbid_silver_stage/fixtures")
        .join(name);
    std::fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))
}

const OBJECT_KEY: &str =
    "bronze/source=datagokr__synthetic/year=2099/month=01/day=02/onbid-20990102t030405z.gz";

fn object(directory: &std::path::Path, role: Role) -> anyhow::Result<PlannedObject> {
    let path = directory.join(format!("{}.gz", role.name()));
    let mut gzip = flate2::write::GzEncoder::new(
        std::fs::File::create(&path)?,
        flate2::Compression::default(),
    );
    gzip.write_all(fixture(&format!("{}.jsonl", role.name()))?.as_bytes())?;
    gzip.finish()?;
    Ok(PlannedObject {
        object_key: OBJECT_KEY.to_owned(),
        role,
        source_snapshot_id: "20990102T030405Z".to_owned(),
        path,
    })
}

/// The rows of a staged file as the fixture writes them: each column as text, `NULL` for none, a
/// time as UTC to the microsecond.
fn lines(
    stage: &DuckDbParquetStage,
    table: &str,
    file: &std::path::Path,
) -> anyhow::Result<Vec<String>> {
    let path = file.to_str().context("UTF-8")?.replace('\\', "/");
    let parts = contract(table)?
        .columns
        .iter()
        .filter(|column| column.name != "ingested_at_utc")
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

/// The SQL text with its runs of whitespace as one space: the binary's rendering and the verdict's
/// are the same statements, not the same line breaks.
fn squashed(sql: &str) -> String {
    sql.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[test]
fn the_rendered_row_sql_is_the_fixture() -> anyhow::Result<()> {
    let source = OnbidSource::compiled()?;
    for role in ROLES {
        assert_eq!(
            squashed(&source.rows_sql(role, contract(role.table())?)?),
            squashed(&fixture(&format!("rows_{}.sql", role.name()))?),
            "{}",
            role.name()
        );
    }
    Ok(())
}

#[test]
fn a_plan_names_its_table_and_each_object_once() -> anyhow::Result<()> {
    let source = OnbidSource::compiled()?;
    let directory = tempfile::tempdir()?;
    let plan = directory.path().join("onbid_item_bid_result");
    std::fs::create_dir_all(&plan)?;
    let slug = source.source_slug(Role::ItemBidResult)?;
    let entry = serde_json::json!({"object_key": OBJECT_KEY, "source_slug": slug, "local_path": "objects/a.gz",
                                   "collected_at": "2099-01-02T03:04:05.9Z"});
    std::fs::write(
        plan.join("plan.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_version": PLAN_SCHEMA, "table": "silver.onbid_item_bid_result", "objects": [entry],
        }))?,
    )?;
    let objects = planned_objects(std::slice::from_ref(&plan), &source)?;
    assert_eq!(objects.len(), 1);
    assert_eq!(objects[0].role, Role::ItemBidResult);
    // The run is the ledger's collected_at the plan carries, never a part of the key (ADR-0626 G5).
    assert_eq!(objects[0].source_snapshot_id, "20990102T030405Z");
    assert!(planned_objects(&[plan.clone(), plan.clone()], &source).is_err());
    std::fs::write(
        plan.join("plan.json"),
        serde_json::to_vec(&serde_json::json!({
            "schema_version": PLAN_SCHEMA, "table": "silver.onbid_announcement", "objects": [entry],
        }))?,
    )?;
    assert!(
        planned_objects(&[plan], &source).is_err(),
        "a bid result object does not load into the announcements"
    );
    Ok(())
}

/// 2026-11-17: the provider answered an announcement detail request with a 200 whose body was its
/// "503 - Service Unavailable" HTML page, and the object stopped every hourly load. Such a line is
/// a request with no answer: counted, no rows, and the lines beside it are read.
#[test]
fn a_200_whose_body_is_not_json_is_counted_and_read_as_no_answer() -> anyhow::Result<()> {
    let source = OnbidSource::compiled()?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(&source.values_sql()?)?;
    let ingested_at = chrono::DateTime::from_timestamp(4_070_000_000, 0).context("an instant")?;
    let role = Role::AnnouncementDetail;
    let answered = fixture("announcement_detail.jsonl")?;
    let expected = read_object(
        &stage,
        &source,
        contract(role.table())?,
        &object(directory.path(), role)?,
        ingested_at,
    )?;
    assert_eq!(expected.unreadable_answers, 0);

    let page = serde_json::json!({
        "request": {"pbancMngNo": "209901-99999-00"},
        "http_status": 200,
        "body": "<HTML><HEAD><TITLE>503 - Service Unavailable</TITLE></HEAD></HTML>",
    });
    let missing =
        serde_json::json!({"request": {"pbancMngNo": "209901-99999-01"}, "http_status": 200});
    let path = directory.path().join("with-a-page.gz");
    let mut gzip = flate2::write::GzEncoder::new(
        std::fs::File::create(&path)?,
        flate2::Compression::default(),
    );
    writeln!(gzip, "{page}")?;
    writeln!(gzip, "{}", answered.trim_end())?;
    writeln!(gzip, "{missing}")?;
    gzip.finish()?;
    let read = read_object(
        &stage,
        &source,
        contract(role.table())?,
        &PlannedObject {
            object_key: OBJECT_KEY.to_owned(),
            role,
            source_snapshot_id: "20990102T030405Z".to_owned(),
            path,
        },
        ingested_at,
    )?;
    assert_eq!(
        (read.unreadable_answers, read.rows),
        (2, expected.rows),
        "the page and the missing body are counted; the answered lines give their rows"
    );
    Ok(())
}

/// One role's fixture object staged, against the rows the Spark job built from it. A test per role:
/// the eight together ran past the 60 s limit on CI (run 44440260869), where the bundled `DuckDB`
/// is built unoptimized and plans each role's SQL in seconds.
fn the_staged_rows_are_the_rows_the_spark_job_built(role: Role) -> anyhow::Result<()> {
    let source = OnbidSource::compiled()?;
    let directory = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(directory.path())?;
    stage.connection().execute_batch(&source.values_sql()?)?;
    let ingested_at = chrono::DateTime::from_timestamp(4_070_000_000, 0).context("an instant")?;
    let table = role.table();
    let read = read_object(
        &stage,
        &source,
        contract(table)?,
        &object(directory.path(), role)?,
        ingested_at,
    )?;
    let expected = fixture(&format!("spark_{}.txt", role.name()))?;
    let expected = expected.lines().map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(read.rows, u64::try_from(expected.len())?, "{}", role.name());
    if expected.is_empty() {
        return Ok(());
    }
    let file =
        write(&stage, &shape(table)?, table, "onbid_rows", OBJECT_KEY)?.context("rows to stage")?;
    assert_eq!(
        lines(&stage, table, &file.local_path)?,
        expected,
        "{}",
        role.name()
    );
    Ok(())
}

#[test]
fn the_staged_item_list_rows_are_the_rows_the_spark_job_built() -> anyhow::Result<()> {
    the_staged_rows_are_the_rows_the_spark_job_built(Role::ItemList)
}

#[test]
fn the_staged_item_bid_result_rows_are_the_rows_the_spark_job_built() -> anyhow::Result<()> {
    the_staged_rows_are_the_rows_the_spark_job_built(Role::ItemBidResult)
}

#[test]
fn the_staged_item_photo_rows_are_the_rows_the_spark_job_built() -> anyhow::Result<()> {
    the_staged_rows_are_the_rows_the_spark_job_built(Role::ItemPhoto)
}

#[test]
fn the_staged_item_detail_rows_are_the_rows_the_spark_job_built() -> anyhow::Result<()> {
    the_staged_rows_are_the_rows_the_spark_job_built(Role::ItemDetail)
}

#[test]
fn the_staged_item_bid_info_rows_are_the_rows_the_spark_job_built() -> anyhow::Result<()> {
    the_staged_rows_are_the_rows_the_spark_job_built(Role::ItemBidInfo)
}

#[test]
fn the_staged_announcement_rows_are_the_rows_the_spark_job_built() -> anyhow::Result<()> {
    the_staged_rows_are_the_rows_the_spark_job_built(Role::Announcement)
}

#[test]
fn the_staged_announcement_bid_result_rows_are_the_rows_the_spark_job_built() -> anyhow::Result<()>
{
    the_staged_rows_are_the_rows_the_spark_job_built(Role::AnnouncementBidResult)
}

#[test]
fn the_staged_announcement_detail_rows_are_the_rows_the_spark_job_built() -> anyhow::Result<()> {
    the_staged_rows_are_the_rows_the_spark_job_built(Role::AnnouncementDetail)
}

#[test]
fn the_roles_are_the_tables_the_source_contract_lists() -> anyhow::Result<()> {
    let contract: serde_json::Value = serde_json::from_str(super::SOURCE_CONTRACT)?;
    let listed = contract["silver_load"]["tables"]
        .as_object()
        .context("silver_load.tables")?
        .iter()
        .filter(|(table, _)| !table.starts_with('$'))
        .map(|(table, endpoint)| {
            (
                table.clone(),
                endpoint.as_str().unwrap_or_default().to_owned(),
            )
        })
        .collect::<std::collections::BTreeMap<_, _>>();
    let roles = ROLES
        .iter()
        .map(|role| (role.table().to_owned(), role.endpoint().to_owned()))
        .collect::<std::collections::BTreeMap<_, _>>();
    assert_eq!(listed, roles);
    Ok(())
}

/// Item list rows, (item, snapshot) each, round 1 of each item, every other column NULL but the price.
fn items(rows: &[(&str, &str)]) -> String {
    rows.iter()
        .map(|(item, snapshot)| {
            format!(
                "SELECT '{item}' AS cltr_mng_no, 1::BIGINT AS pbct_cdtn_no, \
                 'synthetic' AS item_name, '{snapshot}' AS source_snapshot_id, \
                 'object-{snapshot}' AS source_record_id, 1::INTEGER AS source_line_number"
            )
        })
        .collect::<Vec<_>>()
        .join(" UNION ALL ")
}

/// The items of `onbid_changes`, with whether each row is a removal marker.
fn changed_items(stage: &DuckDbParquetStage) -> anyhow::Result<Vec<(String, bool)>> {
    let mut statement = stage
        .connection()
        .prepare("SELECT cltr_mng_no, row_state IS NOT NULL FROM onbid_changes ORDER BY 1, 2")?;
    let found = statement
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(found)
}

/// Root ADR-0631: one complete item list no longer holds item 99001, the next list of the same pass
/// holds it again. Against the head and the rows the first list added, the second appends 99001
/// again; against the head alone it would read as unchanged and stay marked removed.
#[test]
fn a_re_listed_item_after_a_removal_in_one_pass_is_appended() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let item = contract(Role::ItemList.table())?;
    contract_table(
        stage.connection(),
        item,
        "head_fixture",
        &items(&[("99001", "20990101T000000Z")]),
    )?;
    let pass = PassRows::open(&stage, item, Some("head_fixture"))?;
    let object = |snapshot: &str| PlannedObject {
        object_key: format!("object-{snapshot}"),
        role: Role::ItemList,
        source_snapshot_id: snapshot.to_owned(),
        path: std::path::PathBuf::new(),
    };
    let at = chrono::DateTime::from_timestamp(4_070_000_000, 0).context("an instant")?;

    let first = "20990102T000000Z";
    contract_table(
        stage.connection(),
        item,
        "onbid_staged",
        &items(&[("99002", first)]),
    )?;
    let changes = item_changes(&stage, item, pass.current(), &object(first), true, at)?;
    assert_eq!(changes.removed, 1);
    assert_eq!(
        changed_items(&stage)?,
        [("99001".to_owned(), true), ("99002".to_owned(), false)]
    );
    pass.add(&stage, "onbid_changes")?;

    let second = "20990103T000000Z";
    contract_table(
        stage.connection(),
        item,
        "onbid_staged",
        &items(&[("99001", second), ("99002", second)]),
    )?;
    let changes = item_changes(&stage, item, pass.current(), &object(second), true, at)?;
    assert_eq!(changes.removed, 0);
    assert_eq!(
        changed_items(&stage)?,
        [("99001".to_owned(), false)],
        "99001 comes back; 99002 is as the first list left it"
    );

    item_changes(&stage, item, "head_fixture", &object(second), true, at)?;
    assert_eq!(
        changed_items(&stage)?,
        [("99002".to_owned(), false)],
        "against the head alone the re-listing is lost"
    );
    Ok(())
}

/// A lane of one source plans into its work directory itself, a lane of several into a directory per table; both
/// are read (incident: B3's real-transaction lane read none of its six planned objects, 2026-12-04).
#[test]
fn a_plan_in_the_work_directory_itself_is_read_and_plans_per_table_too() -> anyhow::Result<()> {
    let one = tempfile::tempdir()?;
    std::fs::write(one.path().join("plan.json"), "{}")?;
    assert_eq!(super::plan_dirs(one.path())?, [one.path().to_path_buf()]);
    let several = tempfile::tempdir()?;
    for table in ["silver.b", "silver.a"] {
        std::fs::create_dir_all(several.path().join(table))?;
        std::fs::write(several.path().join(table).join("plan.json"), "{}")?;
    }
    std::fs::create_dir_all(several.path().join("not-a-plan"))?;
    assert_eq!(
        super::plan_dirs(several.path())?,
        [
            several.path().join("silver.a"),
            several.path().join("silver.b")
        ]
    );
    Ok(())
}
