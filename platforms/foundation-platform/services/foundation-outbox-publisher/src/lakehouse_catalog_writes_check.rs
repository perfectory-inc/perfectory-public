//! `check-lakehouse-catalog-writes`: this binary's writer path against an Iceberg REST catalog that
//! vends storage credentials, holding no storage key of its own (test T8 of the
//! Lakekeeper dev rig, `infra/aws-lakekeeper` with environment dev, and a step of its upgrade canary).
//!
//! iceberg-rust's own OAuth2 client takes a token with the principal's client credentials, the
//! catalog's `load-table` answer carries a credential for that one table, and `OpenDAL` writes with
//! it. The committer and the REST client the lanes run ([`LakehouseDataCommitter`],
//! [`IcebergRestCatalog`], built as a lane builds it, its own calls carrying the catalog session's
//! authorization) then do to one `_smoke` table what a lane does: create it, append, make and remove a
//! tag. The same append with a wrong static key must fail: a key set beside a vending catalog wins over
//! the vended one (iceberg-catalog-rest 0.11 `load_table`), the trap a lane's static key would set. Then
//! what a lane that checks before it publishes does to two tables, one of them new: append to a branch the
//! append itself makes, and publish both. Then several appends to one table at once: none is lost. Last, what a
//! changed contract does to a table, four times over, the last time back to what it was at first: the reconciler
//! starts its rebuild and gives it its columns, partitioning and order, and the lane's rebuild of it is appended and
//! published. And a table whose contract loses two required columns at once loses them in one commit, with no rebuild.
//!
//! With no client set the catalog is AWS Glue's and the writer is the task's role. It is no rig that goes with
//! the run, so what the check made there it removes.
//!
//! Each printed line is one JSON check. No token, secret or credential is printed. A failed check
//! fails the command.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs::File,
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{bail, ensure, Context};
use arrow_array::{ArrayRef, Int64Array, RecordBatch, StringArray};
use arrow_schema::{DataType, Field, Schema};
use foundation_publisher_core::{
    lakehouse_catalog::{contract_table, table_ident, CatalogSettings},
    lakehouse_data_commit::{
        row_account::WHOLE, AppendOutcome, DataAppend, LakehouseDataCommitter, RowAccount,
        StagedFile, Unit,
    },
    lakehouse_rest_catalog,
};
use foundation_shared_kernel::settings;
use futures_util::future::join_all;
use iceberg::Catalog;
use lakehouse_domain::{
    LakehouseColumn, LakehouseLayer, LakehouseLoadUnit, LakehousePhysicalFormat,
    LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract, LakehouseWriteDistribution,
    TableName,
};
use lakehouse_infrastructure::{
    iceberg_rest_catalog::{rebuild_branch, CandidateBranches, RebuildBranches},
    IcebergRestCatalog, LakehouseCatalogClient, LakehouseCatalogConfig, LakehouseCatalogProvider,
};
use parquet::arrow::{ArrowWriter, PARQUET_FIELD_ID_META_KEY};
use serde_json::{json, Value};

use crate::lakehouse_catalog_reconcile::{brought, rebuild};

const CATALOG_URI_ENV: &str = "LAKEHOUSE_CHECK_CATALOG_URI";
const WAREHOUSE_ENV: &str = "LAKEHOUSE_CHECK_WAREHOUSE";
const TOKEN_URI_ENV: &str = "LAKEHOUSE_CHECK_TOKEN_URI";
const SCOPE_ENV: &str = "LAKEHOUSE_CHECK_SCOPE";
const CLIENT_ID_ENV: &str = "LAKEHOUSE_CHECK_CLIENT_ID";
const CLIENT_SECRET_ENV: &str = "LAKEHOUSE_CHECK_CLIENT_SECRET";
const TABLE_ENV: &str = "LAKEHOUSE_CHECK_TABLE";

/// Storage keys this check runs without: with none set, the vended credential is the only one.
const STATIC_KEYS: &[&str] = &[
    "AWS_ACCESS_KEY_ID",
    "AWS_SECRET_ACCESS_KEY",
    "AWS_SESSION_TOKEN",
    foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_ACCESS_KEY_ID,
    foundation_shared_kernel::settings::names::LAKEHOUSE_WRITER_SECRET_ACCESS_KEY,
    foundation_shared_kernel::settings::names::LAKEHOUSE_READER_ACCESS_KEY_ID,
    foundation_shared_kernel::settings::names::LAKEHOUSE_READER_SECRET_ACCESS_KEY,
];

