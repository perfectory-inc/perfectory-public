//! `check-lakehouse-catalog-writes`: this binary's writer path against an Iceberg REST catalog that
//! vends storage credentials, holding no storage key of its own (test T8 of the
//! Lakekeeper dev rig, `infra/aws-lakekeeper` with environment dev, and a step of its upgrade canary).
//!
//! iceberg-rust's own OAuth2 client takes a token with the principal's client credentials, the
//! catalog's `load-table` answer carries a credential for that one table, and `OpenDAL` writes with
//! it. The committer and the REST client the lanes run ([`LakehouseDataCommitter`],
//! [`IcebergRestCatalog`], built as a lane builds it, its own calls carrying the catalog session's
//! authorization) then do to one `_smoke` table what a lane does: create it, append (once through
//! the catalog's commit of several tables), make and remove a tag, remove a branch `main` has left
//! behind, publish a load branch. The same append with a wrong static key must fail: a key set beside a
//! vending catalog wins over the vended one (iceberg-catalog-rest 0.11 `load_table`), the trap a lane's
//! static key would set. Last, what a lane that checks before it publishes does to two tables, one of
//! them new: append to a branch the append itself makes, and publish both in one commit.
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
    lakehouse_catalog::{contract_table, CatalogSettings},
    lakehouse_data_commit::{
        row_account::WHOLE, AppendOutcome, DataAppend, LakehouseDataCommitter, RowAccount,
        StagedFile, Unit,
    },
    lakehouse_rest_catalog,
};
use foundation_shared_kernel::settings;
use lakehouse_domain::{
    LakehouseColumn, LakehouseLayer, LakehouseLoadUnit, LakehousePhysicalFormat,
    LakehouseRowVersions, LakehouseServingRole, LakehouseTableContract, LakehouseWriteDistribution,
    TableName,
};
use lakehouse_infrastructure::{
    iceberg_rest_catalog::CandidateBranches, IcebergRestCatalog, LakehouseCatalogClient,
    LakehouseCatalogConfig, LakehouseCatalogProvider,
};
use parquet::arrow::{ArrowWriter, PARQUET_FIELD_ID_META_KEY};
use serde_json::{json, Value};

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
const STALE_BRANCH: &str = "w109_t8_stale";
const LOAD_BRANCH: &str = "w109_t8_load";
const ROWS: i64 = 3;

const COLUMNS: &[LakehouseColumn] = &[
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
];

/// The check's own table shape: synthetic rows only, created under the `_smoke` name it is given.
const SMOKE: LakehouseTableContract = LakehouseTableContract {
    table_name: lakehouse_domain::CATALOG_WRITES_CHECK_SMOKE,
    layer: LakehouseLayer::Silver,
    physical_format: LakehousePhysicalFormat::Parquet,
    serving_role: LakehouseServingRole::Canonical,
    current_row_predicate: None,
    row_versions: LakehouseRowVersions::Events {
        canonical_reader: None,
    },
    columns: COLUMNS,
    partition_spec: &[],
    sort_order: &[],
    write_distribution: LakehouseWriteDistribution::Hash,
    quality_gates: &[],
    load: LakehouseLoadUnit::Derived,
};

struct Settings {
    catalog_uri: String,
    warehouse: String,
    token_uri: String,
    scope: String,
    client_id: String,
    client_secret: String,
    table: String,
}

impl Settings {
    fn from_env() -> anyhow::Result<Self> {
        let table = settings::required(TABLE_ENV)?;
        ensure!(
            table.ends_with("_smoke") && table.split('.').count() == 2,
            "{TABLE_ENV} must be namespace.<name>_smoke: this check writes synthetic rows only to a smoke table"
        );
        Ok(Self {
            catalog_uri: settings::required(CATALOG_URI_ENV)?,
            warehouse: settings::required(WAREHOUSE_ENV)?,
            token_uri: settings::required(TOKEN_URI_ENV)?,
            scope: settings::required(SCOPE_ENV)?,
            client_id: settings::required(CLIENT_ID_ENV)?,
            client_secret: settings::required(CLIENT_SECRET_ENV)?,
            table,
        })
    }

