//! A pass compares with its head and the rows added before, and commits them as files in sort order.

use anyhow::Context;
use foundation_publisher_core::lakehouse_data_commit::{TableField, TableShape};
use lakehouse_domain::{
    industrial_complex_lakehouse_contracts, LakehouseColumn, LakehouseTableContract,
};

use super::PassRows;
use crate::duckdb_parquet_stage::{contract_table, sql_path, DuckDbParquetStage};

const TABLE: lakehouse_domain::TableName =
    lakehouse_domain::SILVER_INDUSTRIAL_COMPLEX_NOTICE_ATTACHMENT.table_name;

fn contract(table: &str) -> anyhow::Result<&'static LakehouseTableContract> {
    industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.table_name == table)
        .with_context(|| format!("the {table} contract"))
}

fn shape(contract: &LakehouseTableContract) -> anyhow::Result<TableShape> {
    Ok(TableShape {
        location: String::new(),
        fields: contract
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

fn count(stage: &DuckDbParquetStage, relation: &str) -> anyhow::Result<i64> {
    Ok(stage
        .connection()
        .query_row(&format!("SELECT count(*) FROM {relation}"), [], |row| {
            row.get(0)
        })?)
}

/// Rows of the attachment table for (notice, file) pairs, every other column of the table NULL.
fn attachments(pairs: &[(i64, i32)]) -> String {
    pairs
        .iter()
        .map(|(notice, file)| {
            format!(
                "SELECT {notice}::BIGINT AS notice_sequence, 'h{notice}-{file}' AS sha256, \
                 {file} AS file_sequence"
            )
        })
        .collect::<Vec<_>>()
        .join(" UNION ALL ")
}

/// An object's staged relation `name`: the table's columns and one more, as a lane's stage holds it.
fn object_rows(
    stage: &DuckDbParquetStage,
    contract: &LakehouseTableContract,
    name: &str,
    pairs: &[(i64, i32)],
) -> anyhow::Result<()> {
    contract_table(stage.connection(), contract, name, &attachments(pairs))?;
    stage.connection().execute_batch(&format!(
        "ALTER TABLE {name} ADD COLUMN extra VARCHAR DEFAULT 'not a column'"
    ))?;
    Ok(())
}

#[test]
fn an_object_is_compared_with_the_head_and_the_rows_the_objects_before_it_added(
) -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let contract = contract(TABLE.as_str())?;
    contract_table(
        stage.connection(),
        contract,
        "head_fixture",
        &attachments(&[(99_001, 1)]),
    )?;
    let pass = PassRows::open(&stage, contract, Some("head_fixture"))?;
    assert_eq!(count(&stage, pass.current())?, 1);
    // Read through (a stage of its own: a stage opens a table's pass once), the same head answers
    // the same compare.
    let other = tempfile::tempdir()?;
    let reading = DuckDbParquetStage::open(other.path())?;
    contract_table(
        reading.connection(),
        contract,
        "head_fixture",
        &attachments(&[(99_001, 1)]),
    )?;
    let read = PassRows::open_read(&reading, contract, "head_fixture")?;
    assert_eq!(count(&reading, read.current())?, 1);

    object_rows(
        &stage,
        contract,
        "first_object",
        &[(99_002, 1), (99_002, 2)],
    )?;
    assert_eq!(pass.add(&stage, "first_object")?, 2);
    assert_eq!(count(&stage, pass.current())?, 3);
    assert_eq!(count(&stage, pass.rows())?, 2);
    Ok(())
}

#[test]
fn the_pass_rows_are_one_file_in_sort_order_and_no_rows_are_no_file() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let contract = contract(TABLE.as_str())?;
    let pass = PassRows::open(&stage, contract, None)?;
    assert!(pass.write(&stage, &shape(contract)?, "empty")?.is_empty());

    object_rows(&stage, contract, "late", &[(99_003, 2), (99_003, 1)])?;
    object_rows(&stage, contract, "early", &[(99_001, 1)])?;
    pass.add(&stage, "late")?;
    pass.add(&stage, "early")?;
    let files = pass.write(&stage, &shape(contract)?, "pass")?;
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].name, "pass-0000");
    let mut statement = stage.connection().prepare(&format!(
        "SELECT notice_sequence, file_sequence FROM read_parquet('{}')",
        sql_path(&files[0].local_path)?
    ))?;
    let written = statement
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i32>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(written, [(99_001, 1), (99_003, 1), (99_003, 2)]);
    Ok(())
}

