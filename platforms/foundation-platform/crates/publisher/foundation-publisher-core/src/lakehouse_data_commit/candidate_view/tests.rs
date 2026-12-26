//! A run's candidates from its first commit to their publication or removal, against a REST catalog
//! that checks and applies each commit with iceberg-rust's own requirements and updates.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

use iceberg::{
    io::LocalFsStorageFactory,
    spec::{TableMetadata, TableMetadataBuilder},
    CatalogBuilder, TableCreation, TableRequirement, TableUpdate,
};
use iceberg_catalog_rest::RestCatalogBuilder;
use lakehouse_domain::LakehouseTableContract;
use lakehouse_infrastructure::{
    iceberg_rest_catalog::CandidateBranches, LakehouseCatalogConfig, LakehouseCatalogProvider,
};
use serde_json::{json, Value};
use wiremock::{matchers::any, Mock, MockServer, Request, Respond, ResponseTemplate};

use super::*;
use crate::lakehouse_data_commit::{
    contract_layout, AppendOutcome, DataAppend, LakehouseDataCommitter, RowAccount, Unit,
};

const REGISTRY: &LakehouseTableContract = &lakehouse_domain::GOLD_PLACE_ID_REGISTRY;
const BRIDGE: &LakehouseTableContract = &lakehouse_domain::GOLD_PLACE_ID_BRIDGE;
const MARK: &str = "foundation.mark";

/// The catalog's tables by name, served as Iceberg's REST specification says.
#[derive(Clone, Default)]
struct Served(Arc<Mutex<BTreeMap<String, TableMetadata>>>);

impl Served {
    fn tables(&self) -> MutexGuard<'_, BTreeMap<String, TableMetadata>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn create(&self, contract: &LakehouseTableContract, warehouse: &Path) -> anyhow::Result<()> {
        let (schema, partition, sort_order) = contract_layout(contract)?;
        let creation = TableCreation::builder()
            .name(contract.table_name.to_string())
            .location(
                warehouse
                    .join(contract.table_name.as_str())
                    .display()
                    .to_string(),
            )
            .schema(schema)
            .partition_spec(partition)
            .sort_order(sort_order)
            .build();
        let metadata = TableMetadataBuilder::from_table_creation(creation)?
            .build()?
            .metadata;
        self.tables()
            .insert(contract.table_name.to_string(), metadata);
        Ok(())
    }

    /// The snapshot `branch` of `contract`'s table names.
    fn head(&self, contract: &LakehouseTableContract, branch: &str) -> Option<i64> {
        self.tables()[contract.table_name.as_str()]
            .snapshot_for_ref(branch)
            .map(|snapshot| snapshot.snapshot_id())
    }

    fn properties(&self, contract: &LakehouseTableContract) -> HashMap<String, String> {
        self.tables()[contract.table_name.as_str()]
            .properties()
            .clone()
    }

    /// Applies every change, or none of them.
    fn commit(&self, changes: &[(String, Value)]) -> anyhow::Result<()> {
        let mut after = Vec::new();
        for (name, change) in changes {
            let metadata = self.tables()[name.as_str()].clone();
            let requirements: Vec<TableRequirement> =
                serde_json::from_value(change["requirements"].clone())?;
            for requirement in requirements {
                requirement.check(Some(&metadata))?;
            }
            let updates: Vec<TableUpdate> = serde_json::from_value(change["updates"].clone())?;
            let mut builder = metadata.into_builder(None);
            for update in updates {
                builder = update.apply(builder)?;
            }
            after.push((name.clone(), builder.build()?.metadata));
        }
        self.tables().extend(after);
        Ok(())
    }

    fn answer(&self, name: &str) -> Value {
        json!({"metadata-location": "file:///fixture/current.metadata.json",
               "metadata": self.tables()[name]})
    }
}

impl Respond for Served {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let path: Vec<&str> = request.url.path().trim_matches('/').split('/').collect();
        let body = || serde_json::from_slice::<Value>(&request.body).unwrap_or_default();
        let (changes, answered) = match path[..] {
            ["v1", "config"] => {
                return ResponseTemplate::new(200)
                    .set_body_json(json!({"overrides": {"prefix": "p"}, "defaults": {}}))
            }
            ["v1", "p", "namespaces", namespace, "tables", table] => {
                let name = format!("{namespace}.{table}");
                if request.method.as_str() == "GET" {
                    return ResponseTemplate::new(200).set_body_json(self.answer(&name));
                }
                (vec![(name.clone(), body())], Some(name))
            }
            ["v1", "p", "transactions", "commit"] => (
                body()["table-changes"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|change| {
                        let of = &change["identifier"];
                        let part = |value: &Value| value.as_str().unwrap_or_default().to_owned();
                        let name = format!("{}.{}", part(&of["namespace"][0]), part(&of["name"]));
                        (name, change.clone())
                    })
                    .collect(),
                None,
            ),
            _ => return ResponseTemplate::new(404),
        };
        match (self.commit(&changes), answered) {
            (Err(error), _) => ResponseTemplate::new(409).set_body_json(json!({"error": {
                "message": format!("{error:#}"), "type": "CommitFailedException", "code": 409}})),
            (Ok(()), Some(name)) => ResponseTemplate::new(200).set_body_json(self.answer(&name)),
            (Ok(()), None) => ResponseTemplate::new(204),
        }
    }
}

