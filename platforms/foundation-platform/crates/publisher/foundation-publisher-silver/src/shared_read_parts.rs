//! Each shared read part runs against a recording catalog, once for every job whose edges name it,
//! with that job's own list of tables.
//!
//! What real incident does failing this prevent? W109f (2026-11-28): 124 table reads only code
//! named, through three shared parts: the place-identity inputs (five Silver loads), the 시군구
//! crosswalk's code change table (22 HUB exports) and the land lanes' 시도 list (11 lanes). A switch
//! that the generator judged safe would have left them reading the old catalog's frozen copy. Each
//! read is now an edge whose `via` names the part, the run carries its job's tables
//! (`orchestration/job-tables.v1.json`, generated from the edges) and the catalog refuses any other.
//! Here a part that starts reading a table its jobs' edges do not name fails in CI first.

use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
};

use async_trait::async_trait;
use lakehouse_domain::LakehouseError;
use lakehouse_infrastructure::{
    AllowedTables, IcebergRestCatalog, LakehouseCatalogConfig, LakehouseCatalogProvider,
    TableMetadataSource,
};
use serde_json::Value;

/// Answers every table with one snapshot and records the names asked, in order.
#[derive(Debug, Default)]
pub struct Recording(Mutex<Vec<String>>);

impl Recording {
    pub fn loaded(&self) -> Vec<String> {
        self.0.lock().map(|names| names.clone()).unwrap_or_default()
    }
}

#[async_trait]
impl TableMetadataSource for Recording {
    async fn load_table(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<Value>, LakehouseError> {
        if let Ok(mut names) = self.0.lock() {
            names.push(table_name.to_string());
        }
        Ok(Some(serde_json::json!({
            "metadata-location": "s3://fixture/metadata/00001.json",
            "metadata": {
                "table-uuid": "0190f0a4-7a54-7c3e-9d5e-1f5b9e7f0a12",
                "current-snapshot-id": 7,
                "refs": {"main": {"snapshot-id": 7, "type": "branch"}},
                "snapshots": [{"snapshot-id": 7, "timestamp-ms": 1,
                               "manifest-list": "s3://fixture/a.avro",
                               "summary": {"operation": "append"}}]
            }
        })))
    }

    async fn authorize(&self, request: &mut reqwest::Request) -> Result<(), LakehouseError> {
        request.headers_mut().insert(
            reqwest::header::AUTHORIZATION,
            reqwest::header::HeaderValue::from_static("Bearer fixture-session"),
        );
        Ok(())
    }
}

fn platform() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../..")
}

fn generated(path: &str) -> anyhow::Result<Value> {
    let file = platform().join(path);
    let text = std::fs::read_to_string(&file).map_err(|error| {
        anyhow::anyhow!(
            "{}: {error}; run scripts/ci/generate-declared.sh first",
            file.display()
        )
    })?;
    Ok(serde_json::from_str(&text)?)
}

/// The jobs, the host's and the AWS lanes' (`aws_jobs`), one of whose edges reads a table through
/// `part` (a file of this crate): an edge from a table node whose `via` names the part. A collector
/// carries its load's source edges too, whose `via` may name the part though they read no table.
pub fn jobs_reading_through(part: &str) -> anyhow::Result<Vec<String>> {
    let graph = generated("docs/catalog/pipeline-graph.v1.json")?;
    let jobs = generated("orchestration/jobs.v1.json")?;
    let tables: Vec<&str> = graph["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|node| node["table_name"].is_string())
        .filter_map(|node| node["id"].as_str())
        .collect();
    let through: Vec<&str> = graph["edges"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|edge| {
            edge["from"]
                .as_str()
                .is_some_and(|from| tables.contains(&from))
        })
        .filter(|edge| {
            edge["via"].as_array().into_iter().flatten().any(|via| {
                via.as_str()
                    .is_some_and(|path| path.ends_with(&format!("/src/{part}")))
            })
        })
        .filter_map(|edge| edge["id"].as_str())
        .collect();
    let found: Vec<String> = ["jobs", "aws_jobs"]
        .into_iter()
        .flat_map(|list| jobs[list].as_array().into_iter().flatten())
        .filter(|job| {
            job["pipeline_graph_edges"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|edge| edge.as_str().is_some_and(|id| through.contains(&id)))
        })
        .filter_map(|job| job["id"].as_str().map(str::to_owned))
        .collect();
    anyhow::ensure!(!found.is_empty(), "no job's edges read through {part}");
    Ok(found)
}

/// `job`'s list of tables, as its run carries it.
pub fn tables_of(job: &str) -> anyhow::Result<Vec<String>> {
    Ok(generated("orchestration/job-tables.v1.json")?["jobs"][job]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|table| table.as_str().map(str::to_owned))
        .collect())
}