#[test]
fn a_text_truncate_partition_gets_one_file_set_per_value_and_a_bucket_is_refused(
) -> anyhow::Result<()> {
    // The 실거래 table, `dataset_slug` and `truncate(4, deal_ym)`: its first pass of one commit (W121g,
    // 2026-12-04) was refused here, and the committer reads a file's truncated value back from its bounds.
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let real_transaction = &lakehouse_domain::SILVER_REAL_TRANSACTION;
    let pass = PassRows::open(&stage, real_transaction, None)?;
    contract_table(
        stage.connection(),
        real_transaction,
        "three_years",
        "SELECT * FROM (VALUES ('a', '209901'), ('a', '209912'), ('a', '209801'), ('b', '209901'))          AS v(dataset_slug, deal_ym)",
    )?;
    pass.add(&stage, "three_years")?;
    let files = pass.write(&stage, &shape(real_transaction)?, "pass")?;
    let partitions = files
        .iter()
        .map(|file| -> anyhow::Result<Vec<(String, String)>> {
            let mut statement = stage.connection().prepare(&format!(
                "SELECT DISTINCT dataset_slug, left(deal_ym, 4) FROM read_parquet('{}')",
                sql_path(&file.local_path)?
            ))?;
            Ok(statement
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?)
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let one = |slug: &str, year: &str| vec![(slug.to_owned(), year.to_owned())];
    assert_eq!(
        partitions,
        [one("a", "2098"), one("a", "2099"), one("b", "2099")]
    );
    let refused = PassRows::open(&stage, contract("silver.building_register_floor")?, None);
    assert!(refused.is_err(), "a bucket partition is not split here");
    Ok(())
}

/// Two objects of one pass give a key at one load instant: one commit would leave both as current
/// rows (`contract_key_unique`). The later object's row stays; an older version of the key stays as
/// history; the folded rows are handed back for the account.
#[test]
fn rows_of_one_key_tied_on_their_version_fold_to_the_last_added() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let contract = contract(TABLE.as_str())?;
    let pass = PassRows::open(&stage, contract, None)?;
    let row = |line: i64, file: i32| {
        format!(
            "SELECT 99005::BIGINT AS notice_sequence, 'h' AS sha256, {file} AS file_sequence, \
             '20990101' AS source_snapshot_id, {line}::BIGINT AS source_line_number"
        )
    };
    contract_table(
        stage.connection(),
        contract,
        "earlier",
        &format!("{} UNION ALL {}", row(1, 1), row(0, 7)),
    )?;
    contract_table(stage.connection(), contract, "later", &row(1, 2))?;
    pass.add(&stage, "earlier")?;
    pass.add(&stage, "later")?;
    let folded = pass.fold(&stage)?.context("a versioned table folds")?;
    assert_eq!(count(&stage, &folded)?, 1);
    let mut statement = stage.connection().prepare(&format!(
        "SELECT source_line_number, file_sequence FROM {} ORDER BY 1",
        pass.rows()
    ))?;
    let kept = statement
        .query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i32>(1)?)))?
        .collect::<Result<Vec<_>, _>>()?;
    assert_eq!(kept, [(0, 7), (1, 2)]);
    Ok(())
}

/// A table that keeps every row tied as newest folds only rows equal in every column.
#[test]
fn a_table_keeping_ties_folds_only_equal_rows() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let contract = contract("silver.land_use_zone_code")?;
    let pass = PassRows::open(&stage, contract, None)?;
    let row = |line: i64| {
        format!(
            "SELECT 'UQ999' AS ucode, 'n{line}' AS uname, '20990101' AS source_snapshot_id, \
             '{line}' AS record_seqno"
        )
    };
    contract_table(
        stage.connection(),
        contract,
        "one_object",
        &format!("{} UNION ALL {}", row(1), row(2)),
    )?;
    pass.add(&stage, "one_object")?;
    pass.add(&stage, "one_object")?;
    let folded = pass.fold(&stage)?.context("a versioned table folds")?;
    assert_eq!(count(&stage, &folded)?, 2);
    assert_eq!(count(&stage, pass.rows())?, 2);
    Ok(())
}