struct Lake {
    served: Served,
    server: MockServer,
    _warehouse: tempfile::TempDir,
}

impl Lake {
    async fn open() -> anyhow::Result<Self> {
        let warehouse = tempfile::tempdir()?;
        let served = Served::default();
        for contract in [REGISTRY, BRIDGE] {
            served.create(contract, warehouse.path())?;
        }
        let server = MockServer::start().await;
        Mock::given(any())
            .respond_with(served.clone())
            .mount(&server)
            .await;
        Ok(Self {
            served,
            server,
            _warehouse: warehouse,
        })
    }

    /// A run that writes candidates of both tables as `candidate-<run>`, or `None` for one that writes
    /// `main`.
    async fn run(
        &self,
        run: Option<&str>,
    ) -> anyhow::Result<(LakehouseDataCommitter, IcebergRestCatalog)> {
        let catalog: Arc<dyn Catalog> = Arc::new(
            RestCatalogBuilder::default()
                .with_storage_factory(Arc::new(LocalFsStorageFactory))
                .load(
                    "fixture",
                    HashMap::from([("uri".to_owned(), self.server.uri())]),
                )
                .await?,
        );
        let candidates = run.map(|run| {
            [REGISTRY, BRIDGE]
                .map(|contract| format!("{}=candidate-{run}", contract.table_name))
                .join(",")
        });
        #[allow(clippy::disallowed_methods, reason = "a catalog of this test's own")]
        let rest = IcebergRestCatalog::new(LakehouseCatalogConfig {
            provider: LakehouseCatalogProvider::R2DataCatalog,
            catalog_uri: self.server.uri(),
            warehouse: "fixture".to_owned(),
            catalog_token: Some("fixture-token".to_owned()),
        })?
        .with_candidates(CandidateBranches::parse(candidates.as_deref())?);
        Ok((
            LakehouseDataCommitter::with_candidates(catalog, rest.clone()),
            rest,
        ))
    }
}

/// Appends batch `batch` to `contract`'s table at `head`, moving [`MARK`] to it.
async fn append(
    committer: &LakehouseDataCommitter,
    contract: &'static LakehouseTableContract,
    batch: &str,
    head: Option<i64>,
) -> anyhow::Result<i64> {
    let account = RowAccount::changing_of(Unit::Keys, contract);
    let outcome = committer
        .append_at_head_recording(
            request(contract, &[batch.to_owned()], &BTreeSet::new(), &account),
            head,
            BTreeMap::from([(MARK.to_owned(), batch.to_owned())]),
        )
        .await?;
    match outcome {
        AppendOutcome::Appended { snapshot, .. } => Ok(snapshot.snapshot_id),
        AppendOutcome::AlreadyIngested => anyhow::bail!("{batch} is new"),
    }
}

fn request<'a>(
    contract: &'static LakehouseTableContract,
    batch: &'a [String],
    ingested: &'a BTreeSet<String>,
    account: &'a RowAccount,
) -> DataAppend<'a> {
    DataAppend {
        table_name: contract.table_name,
        contract,
        files: &[],
        batch,
        already_ingested: ingested,
        summary: BTreeMap::new(),
        account,
    }
}

