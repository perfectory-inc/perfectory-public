//! A pretend lakehouse for tests: a REST catalog that checks and applies each commit with iceberg-rust's own
//! requirements and updates, and the runs of one lane that write to it.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use anyhow::Context;
use iceberg::{
    io::LocalFsStorageFactory,
    spec::{TableMetadata, TableMetadataBuilder},
    Catalog, CatalogBuilder, TableCreation, TableRequirement, TableUpdate,
};
use iceberg_catalog_rest::RestCatalogBuilder;
use lakehouse_domain::{ComputedCurrentTable, LakehouseTableContract};
use lakehouse_infrastructure::{
    iceberg_rest_catalog::{CandidateBranches, IcebergRestCatalog},
    LakehouseCatalogConfig, LakehouseCatalogProvider,
};
use serde_json::{json, Value};
use wiremock::{matchers::any, Mock, MockServer, Request, Respond, ResponseTemplate};

use super::{
    contract_layout, Answer, AppendOutcome, Appended, CurrentRows, DataAppend,
    LakehouseDataCommitter, RowAccount, TableShape, Unit,
};

pub(crate) type Contract = &'static LakehouseTableContract;

/// The property an append moves to its batch.
pub(crate) const MARK: &str = "foundation.mark";

/// How long the catalog goes on answering commits: the `applied` it still applies, the last of them `lost`, its answer
/// not reaching the writer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Until {
    pub(crate) applied: usize,
    pub(crate) lost: bool,
}

/// The catalog's tables by name, served as Iceberg's REST specification says.
#[derive(Clone, Default)]
pub(crate) struct Served {
    tables: Arc<Mutex<BTreeMap<String, TableMetadata>>>,
    until: Arc<Mutex<Option<Until>>>,
}

impl Served {
    fn tables(&self) -> MutexGuard<'_, BTreeMap<String, TableMetadata>> {
        self.tables.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Takes commits `until` then, all of them for `None`.
    pub(crate) fn answers(&self, until: Option<Until>) {
        *self.until.lock().unwrap_or_else(PoisonError::into_inner) = until;
    }

    /// Whether the next commit is applied, and whether its writer is told.
    fn take_commit(&self) -> (bool, bool) {
        let mut until = self.until.lock().unwrap_or_else(PoisonError::into_inner);
        match until.as_mut() {
            None => (true, true),
            Some(Until { applied: 0, .. }) => (false, false),
            Some(left) => {
                left.applied -= 1;
                (true, !(left.lost && left.applied == 0))
            }
        }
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

    /// `contract`'s table as the catalog holds it.
    pub(crate) fn table(&self, contract: &LakehouseTableContract) -> TableMetadata {
        self.tables()[contract.table_name.as_str()].clone()
    }

    /// The snapshot `branch` of `contract`'s table names.
    pub(crate) fn head(&self, contract: &LakehouseTableContract, branch: &str) -> Option<i64> {
        self.table(contract)
            .snapshot_for_ref(branch)
            .map(|snapshot| snapshot.snapshot_id())
    }

    pub(crate) fn properties(&self, contract: &LakehouseTableContract) -> HashMap<String, String> {
        self.table(contract).properties().clone()
    }

    /// Applies `change` to the table `name`, or none of it.
    pub(crate) fn commit(&self, name: &str, change: &Value) -> anyhow::Result<()> {
        let metadata = self.tables()[name].clone();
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
        let after = builder.build()?.metadata;
        self.tables().insert(name.to_owned(), after);
        Ok(())
    }
}

impl Respond for Served {
    fn respond(&self, request: &Request) -> ResponseTemplate {
        let path: Vec<&str> = request.url.path().trim_matches('/').split('/').collect();
        let (namespace, table) = match path[..] {
            ["v1", "config"] => {
                return ResponseTemplate::new(200)
                    .set_body_json(json!({"overrides": {"prefix": "p"}, "defaults": {}}))
            }
            ["v1", "p", "namespaces", namespace, "tables", table] => (namespace, table),
            _ => return ResponseTemplate::new(404),
        };
        let name = format!("{namespace}.{table}");
        if request.method.as_str() != "GET" {
            let (applies, tells) = self.take_commit();
            let change = serde_json::from_slice(&request.body).unwrap_or_default();
            if let Some(error) = applies.then(|| self.commit(&name, &change).err()).flatten() {
                return ResponseTemplate::new(409).set_body_json(json!({"error": {
                    "message": format!("{error:#}"), "type": "CommitFailedException", "code": 409}}));
            }
            if !tells {
                return ResponseTemplate::new(500);
            }
        }
        ResponseTemplate::new(200).set_body_json(json!({
            "metadata-location": "file:///fixture/current.metadata.json",
            "metadata": self.tables()[&name],
        }))
    }
}

/// The tables of one lane, and those it only reads.
pub(crate) struct Lake {
    pub(crate) served: Served,
    server: MockServer,
    written: Vec<Contract>,
    _warehouse: tempfile::TempDir,
}

impl Lake {
    /// A catalog of the tables of `written`, which a run writes a candidate of, and of `others`.
    pub(crate) async fn open(written: &[Contract], others: &[Contract]) -> anyhow::Result<Self> {
        let warehouse = tempfile::tempdir()?;
        let served = Served::default();
        for contract in written.iter().chain(others) {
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
            written: written.to_vec(),
            _warehouse: warehouse,
        })
    }