/// A catalog whose loads `recording` answers, holding `tables` as the run's list.
pub fn catalog_holding(
    tables: &[String],
    recording: &Arc<Recording>,
) -> anyhow::Result<IcebergRestCatalog> {
    let config = LakehouseCatalogConfig {
        provider: LakehouseCatalogProvider::IcebergRest,
        // Port 9 (discard) on the loopback: any HTTP call of the client's own would fail the test.
        catalog_uri: "http://127.0.0.1:9/catalog".to_owned(),
        warehouse: "fixture-warehouse".to_owned(),
        catalog_token: None,
    };
    let source: Arc<dyn TableMetadataSource> = Arc::clone(recording) as _;
    Ok(IcebergRestCatalog::with_table_source(config, source)?
        .with_allowed_tables(AllowedTables::parse(Some(&tables.join(",")))))
}

/// Runs `part` once per job reading through `file`, with that job's list: every run succeeds and
/// asks only tables on the list. Returns the tables the last run asked.
pub async fn each_job_reads_inside_its_list<F, Fut>(
    file: &str,
    part: F,
) -> anyhow::Result<Vec<String>>
where
    F: Fn(IcebergRestCatalog) -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<()>>,
{
    let mut asked = Vec::new();
    for job in jobs_reading_through(file)? {
        let tables = tables_of(&job)?;
        let recording = Arc::new(Recording::default());
        part(catalog_holding(&tables, &recording)?)
            .await
            .map_err(|error| anyhow::anyhow!("{job}, reading through {file}: {error:#}"))?;
        asked = recording.loaded();
        anyhow::ensure!(!asked.is_empty(), "{job}: {file} asked the catalog nothing");
        for table in &asked {
            anyhow::ensure!(
                tables.contains(table),
                "{job}: {file} asked {table}, which is not on its list"
            );
        }
    }
    Ok(asked)
}

#[tokio::test]
async fn the_place_identity_inputs_are_on_every_placing_job_s_list() -> anyhow::Result<()> {
    use crate::place_identity_stage::{
        PlacePins, ADMINISTRATIVE_DONG_TABLE, CODE_CURRENT_TABLE, DONG_NAME_TABLE, PARCEL_TABLE,
        ROAD_ADDRESS_TABLE, TITLE_TABLE,
    };
    let asked = each_job_reads_inside_its_list("place_identity_stage.rs", |catalog| async move {
        PlacePins::pin(&catalog, "fixture-edition".to_owned())
            .await
            .map(drop)
    })
    .await?;
    assert_eq!(
        asked,
        [
            DONG_NAME_TABLE,
            PARCEL_TABLE,
            TITLE_TABLE,
            ROAD_ADDRESS_TABLE,
            ADMINISTRATIVE_DONG_TABLE,
            // Which of its snapshots readers read is that table's to say.
            lakehouse_domain::released_with(ADMINISTRATIVE_DONG_TABLE)?[0],
            CODE_CURRENT_TABLE
        ]
    );
    Ok(())
}

#[tokio::test]
async fn the_crosswalk_s_tables_are_on_every_hub_export_s_list() -> anyhow::Result<()> {
    use crate::sigungu_crosswalk::{CrosswalkPins, CHANGE_TABLE, CROSSWALK_TABLE, SNAPSHOT_TABLE};
    let asked = each_job_reads_inside_its_list("sigungu_crosswalk.rs", |catalog| async move {
        CrosswalkPins::pin(&catalog).await.map(drop)
    })
    .await?;
    // The change table also says which of the crosswalk's snapshots readers read.
    assert_eq!(
        asked,
        [CROSSWALK_TABLE, CHANGE_TABLE, SNAPSHOT_TABLE, CHANGE_TABLE]
    );
    Ok(())
}

#[tokio::test]
async fn a_read_the_list_does_not_name_fails_before_the_catalog_is_asked() -> anyhow::Result<()> {
    let recording = Arc::new(Recording::default());
    let catalog = catalog_holding(&["silver.legal_dong_code".to_owned()], &recording)?;
    let refused = crate::place_identity_stage::PlacePins::pin(&catalog, String::new()).await;
    assert!(refused.is_err_and(|error| format!("{error:#}")
        .contains("silver.parcel_boundary is not a table this run's job names")));
    assert_eq!(recording.loaded(), ["silver.legal_dong_code"]);
    Ok(())
}
