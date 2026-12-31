//! A run's lines as the rows of its table, and the key a file is stored at. 2099 dates only.

use lakehouse_domain::{LakehouseColumn, LakehouseTableContract};

use super::{media_key, stage_run_rows};
use crate::duckdb_parquet_stage::DuckDbParquetStage;

const fn column(name: &'static str, logical_type: &'static str) -> LakehouseColumn {
    LakehouseColumn {
        name,
        logical_type,
        required: false,
    }
}

/// A column of each type a run's file may hold, one of them named with a word SQL keeps.
static TABLE: LakehouseTableContract = LakehouseTableContract {
    columns: &[
        column("sha256", "string"),
        column("check", "string"),
        column("page_count", "int"),
        column("size_bytes", "long"),
        column("read_at_utc", "timestamp"),
        column("run_id", "string"),
    ],
    ..lakehouse_domain::GOLD_COMPLEX_DOCUMENT_FACTS
};

#[test]
fn a_runs_lines_are_the_tables_rows_stamped_with_the_run_or_refused() -> anyhow::Result<()> {
    let root = tempfile::tempdir()?;
    let stage = DuckDbParquetStage::open(&root.path().join("stage"))?;
    let path = root.path().join("rows.jsonl");
    let columns: Vec<String> = TABLE
        .columns
        .iter()
        .map(|column| column.name.to_owned())
        .collect();
    let line = |instant: &str, extra: &str| {
        format!(
            "{{\"check\": \"passed\", \"sha256\": null, \"page_count\": 3, \"size_bytes\": 12, \
             \"read_at_utc\": \"{instant}\"{extra}}}\n"
        )
    };
    let good = line("2099-01-01T00:00:00Z", "");
    // A run that wrote no file has no rows.
    assert_eq!(stage_run_rows(&stage, &TABLE, &columns, &path, "r1")?, 0);
    std::fs::write(&path, format!("{good}\n{good}"))?;
    assert_eq!(stage_run_rows(&stage, &TABLE, &columns, &path, "r1")?, 2);
    assert_eq!(
        stage.json_rows(
            "SELECT DISTINCT sha256, \"check\", page_count, size_bytes, \
             epoch_us(read_at_utc) // 1000000 AS instant, run_id FROM id_run_rows"
        )?,
        [
            r#"{"sha256":null,"check":"passed","page_count":3,"size_bytes":12,"instant":4070908800,"run_id":"r1"}"#
        ]
    );
    // Planted: a key the table does not hold, an instant of another shape, a writer of other columns.
    for bad in [
        line("2099-01-01T00:00:00Z", ", \"surprise\": 1"),
        line("2099-01-01 00:00:00", ""),
    ] {
        std::fs::write(&path, bad)?;
        assert!(stage_run_rows(&stage, &TABLE, &columns, &path, "r1").is_err());
    }
    std::fs::write(&path, good)?;
    assert!(stage_run_rows(&stage, &TABLE, &columns[1..], &path, "r1").is_err());
    Ok(())
}

#[test]
fn a_key_is_of_a_digest_and_a_format_the_store_holds() -> anyhow::Result<()> {
    let sha256 = "a".repeat(64);
    assert_eq!(
        media_key("media/received", &sha256, "pdf")?,
        format!("media/received/sha256/{sha256}.pdf")
    );
    assert!(media_key("media/received", "zz", "pdf").is_err());
    assert!(media_key("media/received", &sha256, "p/df").is_err());
    Ok(())
}