    /// iceberg-rust's own catalog properties: its OAuth2 client, and no storage key.
    fn vended(&self) -> HashMap<String, String> {
        [
            ("uri", self.catalog_uri.clone()),
            ("warehouse", self.warehouse.clone()),
            (
                "credential",
                format!("{}:{}", self.client_id, self.client_secret),
            ),
            ("oauth2-server-uri", self.token_uri.clone()),
            ("scope", self.scope.clone()),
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

/// An error's chain as text, cut short: it may name a path or a status, never a secret this check
/// holds (the wrong key pair is a literal of this file).
fn told(error: &anyhow::Error) -> String {
    format!("{error:#}").chars().take(300).collect()
}

pub(crate) async fn run() -> anyhow::Result<()> {
    let held: Vec<&str> = STATIC_KEYS
        .iter()
        .copied()
        .filter(|name| !matches!(settings::one(name), Ok(None)))
        .collect();
    ensure!(
        held.is_empty(),
        "{held:?} set: this check runs with the vended credential only"
    );
    let settings = Settings::from_env()?;
    let mut checks = Checks::default();
    let run_id = SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let staging = tempfile::tempdir()?;
    let table = contract_table(&settings.table)?;

    let committer = match lakehouse_rest_catalog::open(settings.vended()).await {
        Ok(catalog) => LakehouseDataCommitter::new(catalog),
        Err(error) => {
            checks.record(
                "open the catalog with client credentials and no storage key",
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
        contract_table(&table)?,
        &format!("t8-{run_id}-1"),
        0,
        None,
    )
    .await;
    let Some(first) = checks_snapshot(&mut checks, "append through the vended credential", first)
    else {
        bail!("failed checks: {:?}", checks.failed);
    };

    // The lanes' own client: its refs and prefix carry the catalog session's
    // authorization, never a token of this check's.
    let rest = CatalogSettings::checked(
        LakehouseCatalogConfig {
            provider: LakehouseCatalogProvider::IcebergRest,
            catalog_uri: settings.catalog_uri.clone(),
            warehouse: settings.warehouse.clone(),
            catalog_token: None,
        },
        Some(LakehouseCatalogClient {
            client_id: settings.client_id.clone(),
            client_secret: settings.client_secret.clone(),
            token_uri: settings.token_uri.clone(),
            scope: settings.scope.clone(),
        }),
        |name| !matches!(settings::one(name), Ok(None)),
    )?
    .rest_catalog()
    .await?;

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

    let made = rest
        .create_branch(contract_table(&table)?, STALE_BRANCH, first)
        .await;
    checks.record(
        "create_branch",
        made.is_ok(),
        json!(made.as_ref().map_err(ToString::to_string)),
    );
    let second = append(
        &committer,
        staging.path(),
        contract_table(&table)?,
        &format!("t8-{run_id}-2"),
        ROWS,
        Some((&rest, first)),
    )
    .await;
    let Some(second) = checks_snapshot(
        &mut checks,
        "append again in the commit of several tables: main leaves the branch",
        second,
    ) else {
        bail!("failed checks: {:?}", checks.failed);
    };
    let removed = rest
        .remove_stale_branch(contract_table(&table)?, STALE_BRANCH)
        .await;
    checks.record(
        "remove_stale_branch removes a branch main has left",
        matches!(removed, Ok(true)),
        json!(removed.as_ref().map_err(ToString::to_string)),
    );

    let made = rest
        .create_branch(contract_table(&table)?, LOAD_BRANCH, second)
        .await;
    checks.record(
        "create_branch: a load branch",
        made.is_ok(),
        json!(made.as_ref().map_err(ToString::to_string)),
    );
    let published = rest
        .publish_branch(contract_table(&table)?, LOAD_BRANCH)
        .await;
    checks.record(
        "publish_branch",
        matches!(published, Ok(head) if head == second),
        json!(published.as_ref().map_err(ToString::to_string)),
    );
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

    let mut wrong = settings.vended();
    wrong.insert("s3.access-key-id".to_owned(), WRONG_KEY_ID.to_owned());
    wrong.insert("s3.secret-access-key".to_owned(), WRONG_SECRET.to_owned());
    let refused = match lakehouse_rest_catalog::open(wrong).await {
        Ok(catalog) => append(
            &LakehouseDataCommitter::new(catalog),
            staging.path(),
            contract_table(&table)?,
            &format!("t8-{run_id}-3"),
            2 * ROWS,
            None,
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

    candidates(&settings, &mut checks, &rest, staging.path(), table, run_id).await?;

    println!("{}", json!({"note": "done", "failed": checks.failed}));
    ensure!(
        checks.failed.is_empty(),
        "failed checks: {:?}",
        checks.failed
    );
    Ok(())
}

/// Two tables' candidates (`IcebergRestCatalog::publish_candidates`): `table`, which has a `main`, and
/// one made here, which has none until it is published.
async fn candidates(
    settings: &Settings,
    checks: &mut Checks,
    rest: &IcebergRestCatalog,
    staging: &Path,
    table: TableName,
    run_id: u128,
) -> anyhow::Result<()> {
    let main = refs_of(rest, table).await?.remove("main");
    let new = contract_table(&format!("silver.t{run_id}_smoke"))?;
    let branch = format!("candidate-{run_id}");
    // `rest` reads each table as its readers do, `writer` as the run that writes the candidates.
    let writer = rest
        .clone()
        .with_candidates(CandidateBranches::parse(Some(&format!(
            "{table}={branch},{new}={branch}"
        )))?);
    let committer = LakehouseDataCommitter::with_candidates(
        lakehouse_rest_catalog::open(settings.vended()).await?,
        writer.clone(),
    );
    committer.create_table_if_absent_named(&SMOKE, new).await?;
    let batch = format!("t8-{run_id}-candidate");
    let mut heads = Vec::new();
    for (of, name) in [
        (table, "append to a candidate the append makes"),
        (new, "append to the candidate of a table without a main"),
    ] {
        let appended = append(&committer, staging, of, &batch, 3 * ROWS, None).await;
        let Some(head) = checks_snapshot(checks, name, appended) else {
            bail!("failed checks: {:?}", checks.failed);
        };
        heads.push((of, (head, "branch".to_owned())));
    }
    let (old_refs, new_refs) = (refs_of(rest, table).await?, refs_of(rest, new).await?);
    checks.record(
        "the candidates are on their branch and no main moved",
        old_refs.get("main") == main.as_ref()
            && !new_refs.contains_key("main")
            && old_refs.get(&branch) == Some(&heads[0].1)
            && new_refs.get(&branch) == Some(&heads[1].1),
        json!([old_refs, new_refs]),
    );
    let published = writer.publish_candidates().await;
    checks.record(
        "publish_candidates: both tables in one commit",
        matches!(&published, Ok(tables) if tables.len() == 2),
        json!(published
            .as_ref()
            .map(Vec::len)
            .map_err(ToString::to_string)),
    );
    for (of, head) in heads {
        let refs = refs_of(rest, of).await?;
        checks.record(
            "the published candidate is main and its branch is gone",
            refs.len() == 1 && refs.get("main") == Some(&head),
            json!(refs),
        );
    }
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

/// One staged file of `ROWS` synthetic rows, appended in a batch of its own; `together`: through the
/// catalog's commit of several tables, on that head (`LakehouseDataCommitter::append_together`).
async fn append(
    committer: &LakehouseDataCommitter,
    staging: &Path,
    table: TableName,
    batch: &str,
    start: i64,
    together: Option<(&IcebergRestCatalog, i64)>,
) -> anyhow::Result<AppendOutcome> {
    let field = |id: i32, name: &str, kind: DataType| {
        Field::new(name, kind, true).with_metadata(HashMap::from([(
            PARQUET_FIELD_ID_META_KEY.to_owned(),
            id.to_string(),
        )]))
    };
    let schema = Arc::new(Schema::new(vec![
        field(1, "id", DataType::Int64),
        field(2, "name", DataType::Utf8),
        field(3, "batch", DataType::Utf8),
    ]));
    let ids: Vec<i64> = (start..start + ROWS).collect();
    let names: Vec<String> = ids.iter().map(|id| format!("synthetic-{id}")).collect();
    let columns: Vec<ArrayRef> = vec![
        Arc::new(Int64Array::from(ids.clone())),
        Arc::new(StringArray::from(names)),
        Arc::new(StringArray::from(vec![batch; ids.len()])),
    ];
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
    let mut account = RowAccount::changing_of(Unit::Rows, &SMOKE);
    account.read(WHOLE, u64::try_from(ROWS)?);
    let batch = [batch.to_owned()];
    let already_ingested = BTreeSet::new();
    let request = DataAppend {
        table_name: table,
        contract: &SMOKE,
        files: &files,
        batch: &batch,
        already_ingested: &already_ingested,
        summary: BTreeMap::new(),
        account: &account,
    };
    let Some((rest, head)) = together else {
        return committer.append(request).await;
    };
    committer
        .append_together(rest, vec![(request, Some(head))])
        .await?
        .pop()
        .context("one append has one outcome")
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
    use super::*;

    #[test]
    fn the_check_writes_only_to_a_smoke_table_and_holds_no_storage_key() {
        let settings = Settings {
            catalog_uri: "http://catalog.invalid:8181/catalog".to_owned(),
            warehouse: "warehouse".to_owned(),
            token_uri: "https://issuer.invalid/oauth2/token".to_owned(),
            scope: "catalog".to_owned(),
            client_id: "client".to_owned(),
            client_secret: "secret".to_owned(),
            table: "silver.w109_rust_smoke".to_owned(),
        };
        let properties = settings.vended();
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
}