    /// A run that writes candidates of the lane's tables as `candidate-<run>`, or `None` for one of another lane, which
    /// writes `main` and reads the lane's tables.
    pub(crate) async fn run(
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
            let pair = |contract: &Contract| format!("{}=candidate-{run}", contract.table_name);
            self.written.iter().map(pair).collect::<Vec<_>>().join(",")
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

/// Appends batch `batch` of one row to `contract`'s table at `head`, moving [`MARK`] to it.
pub(crate) async fn append(
    committer: &LakehouseDataCommitter,
    contract: &LakehouseTableContract,
    batch: &str,
    head: Option<i64>,
) -> anyhow::Result<i64> {
    append_saying(committer, contract, batch, head, &[ONE_ROW]).await
}

/// What a commit of one row says it added: iceberg-rust counts it in the table's total, and no file need hold it.
pub(crate) const ONE_ROW: (&str, &str) = ("added-records", "1");

/// [`append`] of a batch whose commit says `summary`; of no row when that counts none.
pub(crate) async fn append_saying(
    committer: &LakehouseDataCommitter,
    contract: &LakehouseTableContract,
    batch: &str,
    head: Option<i64>,
    summary: &[(&str, &str)],
) -> anyhow::Result<i64> {
    let account = RowAccount::changing_of(Unit::Keys, contract);
    let request = DataAppend {
        table_name: contract.table_name,
        contract,
        files: &[],
        batch: &[batch.to_owned()],
        already_ingested: &BTreeSet::new(),
        summary: summary
            .iter()
            .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
            .collect(),
        account: &account,
    };
    let mark = BTreeMap::from([(MARK.to_owned(), batch.to_owned())]);
    match committer
        .append_at_head_recording(request, head, mark)
        .await?
    {
        AppendOutcome::Appended { snapshot, .. } => Ok(snapshot.snapshot_id),
        AppendOutcome::AlreadyIngested => anyhow::bail!("{batch} is new"),
    }
}

/// Brings `parent`'s current table to its rows, by a commit of one row.
pub(crate) async fn follow(
    committer: &LakehouseDataCommitter,
    parent: Contract,
) -> anyhow::Result<()> {
    let current = parent.current_table().context("it keeps a current table")?;
    committer
        .follow(&OneRow(committer), parent, current, None, &[])
        .await
}

/// A keeper that gives a current table one more row each time its parent's moved.
struct OneRow<'a>(&'a LakehouseDataCommitter);

#[async_trait::async_trait]
impl CurrentRows for OneRow<'_> {
    async fn follow(
        &self,
        _: &LakehouseTableContract,
        current: &LakehouseTableContract,
        head: i64,
        _: Option<&Appended>,
        _: Option<u64>,
    ) -> anyhow::Result<()> {
        let table = self.0.load(current.table_name).await?;
        let stands = table.metadata().current_snapshot_id();
        append(self.0, current, &head.to_string(), stands).await?;
        Ok(())
    }

    async fn compute(
        &self,
        _: &ComputedCurrentTable,
        _: &[(String, i64)],
        _: &str,
        _: &str,
        _: &TableShape,
        _: Option<i64>,
    ) -> anyhow::Result<Answer> {
        anyhow::bail!("no table of a set is computed")
    }
}