#[tokio::test]
async fn a_runs_commits_are_read_by_it_alone_until_all_its_tables_are_published(
) -> anyhow::Result<()> {
    let lake = Lake::open().await?;
    let (writer, _) = lake.run(None).await?;
    // One table has rows, the other none: its candidate is made before it has a `main`.
    let main = append(&writer, REGISTRY, "old", None).await?;

    let (committer, rest) = lake.run(Some("1")).await?;
    let first = append(&committer, REGISTRY, "new-1", Some(main)).await?;
    let second = append(&committer, REGISTRY, "new-2", Some(first)).await?;
    let born = append(&committer, BRIDGE, "new-1", None).await?;
    assert_eq!(lake.served.head(REGISTRY, "main"), Some(main));
    assert_eq!(lake.served.head(BRIDGE, "main"), None);
    assert_eq!(lake.served.head(BRIDGE, "candidate-1"), Some(born));
    assert_eq!(lake.served.properties(REGISTRY)[MARK], "old");
    assert!(!lake.served.properties(BRIDGE).contains_key(MARK));

    // The run reads what it wrote; what a current table follows is still what readers read.
    let table = committer.load(REGISTRY.table_name).await?;
    assert_eq!(table.metadata().current_snapshot_id(), Some(second));
    assert_eq!(table.metadata().properties()[MARK], "new-2");
    let published = committer.load_published(REGISTRY.table_name).await?;
    assert_eq!(published.metadata().current_snapshot_id(), Some(main));
    let recorded = rest
        .load_ingested_batch_objects(REGISTRY.table_name)
        .await?
        .unwrap_or_default();
    assert!(recorded.contains("new-1") && recorded.contains("old"));

    let done = rest.publish_candidates().await?;
    assert_eq!(done.len(), 2);
    assert_eq!(lake.served.head(REGISTRY, "main"), Some(second));
    assert_eq!(lake.served.head(BRIDGE, "main"), Some(born));
    for contract in [REGISTRY, BRIDGE] {
        assert_eq!(lake.served.head(contract, "candidate-1"), None);
        let properties = lake.served.properties(contract);
        assert!(properties.keys().all(|key| !key.starts_with("candidate-")));
        assert!(properties.contains_key(MARK));
    }
    assert!(rest.publish_candidates().await?.is_empty(), "asked again");
    Ok(())
}

#[tokio::test]
async fn a_table_another_writer_moved_keeps_every_table_of_the_run_as_it_was() -> anyhow::Result<()>
{
    let lake = Lake::open().await?;
    let (committer, rest) = lake.run(Some("1")).await?;
    append(&committer, REGISTRY, "new", None).await?;
    append(&committer, BRIDGE, "new", None).await?;
    let (writer, _) = lake.run(None).await?;
    let other = append(&writer, BRIDGE, "other", None).await?;

    assert!(rest.publish_candidates().await.is_err());
    assert_eq!(lake.served.head(REGISTRY, "main"), None);
    assert_eq!(lake.served.head(BRIDGE, "main"), Some(other));
    Ok(())
}

#[tokio::test]
async fn a_refused_load_leaves_no_trace_the_next_run_would_take_for_loaded() -> anyhow::Result<()> {
    let lake = Lake::open().await?;
    let (writer, _) = lake.run(None).await?;
    let main = append(&writer, REGISTRY, "old", None).await?;
    let (committer, rest) = lake.run(Some("1")).await?;
    append(&committer, REGISTRY, "refused", Some(main)).await?;
    assert_eq!(
        rest.discard_candidates().await?,
        vec![REGISTRY.table_name.to_string()]
    );
    assert_eq!(lake.served.head(REGISTRY, "main"), Some(main));
    assert_eq!(lake.served.properties(REGISTRY)[MARK], "old");

    // A run that died without a verdict: the next run's first commit starts on main again.
    let (dead, _) = lake.run(Some("2")).await?;
    append(&dead, REGISTRY, "refused", Some(main)).await?;
    let (next, rest) = lake.run(Some("3")).await?;
    let again = append(&next, REGISTRY, "refused", Some(main)).await?;
    assert_eq!(lake.served.head(REGISTRY, "candidate-2"), None);
    assert_eq!(rest.publish_candidates().await?.len(), 1);
    assert_eq!(lake.served.head(REGISTRY, "main"), Some(again));
    Ok(())
}

#[tokio::test]
async fn several_tables_appended_as_one_land_on_their_candidates() -> anyhow::Result<()> {
    let lake = Lake::open().await?;
    let (committer, rest) = lake.run(Some("1")).await?;
    let batch = ["release".to_owned()];
    let ingested = BTreeSet::new();
    let accounts = [REGISTRY, BRIDGE].map(|contract| RowAccount::changing_of(Unit::Keys, contract));
    let requests = [REGISTRY, BRIDGE]
        .into_iter()
        .zip(&accounts)
        .map(|(contract, account)| (request(contract, &batch, &ingested, account), None))
        .collect();
    assert_eq!(committer.append_together(&rest, requests).await?.len(), 2);
    for contract in [REGISTRY, BRIDGE] {
        assert_eq!(lake.served.head(contract, "main"), None);
        assert!(lake.served.head(contract, "candidate-1").is_some());
    }
    Ok(())
}