/// A key pair that names no account: the negative case's static key.
const WRONG_KEY_ID: &str = "W109T8WRONGKEYID0000";
const WRONG_SECRET: &str = "w109-t8-wrong-secret-not-a-key";

const TAG: &str = "w109_t8_tag";
const ROWS: i64 = 3;
/// How many appends are made at once: as many rounds end within iceberg-rust's own retries of a refused commit.
const WRITERS: usize = 4;

/// The columns of the check's table: [`SMOKE`] has the first three, and the contracts it changes to more of them.
const COLUMNS: [LakehouseColumn; 5] = [
    LakehouseColumn {
        name: "id",
        logical_type: "long",
        required: false,
    },
    LakehouseColumn {
        name: "name",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "batch",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "kind",
        logical_type: "string",
        required: false,
    },
    LakehouseColumn {
        name: "note",
        logical_type: "string",
        required: false,
    },
];

/// The check's own table shape: synthetic rows only, created under the `_smoke` name it is given.
pub(crate) const SMOKE: LakehouseTableContract = LakehouseTableContract {
    table_name: lakehouse_domain::CATALOG_WRITES_CHECK_SMOKE,
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Events {
        canonical_reader: None,
    },
    columns: COLUMNS.split_at(3).0,
    partition_spec: &[],
    sort_order: &[],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[],
    load: LakehouseLoadUnit::Derived,
};

/// The table's contract changed: two more columns, its rows divided by batch and in another order.
const DIVIDED: LakehouseTableContract = LakehouseTableContract {
    columns: &COLUMNS,
    partition_spec: &["batch"],
    sort_order: &["name"],
    ..SMOKE
};

/// Changed again: the same column divides the rows by another transform.
const DIVIDED_OTHERWISE: LakehouseTableContract = LakehouseTableContract {
    partition_spec: &["truncate(2, batch)"],
    sort_order: &["name", "note"],
    ..DIVIDED
};

/// And again: a column its rows were in the order of is gone, the last one it was given.
const WITHOUT_NOTE: LakehouseTableContract = LakehouseTableContract {
    columns: COLUMNS.split_at(4).0,
    sort_order: &["name", "id"],
    ..DIVIDED_OTHERWISE
};

/// The table's shape before two columns every row holds a value of leave its contract.
const HELD: LakehouseTableContract = LakehouseTableContract {
    columns: &[
        COLUMNS[0],
        COLUMNS[1],
        COLUMNS[2],
        LakehouseColumn {
            required: true,
            ..COLUMNS[3]
        },
        LakehouseColumn {
            required: true,
            ..COLUMNS[4]
        },
    ],
    ..SMOKE
};

struct Settings {
    catalog_uri: String,
    warehouse: String,
    /// The principal the check writes as. AWS Glue's catalog knows none: it is the task's role that writes.
    client: Option<LakehouseCatalogClient>,
    table: String,
}

impl Settings {
    fn from_env() -> anyhow::Result<Self> {
        let table = settings::required(TABLE_ENV)?;
        ensure!(
            table.ends_with("_smoke") && table.split('.').count() == 2,
            "{TABLE_ENV} must be namespace.<name>_smoke: this check writes synthetic rows only to a smoke table"
        );
        let client = match settings::one(CLIENT_ID_ENV)? {
            Some(client_id) => Some(LakehouseCatalogClient {
                client_id,
                client_secret: settings::required(CLIENT_SECRET_ENV)?,
                token_uri: settings::required(TOKEN_URI_ENV)?,
                scope: settings::required(SCOPE_ENV)?,
            }),
            None => None,
        };
        Ok(Self {
            catalog_uri: settings::required(CATALOG_URI_ENV)?,
            warehouse: settings::required(WAREHOUSE_ENV)?,
            client,
            table,
        })
    }

    /// The settings of a lane at this catalog; `is_set` says which names the environment holds.
    fn lanes(&self, is_set: impl Fn(&str) -> bool) -> anyhow::Result<CatalogSettings> {
        CatalogSettings::checked(
            LakehouseCatalogConfig {
                provider: if self.client.is_some() {
                    LakehouseCatalogProvider::IcebergRest
                } else {
                    LakehouseCatalogProvider::AwsGlue
                },
                catalog_uri: self.catalog_uri.clone(),
                warehouse: self.warehouse.clone(),
                catalog_token: None,
            },
            self.client.clone(),
            is_set,
        )
    }

