//! Every lane's run opened over its own job's list of tables, by a catalog that answers any table.
//!
//! A run refused a table its job's definition edges do not name stops after it is deployed: 2026-12-18
//! the real-transaction build's own inputs, 2026-12-24 a read the shared run asked for every lane.
//! The list is generated from the edges (`orchestration/job-tables.v1.json`).

use std::sync::Arc;

use async_trait::async_trait;
use lakehouse_domain::{LakehouseError, CURRENT_OF_PROPERTY, CURRENT_SNAPSHOT_PROPERTY};
use lakehouse_infrastructure::{
    AllowedTables, IcebergRestCatalog, LakehouseCatalogConfig, LakehouseCatalogProvider,
    TableMetadataSource,
};

use super::super::{plan::open, *};
use crate::gold_versions_commit::BUILD_TAG;

/// Answers every table with one commit, a Gold's with the pins of its inputs.
#[derive(Debug)]
pub(crate) struct AnyTable;

#[async_trait]
impl TableMetadataSource for AnyTable {
    async fn load_table(
        &self,
        table: lakehouse_domain::TableName,
    ) -> Result<Option<Value>, LakehouseError> {
        let pins: BTreeMap<&str, &str> = KIND_BUILDS
            .iter()
            .filter(|kind| kind.table == table.as_str())
            .filter_map(|kind| kind.inputs().ok())
            .flatten()
            .map(|input| (input, "7"))
            .collect();
        let mut summary = json!({
            "operation": "append",
            VERSION_SEQ_PROPERTY: "1", CODE_VERSION_PROPERTY: "code", CURRENT_RECORDS_PROPERTY: "1",
            FINGERPRINT_PROPERTY: "rows:1;digest_sum:1", SERVED_EDITION_PROPERTY: "edition",
        });
        summary[SOURCE_SNAPSHOTS_PROPERTY] = json!(json!(pins).to_string());
        Ok(Some(json!({
            "metadata-location": "s3://fixture/metadata/00001.json",
            "metadata": {
                "table-uuid": "0190f0a4-7a54-7c3e-9d5e-1f5b9e7f0a12",
                "current-snapshot-id": 7,
                "properties": {CURRENT_OF_PROPERTY: "7", CURRENT_SNAPSHOT_PROPERTY: "7"},
                "refs": {"main": {"snapshot-id": 7, "type": "branch"},
                         BUILD_TAG: {"snapshot-id": 7, "type": "tag"}},
                "snapshots": [{"snapshot-id": 7, "timestamp-ms": 1,
                               "manifest-list": "s3://fixture/a.avro", "summary": summary}]
            }
        })))
    }

    async fn authorize(&self, request: &mut reqwest::Request) -> Result<(), LakehouseError> {
        request.headers_mut().insert(
            reqwest::header::AUTHORIZATION,
            reqwest::header::HeaderValue::from_static("Bearer fixture"),
        );
        Ok(())
    }
}

/// [`AnyTable`], but `table` holds no row: nothing was ever written to it, or what was is gone.
#[derive(Debug)]
pub(crate) struct Empty {
    pub(crate) table: &'static str,
    pub(crate) written: bool,
}

#[async_trait]
impl TableMetadataSource for Empty {
    async fn load_table(
        &self,
        table: lakehouse_domain::TableName,
    ) -> Result<Option<Value>, LakehouseError> {
        let mut answer = AnyTable.load_table(table).await?;
        if let Some(answer) = answer.as_mut().filter(|_| table == self.table) {
            if self.written {
                answer["metadata"]["snapshots"][0]["summary"]["total-records"] = json!("0");
            } else {
                answer["metadata"] =
                    json!({"table-uuid": answer["metadata"]["table-uuid"], "snapshots": []});
            }
        }
        Ok(answer)
    }

    async fn authorize(&self, request: &mut reqwest::Request) -> Result<(), LakehouseError> {
        AnyTable.authorize(request).await
    }
}

/// The catalog of a run whose job names `tables`, answered by `source`.
pub(crate) fn catalog(
    source: impl TableMetadataSource + 'static,
    tables: &str,
) -> anyhow::Result<IcebergRestCatalog> {
    let config = LakehouseCatalogConfig {
        provider: LakehouseCatalogProvider::IcebergRest,
        // Port 9 (discard) on the loopback: any HTTP call of the client's own would fail the test.
        catalog_uri: "http://127.0.0.1:9/catalog".to_owned(),
        warehouse: "fixture-warehouse".to_owned(),
        catalog_token: None,
    };
    Ok(
        IcebergRestCatalog::with_table_source(config, Arc::new(source))?
            .with_allowed_tables(AllowedTables::parse(Some(tables))),
    )
}