/// The commit takes one value of an identity partition per file.
#[test]
fn an_identity_partitioned_table_gets_one_file_set_per_value() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(root.path())?;
    let contract = &lakehouse_domain::SILVER_INDUSTRIAL_COMPLEXES;
    let pass = PassRows::open(&stage, contract, None)?;
    contract_table(
        stage.connection(),
        contract,
        "two_snapshots",
        "SELECT * FROM (VALUES ('20990101'), ('20990102'), ('20990101')) AS v(source_snapshot_id)",
    )?;
    pass.add(&stage, "two_snapshots")?;
    let files = pass.write(&stage, &shape(contract)?, "pass")?;
    let names = files
        .iter()
        .map(|file| file.name.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, ["pass-p0001-0000", "pass-p0002-0000"]);
    let snapshots = files
        .iter()
        .map(|file| -> anyhow::Result<Vec<String>> {
            let mut statement = stage.connection().prepare(&format!(
                "SELECT DISTINCT source_snapshot_id FROM read_parquet('{}')",
                sql_path(&file.local_path)?
            ))?;
            Ok(statement
                .query_map([], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?)
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    assert_eq!(snapshots, [vec!["20990101"], vec!["20990102"]]);
    Ok(())
}

/// A catalog that serves `parent` at head 2 (a compaction over the append 1) and its current table's
/// metadata as `current`.
#[allow(
    clippy::disallowed_methods,
    reason = "the test serves its own catalog; a run opens its catalog from its settings"
)]
async fn served(
    server: &wiremock::MockServer,
    parent: &LakehouseTableContract,
    current: serde_json::Value,
) -> anyhow::Result<lakehouse_infrastructure::IcebergRestCatalog> {
    use wiremock::{matchers, Mock, ResponseTemplate};
    let table_path = |table: &str| {
        let (namespace, name) = table.split_once('.').unwrap_or(("", table));
        format!("/v1/test-prefix/namespaces/{namespace}/tables/{name}")
    };
    Mock::given(matchers::method("GET"))
        .and(matchers::path("/v1/config"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({"overrides": {"prefix": "test-prefix"}, "defaults": {}}),
        ))
        .mount(server)
        .await;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(table_path(parent.table_name.as_str())))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://test/parent/metadata/00002.json",
            "metadata": {
                "current-snapshot-id": 2,
                "refs": {"main": {"snapshot-id": 2, "type": "branch"}},
                "snapshots": [
                    {"snapshot-id": 1, "summary": {"operation": "append", "total-records": "9"}},
                    {"snapshot-id": 2, "parent-snapshot-id": 1, "summary": {"operation": "replace", "total-records": "9"}}
                ]
            }
        })))
        .mount(server)
        .await;
    let companion = parent
        .current_table()
        .context("a versioned table keeps a current table")?;
    Mock::given(matchers::method("GET"))
        .and(matchers::path(table_path(companion.table_name.as_str())))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://test/current/metadata/00001.json",
            "metadata": current
        })))
        .mount(server)
        .await;
    Ok(lakehouse_infrastructure::IcebergRestCatalog::new(
        lakehouse_infrastructure::LakehouseCatalogConfig {
            provider: lakehouse_infrastructure::LakehouseCatalogProvider::R2DataCatalog,
            catalog_uri: server.uri(),
            warehouse: "foundation-platform".to_owned(),
            catalog_token: Some("test-token".to_owned()),
        },
    )?)
}

/// A writer reads its versioned table through its
/// current table from its first run on and never ranks the history in its place. Standing at the
/// head's rows it is read; not standing, the run is held, with no read of the history.
#[tokio::test]
async fn a_writer_reads_its_current_table_and_never_its_history() -> anyhow::Result<()> {
    let parent = industrial_complex_lakehouse_contracts()
        .iter()
        .find(|contract| contract.current_table().is_some())
        .context("a versioned table")?;
    let companion = parent
        .current_table()
        .context("a versioned table keeps a current table")?
        .table_name;

    let server = wiremock::MockServer::start().await;
    let standing = served(
        &server,
        parent,
        serde_json::json!({
            "current-snapshot-id": 77,
            "snapshots": [{"snapshot-id": 77}],
            "properties": {
                (lakehouse_domain::CURRENT_OF_PROPERTY): "1",
                (lakehouse_domain::CURRENT_SNAPSHOT_PROPERTY): "77"
            }
        }),
    )
    .await?;
    let read = super::rows_at_head(&standing, parent, 2).await?;
    let stage = DuckDbParquetStage::open(&std::env::temp_dir())?;
    let rows = read.open(&stage)?;
    assert!(
        rows.relation().contains(companion.as_str()) && rows.relation().contains("VERSION => 77"),
        "{}",
        rows.relation()
    );

    let server = wiremock::MockServer::start().await;
    let unbuilt = served(&server, parent, serde_json::json!({})).await?;
    let held = super::rows_at_head(&unbuilt, parent, 2)
        .await
        .err()
        .context("an unbuilt current table holds the run")?;
    assert!(
        held.downcast_ref::<foundation_publisher_core::lakehouse_data_commit::CurrentTableUnbuilt>(
        )
        .is_some(),
        "{held:#}"
    );
    Ok(())
}

#[test]
fn a_column_named_with_a_word_sql_keeps_passes_through() -> anyhow::Result<()> {
    static KEEPS_A_WORD: LakehouseTableContract = LakehouseTableContract {
        columns: &[LakehouseColumn {
            name: "check",
            logical_type: "string",
            required: false,
        }],
        ..lakehouse_domain::SILVER_INDUSTRIAL_COMPLEX_NOTICE_ATTACHMENT
    };
    let dir = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(dir.path())?;
    stage.connection().execute_batch(
        "CREATE TABLE unit AS SELECT 'a' AS \"check\", 'x' AS other;\n\
         CREATE TABLE head AS SELECT * EXCLUDE (other) FROM unit",
    )?;
    let pass = PassRows::open(&stage, &KEEPS_A_WORD, Some("head"))?;
    assert_eq!(pass.add(&stage, "unit")?, 1);
    assert_eq!(count(&stage, pass.current())?, 2);
    Ok(())
}