    async fn open(&self) -> anyhow::Result<Arc<dyn Catalog>> {
        match &self.client {
            Some(client) => lakehouse_rest_catalog::open(self.vended(client)).await,
            None => Ok(self.lanes(is_set)?.open(&[]).await?.0),
        }
    }

    /// iceberg-rust's own catalog properties: its OAuth2 client, and no storage key.
    fn vended(&self, client: &LakehouseCatalogClient) -> HashMap<String, String> {
        [
            ("uri", self.catalog_uri.clone()),
            ("warehouse", self.warehouse.clone()),
            (
                "credential",
                format!("{}:{}", client.client_id, client.client_secret),
            ),
            ("oauth2-server-uri", client.token_uri.clone()),
            ("scope", client.scope.clone()),
            (
                "header.x-iceberg-access-delegation",
                "vended-credentials".to_owned(),
            ),
            // No credential from the environment or instance metadata either: only the vended one.
            ("s3.disable-config-load", "true".to_owned()),
            ("s3.disable-ec2-metadata", "true".to_owned()),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
    }
}

/// Whether the environment holds a name, an unreadable one included.
fn is_set(name: &str) -> bool {
    !matches!(settings::one(name), Ok(None))
}

/// The checks of one run; a failed one fails the command at the end.
#[derive(Default)]
struct Checks {
    failed: Vec<String>,
}

impl Checks {
    fn record(&mut self, name: &str, ok: bool, detail: Value) -> bool {
        println!("{}", json!({"check": name, "ok": ok, "detail": detail}));
        if !ok {
            self.failed.push(name.to_owned());
        }
        ok
    }
}

/// An error's chain as text, cut where a catalog's refusal has said its reason, which comes after the answer's headers:
/// it may name a path or a status, never a secret this check holds (the wrong key pair is a literal of this file).
fn told(error: &anyhow::Error) -> String {
    format!("{error:#}").chars().take(2_000).collect()
}

pub(crate) async fn run() -> anyhow::Result<()> {
    let held: Vec<&str> = STATIC_KEYS
        .iter()
        .copied()
        .filter(|name| is_set(name))
        .collect();
    ensure!(
        held.is_empty(),
        "{held:?} set: this check runs with the vended credential or the task's role only"
    );
    let settings = Settings::from_env()?;
    let mut checks = Checks::default();
    let run_id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let staging = tempfile::tempdir()?;
    let table = contract_table(&settings.table)?;
    let smoke = named(&SMOKE, table);

    let committer = match settings.open().await {
        Ok(catalog) => LakehouseDataCommitter::new(catalog),
        Err(error) => {
            checks.record(
                "open the catalog with no storage key",
                false,
                json!(told(&error)),
            );
            bail!("the catalog did not open");
        }
    };
    let created = committer
        .create_table_if_absent_named(&SMOKE, contract_table(&table)?)
        .await;
    checks.record(
        "create the table (or find it)",
        created.is_ok(),
        json!(created.as_ref().map_err(told)),
    );

    let first = append(
        &committer,
        staging.path(),
        &smoke,
        &format!("t8-{run_id}-1"),
        0,
    )
    .await;
    let Some(first) = checks_snapshot(&mut checks, "append with no storage key", first) else {
        bail!("failed checks: {:?}", checks.failed);
    };

    // The lanes' own client: its refs and prefix carry the catalog session's
    // authorization, never a token of this check's.
    let rest = settings.lanes(is_set)?.rest_catalog().await?;

    let tagged = rest.create_tag(contract_table(&table)?, TAG, first).await;
    checks.record(
        "create_tag",
        tagged.is_ok(),
        json!(tagged.as_ref().map_err(ToString::to_string)),
    );
    let refs = refs_of(&rest, contract_table(&table)?).await?;
    checks.record(
        "the tag names the first snapshot",
        refs.get(TAG) == Some(&(first, "tag".to_owned())),
        json!(refs),
    );

    let second = append(
        &committer,
        staging.path(),
        &smoke,
        &format!("t8-{run_id}-2"),
        ROWS,
    )
    .await;
    let Some(second) = checks_snapshot(&mut checks, "append again", second) else {
        bail!("failed checks: {:?}", checks.failed);
    };
    let untagged = rest.remove_tag(contract_table(&table)?, TAG, first).await;
    checks.record(
        "remove_tag",
        untagged.is_ok(),
        json!(untagged.as_ref().map_err(ToString::to_string)),
    );
    let refs = refs_of(&rest, contract_table(&table)?).await?;
    checks.record(
        "main is the second snapshot and only main is left",
        refs.len() == 1 && refs.get("main") == Some(&(second, "branch".to_owned())),
        json!(refs),
    );

    if let Some(client) = &settings.client {
        let mut wrong = settings.vended(client);
        wrong.insert("s3.access-key-id".to_owned(), WRONG_KEY_ID.to_owned());
        wrong.insert("s3.secret-access-key".to_owned(), WRONG_SECRET.to_owned());
        let refused = match lakehouse_rest_catalog::open(wrong).await {
            Ok(catalog) => append(
                &LakehouseDataCommitter::new(catalog),
                staging.path(),
                &smoke,
                &format!("t8-{run_id}-3"),
                2 * ROWS,
            )
            .await
            .map(|_| ()),
            Err(error) => Err(error),
        };
        checks.record(
            "with a wrong static key set beside the catalog the append fails (the key wins over the vended one)",
            refused.is_err(),
            json!(refused.as_ref().map_err(told).err()),
        );
        let refs = refs_of(&rest, table).await?;
        checks.record(
            "and commits nothing",
            refs.get("main") == Some(&(second, "branch".to_owned())),
            json!(refs),
        );
    }

    let new = contract_table(&format!("silver.t{run_id}_smoke"))?;
    candidates(
        &settings,
        &mut checks,
        &rest,
        staging.path(),
        [table, new],
        run_id,
    )
    .await?;
    at_once(
        &mut checks,
        &committer,
        &rest,
        staging.path(),
        &smoke,
        run_id,
    )
    .await?;
    for (change, contract) in [DIVIDED, DIVIDED_OTHERWISE, WITHOUT_NOTE, SMOKE]
        .iter()
        .enumerate()
    {
        rebuilt(
            &settings,
            &mut checks,
            &rest,
            staging.path(),
            &named(contract, table),
            &format!("t8-{run_id}-{change}"),
        )
        .await?;
    }
    let held = contract_table(&format!("silver.t{run_id}_held_smoke"))?;
    required_taken(&settings, &mut checks, &rest, staging.path(), held, run_id).await?;
    if settings.client.is_none() {
        let catalog = settings.open().await?;
        for made in [table, new, held] {
            let removed = remove(catalog.as_ref(), made).await;
            checks.record(
                "remove what the check made",
                removed.is_ok(),
                json!(removed.as_ref().map_err(told).err()),
            );
        }
    }

    println!("{}", json!({"note": "done", "failed": checks.failed}));
    ensure!(
        checks.failed.is_empty(),
        "failed checks: {:?}",
        checks.failed
    );
    Ok(())
}

/// The candidates of `tables`, made if absent, published (`IcebergRestCatalog::publish_candidates`). A table made here
/// has no `main` until it is published.
async fn candidates(
    settings: &Settings,
    checks: &mut Checks,
    rest: &IcebergRestCatalog,
    staging: &Path,
    tables: [TableName; 2],
    run_id: u128,
) -> anyhow::Result<()> {
    let branch = format!("candidate-{run_id}");
    let branches: Vec<String> = tables
        .iter()
        .map(|table| format!("{table}={branch}"))
        .collect();
    // `rest` reads each table as its readers do, `writer` as the run that writes the candidates.
    let writer = rest
        .clone()
        .with_candidates(CandidateBranches::parse(Some(&branches.join(",")))?);
    let committer = LakehouseDataCommitter::with_candidates(settings.open().await?, writer.clone());
    let batch = format!("t8-{run_id}-candidate");
    let mut heads = Vec::new();
    for table in tables {
        committer
            .create_table_if_absent_named(&SMOKE, table)
            .await?;
        let main = refs_of(rest, table).await?.remove("main");
        let appended = append(&committer, staging, &named(&SMOKE, table), &batch, 3 * ROWS).await;
        let Some(head) =
            checks_snapshot(checks, "append to a candidate the append makes", appended)
        else {
            bail!("failed checks: {:?}", checks.failed);
        };
        let head = (head, "branch".to_owned());
        let refs = refs_of(rest, table).await?;
        checks.record(
            "the candidate is on its branch and main did not move",
            refs.get("main") == main.as_ref() && refs.get(&branch) == Some(&head),
            json!(refs),
        );
        heads.push((table, head));
    }
    let published = writer.publish_candidates().await;
    checks.record(
        "publish_candidates",
        matches!(&published, Ok(published) if published.len() == tables.len()),
        json!(published
            .as_ref()
            .map(Vec::len)
            .map_err(ToString::to_string)),
    );
    for (table, head) in heads {
        let refs = refs_of(rest, table).await?;
        checks.record(
            "the published candidate is main and its branch is gone",
            refs.len() == 1 && refs.get("main") == Some(&head),
            json!(refs),
        );
    }
    Ok(())
}

/// Appends of several runs at once: of those made on one head the catalog takes one, and the others go again on the head
/// that won.
async fn at_once(
    checks: &mut Checks,
    committer: &LakehouseDataCommitter,
    rest: &IcebergRestCatalog,
    staging: &Path,
    contract: &LakehouseTableContract,
    run_id: u128,
) -> anyhow::Result<()> {
    let batches: Vec<String> = (0..WRITERS)
        .map(|writer| format!("t8-{run_id}-at-once-{writer}"))
        .collect();
    let appends: Vec<_> = batches
        .iter()
        .map(|batch| append(committer, staging, contract, batch, 4 * ROWS))
        .collect();
    let mut landed = Vec::new();
    for outcome in join_all(appends).await {
        landed.extend(checks_snapshot(
            checks,
            "append beside other writers",
            outcome,
        ));
    }
    let history = rest.load_main_snapshot_history(contract.table_name).await?;
    let kept = history
        .unwrap_or_default()
        .iter()
        .filter(|snapshot| landed.contains(&snapshot.snapshot_id))
        .count();
    checks.record(
        "every append made at once is in the history of main",
        kept == WRITERS,
        json!({"writers": WRITERS, "kept": kept}),
    );
    Ok(())
}

/// What the table's changed `contract` does to it, rebuild `id`: the reconciler's commits, then the lane's rows on the
/// rebuild's branch and the branch made `main`.
async fn rebuilt(
    settings: &Settings,
    checks: &mut Checks,
    rest: &IcebergRestCatalog,
    staging: &Path,
    contract: &LakehouseTableContract,
    id: &str,
) -> anyhow::Result<()> {
    let table = contract.table_name;
    let branch = rebuild_branch(id);
    let catalog = settings.open().await?;
    let committer = LakehouseDataCommitter::new(Arc::clone(&catalog));
    let live = catalog.load_table(&table_ident(table)?).await?;
    let started = rebuild(rest, &committer, catalog.as_ref(), contract, live, id).await;
    checks.record(
        "start a rebuild on a branch without a row",
        started.is_ok(),
        json!(started.as_ref().map_err(told).err()),
    );
    let live = brought(
        rest,
        catalog.as_ref(),
        contract,
        None,
        Some(&branch),
        started?,
    )
    .await;
    checks.record(
        "give the table its contract's columns, partitioning and order",
        live.is_ok(),
        json!(live.as_ref().map_err(told).err()),
    );
    let live = live?;
    let mut divided = BTreeMap::new();
    let one_each = live
        .metadata()
        .partition_specs_iter()
        .flat_map(|spec| spec.fields())
        .all(|field| {
            let by = (field.source_id, field.transform);
            *divided.entry(field.field_id).or_insert(by) == by
        });
    checks.record(
        "a partition field keeps its id over every partitioning the table had",
        one_each,
        json!(live
            .metadata()
            .partition_specs_iter()
            .map(|spec| spec.fields())
            .collect::<Vec<_>>()),
    );

    let writer = rest
        .clone()
        .with_rebuilds(RebuildBranches::parse(Some(&format!("{table}={branch}")))?);
    let lane = LakehouseDataCommitter::with_candidates(settings.open().await?, writer.clone());
    let appended = append(&lane, staging, contract, id, 5 * ROWS).await;
    let Some(head) = checks_snapshot(checks, "append to a rebuild's branch", appended) else {
        bail!("failed checks: {:?}", checks.failed);
    };
    let published = writer.publish_rebuild(table, &branch).await;
    checks.record(
        "publish_rebuild",
        matches!(&published, Ok(Some(published)) if published.head == head),
        json!(published.as_ref().map_err(ToString::to_string)),
    );
    let refs = refs_of(rest, table).await?;
    checks.record(
        "the rebuild is main and its branch is gone",
        refs.len() == 1 && refs.get("main") == Some(&(head, "branch".to_owned())),
        json!(refs),
    );
    Ok(())
}

/// Two required columns leave the contract of `table` at once: the reconciler takes both in one commit, and the table
/// keeps its rows and takes more of them.
async fn required_taken(
    settings: &Settings,
    checks: &mut Checks,
    rest: &IcebergRestCatalog,
    staging: &Path,
    table: TableName,
    run_id: u128,
) -> anyhow::Result<()> {
    let catalog = settings.open().await?;
    let committer = LakehouseDataCommitter::new(Arc::clone(&catalog));
    committer.create_table_if_absent_named(&HELD, table).await?;
    let batch = format!("t8-{run_id}-held");
    let appended = append(&committer, staging, &named(&HELD, table), &batch, 0).await;
    checks_snapshot(checks, "append to a table with required columns", appended);
    let live = catalog.load_table(&table_ident(table)?).await?;
    let required = live
        .metadata()
        .current_schema()
        .as_struct()
        .fields()
        .iter()
        .filter(|field| field.required)
        .count();

    let contract = named(&SMOKE, table);
    let taken = brought(rest, catalog.as_ref(), &contract, None, None, live).await;
    let (ok, detail) = match &taken {
        Ok(live) => {
            let schemas = live.metadata().schemas_iter().count();
            let left: Vec<&str> = live
                .metadata()
                .current_schema()
                .as_struct()
                .fields()
                .iter()
                .map(|field| field.name.as_str())
                .collect();
            let declared = contract.columns.iter().map(|column| column.name);
            (
                required == 2 && schemas == 2 && declared.eq(left.iter().copied()),
                json!({"required": required, "schemas": schemas, "left": left}),
            )
        }
        Err(error) => (false, json!(told(error))),
    };
    checks.record("take two required columns in one commit", ok, detail);

    let batch = format!("t8-{run_id}-taken");
    let appended = append(&committer, staging, &contract, &batch, ROWS).await;
    checks_snapshot(
        checks,
        "append after its required columns are gone",
        appended,
    );
    Ok(())
}

/// `contract` under the name of the table the check was given.
const fn named(contract: &LakehouseTableContract, table: TableName) -> LakehouseTableContract {
    LakehouseTableContract {
        table_name: table,
        ..*contract
    }
}

/// Takes `table` out of the catalog and its files out of the bucket.
async fn remove(catalog: &dyn Catalog, table: TableName) -> anyhow::Result<()> {
    let ident = table_ident(table)?;
    let made = catalog.load_table(&ident).await?;
    catalog.drop_table(&ident).await?;
    let files = made.metadata().location().trim_end_matches('/');
    made.file_io().delete_prefix(format!("{files}/")).await?;
    Ok(())
}

/// The new snapshot of an append, recorded as a check.
fn checks_snapshot(
    checks: &mut Checks,
    name: &str,
    outcome: anyhow::Result<AppendOutcome>,
) -> Option<i64> {
    match outcome {
        Ok(AppendOutcome::Appended {
            snapshot,
            added_records,
            data_files,
            ..
        }) => {
            checks.record(
                name,
                added_records == u64::try_from(ROWS).unwrap_or(0),
                json!({"snapshot": snapshot.snapshot_id, "rows": added_records, "files": data_files}),
            );
            Some(snapshot.snapshot_id)
        }
        Ok(AppendOutcome::AlreadyIngested) => {
            checks.record(name, false, json!("already ingested"));
            None
        }
        Err(error) => {
            checks.record(name, false, json!(told(&error)));
            None
        }
    }
}

/// One staged file of `ROWS` synthetic rows, appended to `contract`'s table in a batch of its own.
pub(crate) async fn append(
    committer: &LakehouseDataCommitter,
    staging: &Path,
    contract: &LakehouseTableContract,
    batch: &str,
    start: i64,
) -> anyhow::Result<AppendOutcome> {
    let ids: Vec<i64> = (start..start + ROWS).collect();
    let mut fields = Vec::new();
    let mut columns: Vec<ArrayRef> = Vec::new();
    for (index, column) in contract.columns.iter().enumerate() {
        let (kind, values): (DataType, ArrayRef) = match column.name {
            "id" => (DataType::Int64, Arc::new(Int64Array::from(ids.clone()))),
            "batch" => (
                DataType::Utf8,
                Arc::new(StringArray::from(vec![batch; ids.len()])),
            ),
            name => (
                DataType::Utf8,
                Arc::new(StringArray::from_iter_values(
                    ids.iter().map(|id| format!("synthetic-{name}-{id}")),
                )),
            ),
        };
        fields.push(
            Field::new(column.name, kind, true).with_metadata(HashMap::from([(
                PARQUET_FIELD_ID_META_KEY.to_owned(),
                (index + 1).to_string(),
            )])),
        );
        columns.push(values);
    }
    let schema = Arc::new(Schema::new(fields));
    let records = RecordBatch::try_new(Arc::clone(&schema), columns)?;
    let local_path = staging.join(format!("{batch}.parquet"));
    let mut writer = ArrowWriter::try_new(File::create(&local_path)?, schema, None)?;
    writer.write(&records)?;
    writer.close()?;
    let files = [StagedFile {
        local_path,
        name: batch.to_owned(),
    }];
    // The probe's table keeps every row: its synthetic rows are read and kept, none replaced.
    let mut account = RowAccount::changing_of(Unit::Rows, contract);
    account.read(WHOLE, u64::try_from(ROWS)?);
    let batch = [batch.to_owned()];
    let already_ingested = BTreeSet::new();
    committer
        .append(DataAppend {
            table_name: contract.table_name,
            contract,
            files: &files,
            batch: &batch,
            already_ingested: &already_ingested,
            summary: BTreeMap::new(),
            account: &account,
        })
        .await
}

/// The table's refs: name to (snapshot, kind).
async fn refs_of(
    rest: &IcebergRestCatalog,
    table: TableName,
) -> anyhow::Result<BTreeMap<String, (i64, String)>> {
    let refs = rest
        .load_snapshot_refs(table)
        .await?
        .with_context(|| format!("{table} is not in the catalog"))?;
    Ok(refs
        .refs
        .into_iter()
        .map(|(name, reference)| (name, (reference.snapshot_id, reference.kind)))
        .collect())
}

#[cfg(test)]
mod tests {
    use foundation_publisher_core::lakehouse_catalog::CatalogAccess;