fn read(path: &str) -> anyhow::Result<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(path);
    let text = std::fs::read_to_string(&path)
        .with_context(|| format!("{} (scripts/ci/generate-declared.sh)", path.display()))?;
    Ok(serde_json::from_str(&text)?)
}

/// The lane that runs `kind`, and the tables its job names.
fn job_of(kind: &KindBuild) -> anyhow::Result<(String, Vec<String>)> {
    let lanes = read("config/aws-platform.contract.json")?["collect"]["lanes"].clone();
    let jobs = read("orchestration/job-tables.v1.json")?["jobs"].clone();
    let lane = lanes
        .as_object()
        .context("the AWS lanes")?
        .iter()
        .find(|(_, lane)| lane["environment"]["BUILD"] == kind.job)
        .map(|(id, _)| id.clone())
        .with_context(|| format!("no AWS lane runs {}", kind.job))?;
    let tables = jobs[lane.as_str()]
        .as_array()
        .with_context(|| format!("{lane} names no tables"))?
        .iter()
        .filter_map(|table| table.as_str().map(str::to_owned))
        .collect();
    Ok((lane, tables))
}

#[tokio::test]
async fn every_lane_opens_only_the_tables_its_job_names() -> anyhow::Result<()> {
    let mut refused = Vec::new();
    for kind in KIND_BUILDS {
        let (lane, tables) = job_of(kind)?;
        if let Err(why) = open(&catalog(AnyTable, &tables.join(","))?, kind, false).await {
            refused.push(format!("{lane}: {why:#}"));
        }
        // What the run reads later: its inputs in DuckDB, and the table it holds its rows against.
        let held_against = kind.sido_stage().and_then(KindVersionsStage::same_rows_as);
        refused.extend(
            kind.inputs()?
                .into_iter()
                .chain(held_against)
                .filter(|table| !tables.iter().any(|named| named == table))
                .map(|table| format!("{lane} reads {table}")),
        );
    }
    assert!(
        refused.is_empty(),
        "tables with no definition edge into the build's job (its pipeline_graph_edges and the \
         definition's dependencies): {refused:#?}"
    );
    Ok(())
}

/// The sales' sections are built before anything was ever closed. Once something was, a run that finds no closing fails
/// rather than show every closed sale again, and any other input that holds no row is waited for.
#[tokio::test]
async fn nothing_closed_yet_is_no_input_to_wait_for() -> anyhow::Result<()> {
    let closings = lakehouse_domain::SILVER_PUBLIC_CLOSING.table_name.as_str();
    let numbers = foundation_publisher_silver::place_door::NUMBERS_SOURCE;
    // The one of the numbers' set that carries its mark is asked for with them.
    let marked = lakehouse_domain::released_with(numbers)?[0];
    let numbers = numbers.as_str();
    for sales in ["parcel/court_auction", "parcel/public_auction"] {
        let inputs = dataset_folders::dataset(sales)?.inputs();
        assert!(inputs.contains(&closings) && inputs.contains(&numbers));
        let pinned = |table, written| {
            let source = catalog(
                Empty { table, written },
                &format!("{},{marked}", inputs.join(",")),
            );
            let inputs = &inputs;
            async move { versions::input_pins(&source?, inputs).await }
        };
        let pins = pinned(closings, false).await?;
        assert!(!pins.contains_key(closings) && pins.contains_key(numbers));
        let lost = pinned(closings, true).await.err().context("it was read")?;
        assert!(!lost.is::<versions::InputNotReady>(), "{lost:#}");
        assert!(format!("{lost:#}").contains("holds no row now"), "{lost:#}");
        let waits = pinned(numbers, false).await.err().context("it was read")?;
        assert!(waits.is::<versions::InputNotReady>(), "{waits:#}");
    }
    Ok(())
}

#[tokio::test]
async fn a_table_the_job_does_not_name_stops_the_opening() -> anyhow::Result<()> {
    let refused = open(&catalog(AnyTable, "none")?, &REAL_TRANSACTION_BUILD, false).await;
    assert!(refused
        .is_err_and(|why| format!("{why:#}").contains("is not a table this run's job names")));
    Ok(())
}
