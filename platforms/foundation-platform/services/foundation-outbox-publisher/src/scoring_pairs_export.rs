//! `export-scoring-pairs`: what the masked-lot models are trained on, for the 시도 `SIDO` lists (two
//! digits each, comma separated, root ADR-0662 §5),
//! as Parquet files in `OUTPUT`: `pairs.parquet` (every masked deal and candidate the scoring compares,
//! `real_transaction_placement_stage::pairs_sql`, both sides' columns), `masked.parquet` (the masked
//! deals), and the registers the training's truths read (`titles.parquet`, `sub_parcels.parquet`).
//! Several 시도 are one export: the code tables and the deals are read once, each 시도's registers
//! and candidates in turn, and every file holds them all, so the training reads one export.
//!
//! The pairs are the build's own: the 실거래 versions stage loads the code tables, the placement reads
//! the registers by the same loaders, and the candidates come from the same SQL, so a model is trained
//! on the candidates it scores and no candidate SQL lives in the training. Read through the run's
//! catalog client at each input's head, the versioned ones through their current tables (root
//! ADR-0656 §7). It commits nothing; the training (Splink, Python) reads `OUTPUT`.

use std::{collections::BTreeMap, path::PathBuf};

use anyhow::{bail, ensure, Context};
use foundation_publisher_silver::{
    duckdb_parquet_stage::{DuckDbParquetStage, LakehouseRead, LAKEHOUSE_CATALOG},
    parcel_nearby_stage::{NearbyPins, Source},
    real_transaction_placement_stage as placement, real_transaction_versions_stage as versions,
};
use foundation_shared_kernel::settings;
use serde_json::json;

use crate::{
    gold_versions_commit::current_pins, gold_versions_support::served_edition,
    kind_versions_build::sido_range,
};

/// The tables the export writes, each the query that gives it.
const WRITTEN: [(&str, &str); 4] = [
    ("masked", "SELECT * FROM masked"),
    ("titles", "SELECT * FROM titles"),
    ("sub_parcels", "SELECT * FROM sub_parcels"),
    ("pairs", "SELECT * FROM training_pairs"),
];

pub(crate) async fn run() -> anyhow::Result<()> {
    let output = PathBuf::from(settings::required(settings::names::SCORING_PAIRS_OUTPUT)?);
    let sidos = settings::required(settings::names::SCORING_PAIRS_SIDO)?;
    let summary = export(&output, &sidos).await?;
    println!("{summary}");
    Ok(())
}

/// The 시도 of `list` (two digits each, comma separated), each with its PNU range; refused when one
/// is not two digits, is named twice or none is named.
fn sido_ranges(list: &str) -> anyhow::Result<Vec<(String, String)>> {
    let mut ranges = Vec::new();
    for sido in list.split(',').map(str::trim) {
        ensure!(
            ranges.iter().all(|(seen, _)| seen != sido),
            "the 시도 {sido} is named twice"
        );
        ranges.push((sido.to_owned(), sido_range(sido)?));
    }
    Ok(ranges)
}

/// Writes the export of the 시도 `sidos` lists into `output` (created, never reused); returns its
/// counts.
async fn export(output: &std::path::Path, sidos: &str) -> anyhow::Result<serde_json::Value> {
    let ranges = sido_ranges(sidos)?;
    std::fs::create_dir_all(output)?;
    ensure!(
        std::fs::read_dir(output)?.next().is_none(),
        "the scoring pairs export {} is not empty",
        output.display()
    );
    let text = output
        .to_str()
        .context("the export directory must be UTF-8")?
        .replace('\\', "/");
    ensure!(!text.contains('\''), "the export directory holds a quote");

    let catalog = foundation_publisher_core::lakehouse_catalog::catalog_from_env().await?;
    let mut pins = BTreeMap::new();
    for input in [
        placement::RT_SOURCE,
        placement::PARCEL_SOURCE,
        placement::LAND_SOURCE,
        placement::TITLE_SOURCE,
        placement::OWNERSHIP_SOURCE,
        placement::LAND_HISTORY_SOURCE,
        placement::SUB_PARCEL_SOURCE,
        placement::CODE_CHANGE_SOURCE,
        placement::CODE_CURRENT_SOURCE,
        placement::LEGAL_DONG_SOURCE,
    ] {
        let pin = catalog
            .load_input_pin(input)
            .await?
            .flatten()
            .with_context(|| format!("{input} holds no snapshot to read"))?;
        pins.insert(input.to_string(), pin);
    }
    match current_pins(&catalog, &pins).await? {
        Ok(currents) => pins.extend(currents),
        Err(unbuilt) => bail!("{unbuilt}: a history is not read in its place"),
    }

    // DuckDB's own files beside the export, not in it.
    let work = output
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    let stage = DuckDbParquetStage::open_reading_lakehouse(work, &LakehouseRead::from_env()?)?;
    let connection = stage.connection();
    let pins = NearbyPins(pins);
    let source = Source::Pinned {
        catalog: LAKEHOUSE_CATALOG,
        pins: &pins,
    };
    versions::code_tables_into(connection, &source)?;
    // shortcut: every deal of the nation is read (a deal names no PNU before it is placed); a deal
    // outside the 시도 meets no candidate. Narrow by its address's code if the read outgrows the task.
    placement::deal_rows_into(connection, &source, "deals_raw")?;
    let edition = served_edition()?;
    for (at, (sido, rows)) in ranges.iter().enumerate() {
        for (input, table) in placement::PNU_INPUTS {
            placement::pnu_rows_into(connection, &source, input, table, &edition, rows)?;
        }
        versions::candidates(connection)?;
        connection.execute_batch(&format!(
            "CREATE OR REPLACE TEMP VIEW masked AS SELECT * FROM masked_all \
               WHERE starts_with(legal_dong_code, '{sido}'); \
             CREATE OR REPLACE TABLE training_pairs AS {};",
            placement::pairs_sql()
        ))?;
        for (name, query) in WRITTEN {
            connection.execute_batch(&if at == 0 {
                format!("CREATE TABLE written_{name} AS {query};")
            } else {
                format!("INSERT INTO written_{name} BY NAME {query};")
            })?;
        }
    }
    let mut counts = serde_json::Map::new();
    for (name, _) in WRITTEN {
        connection.execute_batch(&format!(
            "COPY written_{name} TO '{text}/{name}.parquet' (FORMAT parquet);"
        ))?;
        let count: i64 =
            connection.query_row(&format!("SELECT count(*) FROM written_{name}"), [], |row| {
                row.get(0)
            })?;
        counts.insert(name.to_owned(), json!(count));
    }
    let sido: Vec<&str> = ranges.iter().map(|(sido, _)| sido.as_str()).collect();
    Ok(json!({"scoring_pairs": {"sido": sido, "edition": edition, "rows": counts}}))
}

#[cfg(test)]
mod tests {
    use super::sido_ranges;

    #[test]
    fn a_list_names_each_sido_once_in_two_digits() {
        let ranges = sido_ranges("43, 11").unwrap_or_default();
        assert_eq!(
            ranges
                .iter()
                .map(|(sido, _)| sido.as_str())
                .collect::<Vec<_>>(),
            ["43", "11"]
        );
        assert!(sido_ranges("43,43").is_err());
        assert!(sido_ranges("43,4").is_err());
        assert!(sido_ranges("").is_err());
    }
}