    use super::*;

    #[test]
    fn the_check_writes_only_to_a_smoke_table_and_holds_no_storage_key() {
        let client = LakehouseCatalogClient {
            client_id: "client".to_owned(),
            client_secret: "secret".to_owned(),
            token_uri: "https://issuer.invalid/oauth2/token".to_owned(),
            scope: "catalog".to_owned(),
        };
        let settings = Settings {
            catalog_uri: "http://catalog.invalid:8181/catalog".to_owned(),
            warehouse: "warehouse".to_owned(),
            client: Some(client.clone()),
            table: "silver.w109_rust_smoke".to_owned(),
        };
        let properties = settings.vended(&client);
        assert!(
            properties.keys().all(|key| !key.contains("access-key")
                && !key.contains("secret")
                && !key.contains("session-token")),
            "{:?}",
            properties.keys().collect::<Vec<_>>()
        );
        assert_eq!(properties["credential"], "client:secret");
        assert_eq!(properties["s3.disable-config-load"], "true");
    }

    #[test]
    fn without_a_client_the_check_writes_at_aws_glue_as_the_tasks_role() -> anyhow::Result<()> {
        let settings = Settings {
            catalog_uri: "https://glue.xx-fixture-1.amazonaws.com/iceberg".to_owned(),
            warehouse: "000000000000".to_owned(),
            client: None,
            table: SMOKE.table_name.as_str().to_owned(),
        };
        assert!(matches!(
            settings.lanes(|_| false)?.access(),
            CatalogAccess::Role {
                region: "xx-fixture-1"
            }
        ));
        Ok(())
    }
}
