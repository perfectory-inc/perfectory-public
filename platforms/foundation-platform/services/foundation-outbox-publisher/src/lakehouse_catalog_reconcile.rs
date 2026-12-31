//! `reconcile-lakehouse-catalog`: the lakehouse catalog's reconciler
//! (P8, A4, A6), run as the operator by `infra/aws-lakekeeper` (`reconciler.tf`). `reconcile-lakehouse-tables` does the
//! tables' part of it alone (4, the contracts' changes, the release marks, and 8) where the namespaces and rights are not
//! the catalog's own: at AWS Glue the fixed layer makes the databases, and a run is known by its task's role
//! (`infra/aws/lakehouse-tables.tf`). It makes what the declaration names:
//!
//! 1. bootstraps Lakekeeper once (the operator becomes its admin);
//! 2. makes the warehouse, handing Lakekeeper the R2 credential, or checks the one there;
//! 3. makes the declared namespaces;
//! 4. makes the declared tables from their Rust table contracts, and sets on each the table
//!    properties every declared table holds: its retention and target file size, which Iceberg's
//!    own maintenance reads (`lakehouse-maintenance.contract.json` `aws.table_properties`);
//! 5. registers each lane's principal and grants it what the declaration says on each table, and
//!    takes back from a declared lane a grant its declaration no longer holds: a lane that stops
//!    reading or writing a table loses it in the deploy that says so (W136, 2026-12-15: two lanes
//!    whose host twins left kept a select they no longer declared, and the deploy failed on it).
//!    Every lane also holds [`WAREHOUSE_GRANT`] on the warehouse, by rule, not by declaration;
//! 6. brings back a declared table that is gone but still held by the warehouse's soft deletion
//!    (Lakekeeper's undrop, the newest dropped table of that name) instead of making it again empty:
//!    a drop is undone by the next apply, with its rows and snapshots;
//! 7. protects every declared table of a protected namespace (the environment contract's
//!    `reconciler.protected_namespaces`) with Lakekeeper's own table protection, so a drop through
//!    the catalog is refused until someone takes the protection off on purpose (upstream concepts
//!    "Protection"; `force` would bypass it and also skip the soft deletion, so nothing here uses it).
//!
//! It brings a declared table to a changed contract in the deploy that carries the contract
//! (2026-12-10 addenda): it adds the optional columns the contract declares, each at its declared
//! place (Iceberg schema evolution: a new schema of the same field ids and new ones for the added
//! columns, no row rewritten); a table whose head, or whose rebuild's, was written under an older schema then gets
//! that head's rows again under the current one (`reshape_start`, a snapshot of the same manifests that
//! readers take for a compaction), since `DuckDB` reads a pinned snapshot under its own schema; it gives the
//! table the partitioning and order the contract declares, which what is written from then on takes; and
//! it starts the rebuild of a table whose declared rebuild (the environment contract's
//! `reconciler.rebuild`) it was not made under: on a branch of the same table, `main` left as
//! readers read it (2026-12-15 addendum 5). The lane that writes it loads the branch from Bronze
//! (the rebuild's id is in its asset's code version, `collect_lane.code_version`) and publishes it
//! when its contract passes. CI refuses any other change of a declared table's columns
//! (`scripts/ci/lakekeeper-migration-check.py`).
//!
//! Once every table stands, each set of tables gets its release mark where the tables stand (`table_release::settle`), so
//! a table just made is born with one, naming no rows, and its readers read none until its lane's first run is whole.
//!
//! 8. drops, its protection taken off first and its files purged, a table the declaration retires (the environment contract's
//!    `reconciler.retired`): a table nothing writes or reads any more leaves the catalog in the
//!    deploy that stops declaring it, and is never drift. AWS Glue leaves its files where they are. A tag no rule makes any
//!    more (`lakehouse-maintenance.contract.json` `snapshot_expiry.reader_pins.retired`) comes off every table the same way.
//!
//! 9. in `fail` mode takes back every grant of a principal the declaration does not hold, and logs them as
//!    [`TAKEN_BACK`], which an alarm tells: a lane's client goes in the deploy that stops declaring the lane, its
//!    grants stay in Lakekeeper until taken back, and a grant made by hand is no one's either. However many such
//!    principals there are: their clients are gone before it runs, and a lane declared again gets a new one, so a
//!    grant left to them would serve nobody.
//!
//! It removes nothing else. What it would have to remove or change is drift: a namespace or table
//! the declaration does not hold, a grant it did not take back (step 9), a declared table whose schema is not its contract's or
//! that holds a declared property at another value, a
//! warehouse whose profile is not the declaration's (its key prefix cannot change). Drift fails
//! the run in `fail` mode (prod) and is only printed in `report` mode (dev, whose probes make
//! tables of their own).
//!
//! Each printed line is one JSON record. No token, secret or credential is printed.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    sync::Arc,
};

use anyhow::{bail, ensure, Context};
use foundation_publisher_core::{
    lakehouse_catalog::CatalogSettings,
    lakehouse_data_commit::{contract_layout, relaid, reshape_start, LakehouseDataCommitter},
    lakehouse_rest_catalog,
    table_release::{self, Settled},
};
use foundation_shared_kernel::settings;
use iceberg::{
    spec::{NestedField, NestedFieldRef, Schema, MAIN_BRANCH},
    table::Table,
    transaction::{ApplyTransactionAction, Transaction},
    Catalog, NamespaceIdent, TableIdent,
};
use lakehouse_domain::naming::naming_registry;
use lakehouse_domain::{
    current_tables, industrial_complex_lakehouse_contract_by_table_name, released_with,
    LakehouseTableContract, TableName,
};
use lakehouse_infrastructure::iceberg_rest_catalog::{
    rebuild_branch, IcebergSnapshotRefs, Reshape, TableChange, REBUILD_MARK,
};
use lakehouse_infrastructure::{
    AllowedTables, IcebergRestCatalog, LakehouseCatalogClient, LakehouseCatalogConfig,
    LakehouseCatalogProvider,
};
use reqwest::{Method, StatusCode};
use serde::Deserialize;
use serde_json::{json, Value};

const CATALOG_URL_ENV: &str = "LAKEHOUSE_RECONCILE_CATALOG_URL";
const TOKEN_URI_ENV: &str = "LAKEHOUSE_RECONCILE_TOKEN_URI";
const SCOPE_ENV: &str = "LAKEHOUSE_RECONCILE_SCOPE";
const CLIENT_ID_ENV: &str = "LAKEHOUSE_RECONCILE_CLIENT_ID";
const CLIENT_SECRET_ENV: &str = "LAKEHOUSE_RECONCILE_CLIENT_SECRET";
const DECLARATION_ENV: &str = "LAKEHOUSE_RECONCILE_DECLARATION";
const R2_CREDENTIAL_ENV: &str = "LAKEHOUSE_RECONCILE_R2_CREDENTIAL";
const MAINTENANCE_CONTRACT: &str =
    include_str!("../../../contracts/lakehouse/lakehouse-maintenance.contract.json");
/// The table property naming the declared rebuild a table was made under.
const REBUILD_PROPERTY: &str = REBUILD_MARK;

/// What the catalog holds: the environment contract's warehouse and reconciler blocks, with the
/// lanes named by their Lakekeeper user ids (`oidc~<client id>`).
#[derive(Debug, Deserialize)]
struct Declaration {
    warehouse: Warehouse,
    tables: Vec<String>,
    lanes: BTreeMap<String, BTreeMap<String, Vec<String>>>,
    operator: String,
    drift: DriftMode,
    /// {table: id} of the declared rebuilds: a table not made under its id is made again.
    #[serde(default)]
    rebuild: BTreeMap<String, String>,
    /// {table: {old name: new name}} of the columns the reconciler renames, in the table's current table too.
    #[serde(default)]
    renamed: BTreeMap<String, BTreeMap<String, String>>,
    /// The namespaces whose declared tables Lakekeeper protects from a drop.
    #[serde(default)]
    protected_namespaces: Vec<String>,
    /// The tables no longer declared that the reconciler drops, with their files.
    #[serde(default)]
    retired: Vec<String>,
}

impl Declaration {
    /// The columns `table`, or the table whose current table it is, gives another name.
    fn renames(&self, table: &str) -> Option<&BTreeMap<String, String>> {
        self.renamed
            .get(table.strip_suffix("__current").unwrap_or(table))
    }

    /// Whether `table` (`<namespace>.<name>`) is in a protected namespace.
    fn protects(&self, table: &str) -> bool {
        table.split_once('.').is_some_and(|(namespace, _)| {
            self.protected_namespaces
                .iter()
                .any(|protected| protected == namespace)
        })
    }
}

#[derive(Debug, Deserialize)]
struct Warehouse {
    bucket: String,
    region: String,
    key_prefix: String,
    layout: Value,
    delete_profile: Value,
    namespaces: Vec<String>,
}

#[derive(Debug, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "lowercase")]
enum DriftMode {
    Fail,
    Report,
}

/// The namespaces a table is retired from, and of which one only when it holds no row: Silver holds what was read
/// from Bronze, so a table no lane ever filled may go and one with rows never does.
const RETIRED_FROM: [&str; 2] = ["gold.", EMPTY_ONLY];
const EMPTY_ONLY: &str = "silver.";

/// Whether the reconciler takes `table`, which the declaration does not hold and whose newest snapshot counts `rows`
/// (`None`: it says no count), out of the catalog: only by its name.
fn retires(declaration: &Declaration, table: &str, rows: Option<u64>) -> bool {
    declaration.retired.iter().any(|name| name == table)
        && RETIRED_FROM.iter().any(|from| table.starts_with(from))
        && (!table.starts_with(EMPTY_ONLY) || rows == Some(0))
}

/// The rows a table's head counts: none without a snapshot, `None` when the snapshot does not say.
fn rows_held(metadata: &iceberg::spec::TableMetadata) -> Option<u64> {
    metadata.current_snapshot().map_or(Some(0), |head| {
        head.summary()
            .additional_properties
            .get("total-records")?
            .parse()
            .ok()
    })
}

/// Lakekeeper's own protection of a table, read and set at one path.
fn protection_path(warehouse_id: &str, table_id: &str) -> String {
    format!("/management/v1/warehouse/{warehouse_id}/table/{table_id}/protection")
}

/// Drops retired table `namespace.name` through the catalog with its files (`purgeRequested`: without it
/// Lakekeeper never deletes them, and the soft deletion keeps them for its expiry either way).
/// `protection` is the path of the table's own protection, taken off first: Lakekeeper refuses the drop of a
/// protected table, and the declaration that retires it is the purpose. A run cut between the two leaves the table in
/// the catalog, so the next run finds it and does both again.
async fn drop_retired(
    api: &Management,
    bucket: &str,
    namespace: &str,
    name: &str,
    protection: &str,
) -> anyhow::Result<()> {
    api.call(
        Method::POST,
        protection,
        Some(&json!({"protected": false})),
        OK,
    )
    .await
    .with_context(|| format!("failed to take the protection off the retired {namespace}.{name}"))?;
    let config = api
        .call(
            Method::GET,
            &format!("/catalog/v1/config?warehouse={bucket}"),
            None,
            OK,
        )
        .await?;
    let prefix = config["overrides"]["prefix"]
        .as_str()
        .or_else(|| config["defaults"]["prefix"].as_str())
        .context("the catalog config names no prefix")?;
    api.call(
        Method::DELETE,
        &format!("/catalog/v1/{prefix}/namespaces/{namespace}/tables/{name}?purgeRequested=true"),
        None,
        DONE,
    )
    .await
    .with_context(|| format!("failed to drop the retired {namespace}.{name}"))?;
    Ok(())
}

/// A soft-deleted tabular of the warehouse (`GET /management/v1/warehouse/{id}/deleted-tabulars`).
#[derive(Debug, Deserialize)]
struct Deleted {
    id: String,
    name: String,
    namespace: Vec<String>,
    typ: String,
    #[serde(rename = "deleted-at")]
    deleted_at: chrono::DateTime<chrono::Utc>,
}

/// The newest soft-deleted table of each `<namespace>.<name>`: what an undrop brings back.
fn newest_deleted(listed: Vec<Deleted>) -> BTreeMap<String, Deleted> {
    let mut newest: BTreeMap<String, Deleted> = BTreeMap::new();
    for item in listed.into_iter().filter(|item| item.typ == "table") {
        let table = format!("{}.{}", item.namespace.join("."), item.name);
        if newest
            .get(&table)
            .is_none_or(|kept| kept.deleted_at < item.deleted_at)
        {
            newest.insert(table, item);
        }
    }
    newest
}

/// Every soft-deleted tabular of the warehouse, page by page.
async fn deleted_tabulars(api: &Management, warehouse_id: &str) -> anyhow::Result<Vec<Deleted>> {
    let mut listed = Vec::new();
    let mut token: Option<String> = None;
    loop {
        let mut path = format!("/management/v1/warehouse/{warehouse_id}/deleted-tabulars");
        if let Some(token) = &token {
            path.push_str("?pageToken=");
            path.push_str(token);
        }
        let page = api.call(Method::GET, &path, None, OK).await?;
        let tabulars: Vec<Deleted> = serde_json::from_value(page["tabulars"].clone())
            .context("the deleted tabulars' answer is not a list of them")?;
        let empty = tabulars.is_empty();
        listed.extend(tabulars);
        match page["next-page-token"].as_str() {
            Some(next) if !next.is_empty() && !empty && token.as_deref() != Some(next) => {
                token = Some(next.to_owned());
            }
            _ => return Ok(listed),
        }
    }
}

/// A lane's grant on one table, or on the warehouse: (privilege, Lakekeeper user id).
type Grant = (String, String);

/// What every declared lane holds on the warehouse itself.
///
/// A principal with grants on tables alone makes `OpenFGA` walk every table of the warehouse to
/// answer whether it may see the warehouse, which each `GET /config` asks (lakekeeper#2292): about
/// 1,600 database queries a connection at 297 tables, past the 3-second deadline with eight lanes
/// connecting at once. `describe` answers from one tuple. It shows every table's metadata and
/// neither reads nor writes one: Lakekeeper hands out a table's storage credential only to a holder
/// of `select` or `write` (the canary's `lake-describe-only`).
const WAREHOUSE_GRANT: &str = "describe";

/// The Lakekeeper grant a declared privilege is: `select` and `write` are Lakekeeper's own; `pin`, a
/// table a lane tags but does not load (a by-PNU bake pins the Gold snapshot it serves), is `write`,
/// because a tag is a table commit and Lakekeeper has no narrower grant that commits (select < write
/// < modify); `mark`, a table a lane reads for the release mark of one it loads, is `select`. The
/// declaration keeps `pin` and `mark` apart so that what reads its `write` as "the lane that loads the
/// table" and its `select` as "the inputs of the lane" (the AWS Dagster code) takes neither for one.
fn lakekeeper_grant(privilege: &str) -> &str {
    match privilege {
        "pin" => "write",
        "mark" => "select",
        own => own,
    }
}

/// The table properties every declared table holds.
///
/// `lakehouse-maintenance.contract.json` `aws.table_properties`: the retention Iceberg's
/// `expire_snapshots` reads and the target size its `rewrite_data_files` reads.
fn declared_properties() -> anyhow::Result<BTreeMap<String, String>> {
    let contract: Value = serde_json::from_str(MAINTENANCE_CONTRACT)
        .context("lakehouse-maintenance.contract.json is not valid")?;
    serde_json::from_value(contract["aws"]["table_properties"].clone())
        .context("lakehouse-maintenance.contract.json names no aws.table_properties")
}

/// How the names begin of the tags no rule makes any more
/// (`lakehouse-maintenance.contract.json` `snapshot_expiry.reader_pins.retired`).
fn retired_tags() -> anyhow::Result<Vec<String>> {
    let contract: Value = serde_json::from_str(MAINTENANCE_CONTRACT)
        .context("lakehouse-maintenance.contract.json is not valid")?;
    serde_json::from_value(contract["snapshot_expiry"]["reader_pins"]["retired"].clone())
        .context("lakehouse-maintenance.contract.json names no reader_pins.retired")
}

/// The retired tags a table holds, and the commit that takes them off, each only while it names the snapshot it names
/// now; `None` when it holds none.
fn untagged(
    table: TableName,
    refs: &IcebergSnapshotRefs,
    retired: &[String],
) -> Option<(Vec<String>, TableChange)> {
    let held: Vec<_> = refs
        .refs
        .iter()
        .filter(|(name, at)| {
            at.kind == "tag"
                && retired
                    .iter()
                    .any(|begins| name.starts_with(begins.as_str()))
        })
        .collect();
    (!held.is_empty()).then(|| {
        (
            held.iter().map(|(name, _)| (*name).clone()).collect(),
            TableChange {
                table,
                requirements: held
                    .iter()
                    .map(|(name, at)| {
                        json!({"type": "assert-ref-snapshot-id", "ref": name, "snapshot-id": at.snapshot_id})
                    })
                    .collect(),
                updates: held
                    .iter()
                    .map(|(name, _)| json!({"action": "remove-snapshot-ref", "ref-name": name}))
                    .collect(),
            },
        )
    })
}

/// How a current table's changes are written: merge-on-read, the only mode
/// duckdb-iceberg writes (its `DELETE`, `UPDATE` and `MERGE INTO` leave positional delete files
/// and refuse a copy-on-write table).
const CURRENT_TABLE_MODES: [(&str, &str); 3] = [
    ("write.delete.mode", "merge-on-read"),
    ("write.update.mode", "merge-on-read"),
    ("write.merge.mode", "merge-on-read"),
];

/// The properties `contract`'s table is declared with: every table's, and a current table's write
/// modes ([`CURRENT_TABLE_MODES`]).
fn table_properties(
    declared: &BTreeMap<String, String>,
    contract: &LakehouseTableContract,
) -> BTreeMap<String, String> {
    let mut properties = declared.clone();
    if current_tables()
        .iter()
        .any(|current| current.table_name == contract.table_name)
    {
        properties.extend(
            CURRENT_TABLE_MODES
                .iter()
                .map(|(key, value)| ((*key).to_owned(), (*value).to_owned())),
        );
    }
    properties
}

/// The declared properties a live table lacks (to set) and the ones it holds at another value
/// (drift).
fn property_changes(
    live: &HashMap<String, String>,
    declared: &BTreeMap<String, String>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let mut missing = BTreeMap::new();
    let mut drift = Vec::new();
    for (key, value) in declared {
        match live.get(key) {
            None => {
                missing.insert(key.clone(), value.clone());
            }
            Some(held) if held != value => {
                drift.push(format!("property {key} is {held}, declared {value}"));
            }
            Some(_) => {}
        }
    }
    (missing, drift)
}

/// The declared tables' contracts, refusing a declaration that names a table with no contract, a
/// table outside the declared namespaces, or a grant on a table it does not declare.
fn validate(declaration: &Declaration) -> anyhow::Result<Vec<&'static LakehouseTableContract>> {
    let mut declared = Vec::with_capacity(declaration.tables.len());
    for table in &declaration.tables {
        let namespace = table.split_once('.').map(|(namespace, _)| namespace);
        ensure!(
            namespace.is_some_and(|namespace| declaration
                .warehouse
                .namespaces
                .iter()
                .any(|declared| declared == namespace)),
            "{table}: not in a declared namespace {:?}",
            declaration.warehouse.namespaces
        );
        // A current table (`<table>__current`) is its parent's contract under the
        // companion name: the one lookup answers both.
        let contract = industrial_complex_lakehouse_contract_by_table_name(table)
            .with_context(|| format!("{table}: no table contract declares it"))?;
        // G3: the reconciler is the only creator, so a name outside the rules is
        // never created, an old name on the rename work list included: a switched table takes its
        // final name. Prevents the smoke tables production held in its catalog namespaces (F10).
        naming_registry()
            .map_err(|error| anyhow::anyhow!(error))?
            .check_table_name(table)
            .with_context(|| {
                format!(
                    "{table}: the reconciler creates only names that follow the naming registry"
                )
            })?;
        // The layout the reconciler makes the table with: every partition and sort field names a column
        // of the contract, checked in CI on the generated declaration before prod first makes the table
        // (incident: 2026-12-04, `bucket(32, mgm_bldrgst_pk)` failed the prod reconcile).
        contract_layout(contract)
            .with_context(|| format!("{table}: the reconciler cannot lay the table out"))?;
        declared.push(contract);
    }
    for table in declaration.rebuild.keys() {
        ensure!(
            declaration.tables.contains(table),
            "a rebuild of {table}, which is not a declared table"
        );
    }
    for table in declaration.renamed.keys() {
        ensure!(
            declaration.tables.contains(table),
            "a renamed column of {table}, which is not a declared table"
        );
    }
    for table in &declaration.retired {
        ensure!(
            !declaration.tables.contains(table),
            "{table} is both declared and retired"
        );
        ensure!(
            RETIRED_FROM.iter().any(|from| table.starts_with(from)),
            "{table} is retired, and only a table of {RETIRED_FROM:?} can be: Bronze is the original"
        );
    }
    for namespace in &declaration.protected_namespaces {
        ensure!(
            declaration.warehouse.namespaces.contains(namespace),
            "a protected namespace {namespace}, which is not a declared namespace {:?}",
            declaration.warehouse.namespaces
        );
    }
    for (lane, grants) in &declaration.lanes {
        for (privilege, tables) in grants {
            ensure!(
                matches!(privilege.as_str(), "select" | "write" | "pin" | "mark"),
                "{lane}: a lane holds select, write, pin or mark, not {privilege}"
            );
            for table in tables {
                ensure!(
                    declaration.tables.contains(table),
                    "{lane}: {privilege} on {table}, which is not a declared table"
                );
            }
        }
    }
    Ok(declared)
}

/// The grants the declaration gives on `table`.
fn declared_grants(declaration: &Declaration, table: &str) -> BTreeSet<Grant> {
    declaration
        .lanes
        .iter()
        .flat_map(|(lane, grants)| {
            grants
                .iter()
                .filter(|(_, tables)| tables.iter().any(|name| name == table))
                .map(move |(privilege, _)| (lakekeeper_grant(privilege).to_owned(), lane.clone()))
        })
        .collect()
}

/// The grants the rule gives on the warehouse: [`WAREHOUSE_GRANT`] to every lane declared.
fn declared_warehouse_grants(declaration: &Declaration) -> BTreeSet<Grant> {
    declaration
        .lanes
        .keys()
        .map(|lane| (WAREHOUSE_GRANT.to_owned(), lane.clone()))
        .collect()
}

/// The requests that make (`writes`) or take back (`deletes`) these grants.
///
/// At most 100 a request: Lakekeeper passes them on as one `OpenFGA` write, which refuses more
/// (its `max_tuples_per_write`), and the lanes that get the warehouse's grant are more than that.
fn grant_requests(change: &str, grants: &[Grant]) -> Vec<Value> {
    grants
        .chunks(100)
        .map(|some| {
            let changes: Vec<Value> = some
                .iter()
                .map(|(kind, user)| json!({"type": kind, "user": user}))
                .collect();
            json!({change: changes})
        })
        .collect()
}

/// The grants to make (declared, not live), the grants to take back (live, not declared, held by a
/// declared lane: the declaration is the whole of what a lane may do) and the undeclared ones (live, not
/// declared, held by a principal no lane is). The operator's own assignments (its ownership of what
/// it created) are none of them.
fn grant_changes(
    live: &BTreeSet<Grant>,
    declared: &BTreeSet<Grant>,
    declaration: &Declaration,
) -> (Vec<Grant>, Vec<Grant>, Vec<Grant>) {
    let missing = declared.difference(live).cloned().collect();
    let (revoke, undeclared) = live
        .difference(declared)
        .filter(|(_, user)| *user != declaration.operator)
        .cloned()
        .partition(|(_, user)| declaration.lanes.contains_key(user));
    (missing, revoke, undeclared)
}

/// The grants of one table, or of the warehouse, to principals no lane is.
struct Undeclared {
    path: String,
    what: String,
    grants: Vec<Grant>,
}

/// What the log says of each grant taken back; `infra/aws-lakekeeper/alarms.tf` alarms on it.
const TAKEN_BACK: &str = "undeclared grants taken back";

/// The undeclared grants to take back and those left as drift: a role's (only a client's are ours to
/// take), and every one when `mode` only reports.
fn taken_back(mode: DriftMode, undeclared: Vec<Undeclared>) -> (Vec<Undeclared>, Vec<Undeclared>) {
    let ours = |(_, user): &Grant| user.starts_with("oidc~");
    if mode != DriftMode::Fail {
        return (Vec::new(), undeclared);
    }
    undeclared
        .into_iter()
        .map(|on| {
            let (take, leave) = on.grants.into_iter().partition(ours);
            let part = |grants| Undeclared {
                path: on.path.clone(),
                what: on.what.clone(),
                grants,
            };
            (part(take), part(leave))
        })
        .unzip()
}

/// A column by name, type and required (its field id is the catalog's to assign).
fn column_shape(field: &NestedField) -> String {
    let required = if field.required { " required" } else { "" };
    format!("{} {}{required}", field.name, field.field_type)
}

/// A schema's columns by name, type and required, in order.
fn shape(schema: &Schema) -> Vec<String> {
    schema
        .as_struct()
        .fields()
        .iter()
        .map(|field| column_shape(field))
        .collect()
}

/// A live table's schema against its contract's: by column name, type and required, in order.
fn schema_drift(live: &Schema, declared: &Schema) -> Option<String> {
    let (live, declared) = (shape(live), shape(declared));
    (live != declared).then(|| format!("columns {live:?}, contract {declared:?}"))
}

/// The columns the reconciler changes in a live table's schema: those it adds, those it makes
/// optional and those it removes, by name.
#[derive(Debug, Default, PartialEq, Eq)]
struct Evolution {
    added: Vec<String>,
    optional: Vec<String>,
    removed: Vec<String>,
}

/// Whether the reconciler makes `live` the contract's `wanted` by making it optional: the same name
/// and type, required where the contract has it optional.
/// Iceberg's `UpdateSchema.makeColumnOptional` is that change and needs no
/// `allowIncompatibleChanges`: every row written under the required column holds a value, which an
/// optional one reads as it is. An identifier field stays required (spec, "Identifier Field IDs").
fn made_optional(live: &NestedField, wanted: &NestedField, identifiers: &[i32]) -> bool {
    live.required
        && !wanted.required
        && live.name == wanted.name
        && live.field_type == wanted.field_type
        && !identifiers.contains(&live.id)
}

/// `live` with its columns under the names `renames` gives them, and the new names: Iceberg's `renameColumn`, which
/// keeps the field id and with it every partition and sort field that reads the column. A column already renamed, or
/// whose new name another column holds, is left as it is.
fn renamed_schema(
    live: &Schema,
    renames: Option<&BTreeMap<String, String>>,
) -> anyhow::Result<(Schema, Vec<String>)> {
    let mut names = Vec::new();
    let fields: Vec<NestedFieldRef> = live
        .as_struct()
        .fields()
        .iter()
        .map(|field| {
            let to = renames
                .and_then(|renames| renames.get(&field.name))
                .filter(|to| live.as_struct().field_by_name(to).is_none());
            let Some(to) = to else {
                return field.clone();
            };
            names.push(to.clone());
            Arc::new(NestedField {
                name: to.clone(),
                ..(**field).clone()
            })
        })
        .collect();
    let schema = Schema::builder()
        .with_fields(fields)
        .with_identifier_field_ids(live.identifier_field_ids())
        .build()?;
    Ok((schema, names))
}

/// The schema the reconciler gives a live table to bring it to its contract (the
/// 2026-12-10 addenda, the 2026-12-11 addendum 4 and the 2026-12-18 addendum 6), and the columns it
/// changes: the contract's columns in order, each live one as it is (its field id kept) or made
/// optional where the contract has it optional, each one the live table lacks as a new optional
/// primitive column under the next field id after `last_column_id`, and each live column the
/// contract no longer names left out. It is one when the live columns the contract names are the
/// contract's in the contract's order, each the same or required where the contract has it
/// optional, every column they lack is optional and primitive, wherever the contract places it, and
/// no column the contract dropped is an identifier field. A dropped one the table's layout reads (`pinned`)
/// stays, after the others, until that no longer does. Iceberg's schema evolution adds a column at any
/// place and drops one, required or not, without rewriting a row: a file written before holds no column
/// of a new id and reads it as null, and a dropped column's id is never given again, since the table's
/// last column id stays (spec, "Schema Evolution", "Column Projection"). A new required column, a
/// reordered one, a changed type, an optional one made required and an identifier one dropped
/// are none: those take a declared rebuild. None when there is nothing to change or the change is not
/// one. That nothing reads a dropped column is CI's to prove (lakekeeper-migration-check).
fn evolved_schema(
    live: &Schema,
    declared: &Schema,
    last_column_id: i32,
    pinned: &[i32],
) -> anyhow::Result<Option<(Schema, Evolution)>> {
    let identifiers: Vec<i32> = live.identifier_field_ids().collect();
    let mut evolution = Evolution::default();
    let (mut kept, mut stay) = (Vec::new(), Vec::new());
    for field in live.as_struct().fields() {
        if declared.as_struct().field_by_name(&field.name).is_some() {
            kept.push(field);
        } else if identifiers.contains(&field.id) {
            return Ok(None);
        } else if pinned.contains(&field.id) {
            stay.push(field.clone());
        } else {
            evolution.removed.push(field.name.clone());
        }
    }
    let mut held = kept.into_iter().peekable();
    let mut fields: Vec<NestedFieldRef> = Vec::new();
    let mut next_id = last_column_id;
    for wanted in declared.as_struct().fields() {
        if held
            .peek()
            .is_some_and(|field| column_shape(field) == column_shape(wanted))
        {
            fields.extend(held.next().cloned());
        } else if let Some(field) = held.next_if(|field| made_optional(field, wanted, &identifiers))
        {
            fields.push(Arc::new(NestedField {
                required: false,
                ..(**field).clone()
            }));
            evolution.optional.push(wanted.name.clone());
        } else if !wanted.required && wanted.field_type.is_primitive() {
            next_id += 1;
            fields.push(Arc::new(NestedField::optional(
                next_id,
                wanted.name.clone(),
                (*wanted.field_type).clone(),
            )));
            evolution.added.push(wanted.name.clone());
        } else {
            return Ok(None);
        }
    }
    if evolution == Evolution::default() || held.next().is_some() {
        return Ok(None);
    }
    fields.extend(stay);
    let schema = Schema::builder()
        .with_fields(fields)
        .with_identifier_field_ids(identifiers)
        .build()?;
    Ok(Some((schema, evolution)))
}

/// One commit of those that bring a declared table to its contract.
enum Step {
    /// The table's schema, with the columns it changes and the new names of those it renames.
    Columns(Box<Schema>, Evolution, Vec<String>),
    /// The table's partitioning and order.
    Layout(TableChange),
    /// The rows of a branch's head under that schema.
    Rows(Reshape),
}

/// The most steps a table takes: its columns, before its layout and after it, `main`'s rows and those of a rebuild in
/// progress.
const MOST_STEPS: usize = 5;

/// The next commit that brings `live` to its contract, or `None` when none is left: the partitioning and order as soon
/// as it has the columns they name, since a column the order reads goes only after it; its schema; then the rows of
/// `main` and of the branch `rebuilding`, since a pinned read sees a schema only from a snapshot.
///
/// It is told from the table alone, as the catalog holds it now, so a run stopped after any of them is taken up by the
/// next one.
async fn next_step(
    live: &Table,
    contract: &LakehouseTableContract,
    renames: Option<&BTreeMap<String, String>>,
    rebuilding: Option<&str>,
) -> anyhow::Result<Option<Step>> {
    let metadata = live.metadata();
    let (declared, _, _) = contract_layout(contract)?;
    if let Some(change) = relaid(live, contract)? {
        return Ok(Some(Step::Layout(change)));
    }
    // A file is read by the partition spec it was written under, whatever the table's is now; the order it was written
    // in is only its label.
    let pinned: Vec<i32> = metadata
        .partition_specs_iter()
        .flat_map(|spec| spec.fields().iter().map(|field| field.source_id))
        .chain(
            metadata
                .default_sort_order()
                .fields
                .iter()
                .map(|field| field.source_id),
        )
        .collect();
    let (named, renamed) = renamed_schema(metadata.current_schema(), renames)?;
    let evolved = evolved_schema(&named, &declared, metadata.last_column_id(), &pinned)?
        .or_else(|| (!renamed.is_empty()).then(|| (named, Evolution::default())));
    if let Some((schema, evolution)) = evolved {
        return Ok(Some(Step::Columns(Box::new(schema), evolution, renamed)));
    }
    for branch in std::iter::once(MAIN_BRANCH).chain(rebuilding) {
        if let Some(reshape) = reshape_start(live, branch).await? {
            return Ok(Some(Step::Rows(reshape)));
        }
    }
    Ok(None)
}

/// `live` at its contract: each commit it still lacks ([`next_step`]), one after another and each told.
pub(crate) async fn brought(
    rest: &IcebergRestCatalog,
    catalog: &dyn Catalog,
    contract: &LakehouseTableContract,
    renames: Option<&BTreeMap<String, String>>,
    rebuilding: Option<&str>,
    mut live: Table,
) -> anyhow::Result<Table> {
    let table = contract.table_name;
    for _ in 0..MOST_STEPS {
        let Some(step) = next_step(&live, contract, renames, rebuilding).await? else {
            break;
        };
        let made = match step {
            Step::Columns(evolved, evolution, renamed) => {
                commit_schema(rest, &live, *evolved)
                    .await
                    .with_context(|| {
                        format!("failed to evolve {table} to its contract's columns")
                    })?;
                json!({"made": "columns", "table": table, "columns": evolution.added, "optional": evolution.optional, "removed": evolution.removed, "renamed": renamed})
            }
            Step::Layout(change) => {
                rest.commit_change(&change).await.with_context(|| {
                    format!("failed to give {table} its contract's partitioning and order")
                })?;
                json!({"made": "layout", "table": table, "partitioning": contract.partition_spec, "order": contract.sort_order})
            }
            Step::Rows(reshape) => {
                rest.reshape(table, &reshape)
                    .await
                    .with_context(|| format!("failed to give {table}'s rows its current schema"))?;
                json!({"made": "snapshot", "table": table, "branch": reshape.branch, "from": reshape.start.parent_snapshot_id,
                       "snapshot": reshape.start.snapshot_id, "schema": reshape.start.schema_id})
            }
        };
        println!("{made}");
        live = catalog.load_table(live.identifier()).await?;
    }
    Ok(live)
}

/// Commits `schema` as `table`'s current schema through the one REST path for what iceberg-rust
/// lacks (`IcebergRestCatalog::set_current_schema`), which Lakekeeper applies through Iceberg's
/// metadata builder as it is (v0.15.1 `commit_tables::apply_commit`).
async fn commit_schema(
    rest: &IcebergRestCatalog,
    table: &Table,
    schema: Schema,
) -> anyhow::Result<()> {
    rest.set_current_schema(
        foundation_publisher_core::lakehouse_catalog::contract_table(
            &table.identifier().to_string(),
        )?,
        table.metadata().current_schema_id(),
        serde_json::to_value(schema)?,
    )
    .await?;
    Ok(())
}

/// A declared rebuild, started
/// without taking anything from readers: one commit on the rebuild's branch whose snapshot holds no
/// file, made on `main`'s head and marked with the rebuild's `id`, which also marks the table so a
/// later run leaves it (`IcebergRestCatalog::start_rebuild`). `main` keeps its rows until the lane
/// that writes the table has loaded the branch from Bronze and its contract passed
/// (`lakehouse-candidate-publish`). A table with no snapshot holds nothing for readers to lose: it is
/// only marked, and its lane loads it as it is.
pub(crate) async fn rebuild(
    rest: &IcebergRestCatalog,
    committer: &LakehouseDataCommitter,
    catalog: &dyn Catalog,
    contract: &LakehouseTableContract,
    live: Table,
    id: &str,
) -> anyhow::Result<Table> {
    let table = contract.table_name;
    let Some(start) = committer.rebuild_start(table).await? else {
        let transaction = Transaction::new(&live);
        return transaction
            .update_table_properties()
            .set(REBUILD_PROPERTY.to_owned(), id.to_owned())
            .apply(transaction)?
            .commit(catalog)
            .await
            .with_context(|| format!("failed to mark {table} with its rebuild"));
    };
    rest.start_rebuild(table, id, &start)
        .await
        .with_context(|| format!("failed to start {table}'s rebuild"))?;
    println!(
        "{}",
        json!({"rebuild": id, "table": table, "branch": rebuild_branch(id),
               "from": start.parent_snapshot_id, "start": start.snapshot_id,
               "metadata_location": live.metadata_location()})
    );
    Ok(catalog.load_table(live.identifier()).await?)
}

/// Moves the release mark of every set of declared tables to where its tables stand.
async fn settle_releases(
    rest: &IcebergRestCatalog,
    contracts: &[&LakehouseTableContract],
) -> anyhow::Result<()> {
    let run = format!("reconcile-{}", chrono::Utc::now().format("%Y%m%dT%H%M%SZ"));
    let mut firsts: BTreeSet<TableName> = BTreeSet::new();
    for contract in contracts {
        firsts.extend(released_with(contract.table_name)?.first());
    }
    for first in firsts {
        let settled = table_release::settle(rest, first, &run).await?;
        if !matches!(settled, Settled::Released { moved: false, .. }) {
            println!("{}", serde_json::to_string(&settled)?);
        }
    }
    Ok(())
}

/// Every declared field of `declared` that the live object `live` does not hold as it is.
fn object_drift(what: &str, live: &Value, declared: &Value) -> Vec<String> {
    let Some(fields) = declared.as_object() else {
        return vec![format!("{what}: the declaration is not an object")];
    };
    fields
        .iter()
        .filter(|(key, value)| live.get(key.as_str()) != Some(value))
        .map(|(key, value)| {
            format!(
                "{what}.{key}: {}, declared {value}",
                live.get(key.as_str()).unwrap_or(&Value::Null)
            )
        })
        .collect()
}

/// The prefix of a storage-layout drift line: the one warehouse drift the reconciler sets.
const LAYOUT_DRIFT: &str = "storage-profile.storage-layout";

/// The live warehouse (`GET /management/v1/warehouse/{id}`) against the declaration.
fn warehouse_drift(live: &Value, declared: &Warehouse) -> Vec<String> {
    let profile = &live["storage-profile"];
    let mut drift = object_drift(
        "storage-profile",
        profile,
        &json!({
            "bucket": declared.bucket,
            "region": declared.region,
            "key-prefix": declared.key_prefix,
        }),
    );
    drift.extend(object_drift(
        LAYOUT_DRIFT,
        &profile["storage-layout"],
        &declared.layout,
    ));
    drift.extend(object_drift(
        "delete-profile",
        &live["delete-profile"],
        &declared.delete_profile,
    ));
    drift
}

/// The body that makes the warehouse: the dev rig's warehouse probe's, which T1-T36 ran against.
/// The API wants sts-enabled although upstream's R2 example leaves it out.
fn warehouse_request(declared: &Warehouse, credential: &str) -> anyhow::Result<Value> {
    let parts: Vec<&str> = credential.split(':').collect();
    let [account, key_id, secret_key, token] = parts.as_slice() else {
        bail!(
            "{R2_CREDENTIAL_ENV} is not <account id>:<access key id>:<secret access key>:<token>"
        );
    };
    ensure!(
        parts.iter().all(|part| !part.is_empty()),
        "{R2_CREDENTIAL_ENV} has an empty part"
    );
    Ok(json!({
        "warehouse-name": declared.bucket,
        "delete-profile": declared.delete_profile,
        "storage-profile": {
            "type": "s3",
            "bucket": declared.bucket,
            "region": declared.region,
            "sts-enabled": true,
            "flavor": "s3-compat",
            "endpoint": format!("https://{account}.r2.cloudflarestorage.com"),
            "key-prefix": declared.key_prefix,
            "storage-layout": declared.layout,
        },
        "storage-credential": {
            "type": "s3",
            "credential-type": "cloudflare-r2",
            "account-id": account,
            "access-key-id": key_id,
            "secret-access-key": secret_key,
            "token": token,
        },
    }))
}

/// Lakekeeper's management API as the operator. A refusal names the status and the error type,
/// never the request (a warehouse request holds the credential).
struct Management {
    http: reqwest::Client,
    base: String,
    jwt: String,
}

impl Management {
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
        expected: &[StatusCode],
    ) -> anyhow::Result<Value> {
        let mut request = self
            .http
            .request(method.clone(), format!("{}{path}", self.base))
            .bearer_auth(&self.jwt);
        if let Some(body) = body {
            request = request.json(body);
        }
        let response = request
            .send()
            .await
            .with_context(|| format!("{method} {path}: no answer"))?;
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        let answer: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        ensure!(
            expected.contains(&status),
            "{method} {path}: {status} {}",
            answer["error"]["type"].as_str().unwrap_or("")
        );
        Ok(answer)
    }

    /// Brings the assignments at `path` (those of `what`: a table or the warehouse) to `declared`, and
    /// returns the grants there that no lane holds ([`grant_changes`]).
    async fn settle_grants(
        &self,
        path: &str,
        what: &str,
        declared: &BTreeSet<Grant>,
        declaration: &Declaration,
    ) -> anyhow::Result<Undeclared> {
        let answer = self.call(Method::GET, path, None, OK).await?;
        let live: BTreeSet<Grant> = answer["assignments"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|item| {
                let who = item["user"]
                    .as_str()
                    .map_or_else(|| format!("role:{}", item["role"]), str::to_owned);
                (item["type"].as_str().unwrap_or("").to_owned(), who)
            })
            .collect();
        let (missing, revoke, undeclared) = grant_changes(&live, declared, declaration);
        for (done, change, grants) in [("made", "writes", missing), ("revoked", "deletes", revoke)]
        {
            for request in grant_requests(change, &grants) {
                self.call(Method::POST, path, Some(&request), DONE).await?;
            }
            if !grants.is_empty() {
                println!("{}", json!({done: "grants", "on": what, "grants": grants}));
            }
        }
        Ok(Undeclared {
            path: path.to_owned(),
            what: what.to_owned(),
            grants: undeclared,
        })
    }
}

struct Settings {
    catalog_url: String,
    token_uri: String,
    scope: String,
    client_id: String,
    client_secret: String,
    declaration: String,
}

impl Settings {
    fn from_env() -> anyhow::Result<Self> {
        Ok(Self {
            catalog_url: settings::required(CATALOG_URL_ENV)?,
            token_uri: settings::required(TOKEN_URI_ENV)?,
            scope: settings::required(SCOPE_ENV)?,
            client_id: settings::required(CLIENT_ID_ENV)?,
            client_secret: settings::required(CLIENT_SECRET_ENV)?,
            declaration: settings::required(DECLARATION_ENV)?,
        })
    }

    /// iceberg-rust's catalog properties: its OAuth2 client, and no storage key.
    fn catalog_properties(&self, warehouse: &str) -> HashMap<String, String> {
        [
            ("uri", format!("{}/catalog", self.catalog_url)),
            ("warehouse", warehouse.to_owned()),
            (
                "credential",
                format!("{}:{}", self.client_id, self.client_secret),
            ),
            ("oauth2-server-uri", self.token_uri.clone()),
            ("scope", self.scope.clone()),
            ("s3.disable-config-load", "true".to_owned()),
            ("s3.disable-ec2-metadata", "true".to_owned()),
        ]
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
    }

    /// The catalog's commits (`IcebergRestCatalog`, the one REST module for what iceberg-rust lacks),
    /// opened from these settings with the reconciler's own client, as every run opens it.
    async fn rest_catalog(&self, warehouse: &str) -> anyhow::Result<IcebergRestCatalog> {
        CatalogSettings {
            config: LakehouseCatalogConfig {
                provider: LakehouseCatalogProvider::IcebergRest,
                catalog_uri: format!("{}/catalog", self.catalog_url),
                warehouse: warehouse.to_owned(),
                catalog_token: None,
            },
            client: Some(LakehouseCatalogClient {
                client_id: self.client_id.clone(),
                client_secret: self.client_secret.clone(),
                token_uri: self.token_uri.clone(),
                scope: self.scope.clone(),
            }),
        }
        .rest_catalog()
        .await
    }

    async fn token(&self, http: &reqwest::Client) -> anyhow::Result<String> {
        let response = http
            .post(&self.token_uri)
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("scope", self.scope.as_str()),
            ])
            .send()
            .await
            .context("the token endpoint did not answer")?;
        let status = response.status();
        ensure!(status.is_success(), "the token endpoint answered {status}");
        let answer: Value = response.json().await?;
        answer["access_token"]
            .as_str()
            .map(str::to_owned)
            .context("the token endpoint's answer holds no access token")
    }
}

const OK: &[StatusCode] = &[StatusCode::OK];
const DONE: &[StatusCode] = &[StatusCode::OK, StatusCode::CREATED, StatusCode::NO_CONTENT];

/// The declaration as the apply hands it: gzip, then base64 (infra/aws-lakekeeper reconciler.tf
/// `base64gzip`), as its JSON outgrew ECS's 64 KiB container definition (2026-12-17: 79 004 bytes).
fn read_declaration(encoded: &str) -> anyhow::Result<Declaration> {
    use base64::Engine as _;
    let gzipped = base64::engine::general_purpose::STANDARD
        .decode(encoded.trim())
        .with_context(|| format!("{DECLARATION_ENV} is not base64"))?;
    serde_json::from_reader(flate2::read::GzDecoder::new(gzipped.as_slice()))
        .with_context(|| format!("{DECLARATION_ENV} is not a gzipped declaration"))
}

pub(crate) async fn run() -> anyhow::Result<()> {
    let settings = Settings::from_env()?;
    let declaration = read_declaration(&settings.declaration)?;
    let contracts = validate(&declaration)?;
    let http =
        foundation_publisher_core::lakehouse_rest_catalog::asking_again(&settings.catalog_url)?;
    let jwt = settings.token(&http).await?;
    // The catalog this run opens with the same client attaches this token, not one of its own.
    foundation_publisher_core::lakehouse_rest_catalog::keep_token(
        &settings.token_uri,
        &settings.client_id,
        &settings.scope,
        &jwt,
    )
    .await;
    let api = Management {
        jwt,
        http,
        base: settings.catalog_url.clone(),
    };
    let mut drift: Vec<String> = Vec::new();

    let info = api
        .call(Method::GET, "/management/v1/info", None, OK)
        .await?;
    if info["bootstrapped"] != Value::Bool(true) {
        let request = json!({"accept-terms-of-use": true, "is-operator": true});
        api.call(
            Method::POST,
            "/management/v1/bootstrap",
            Some(&request),
            DONE,
        )
        .await?;
        println!("{}", json!({"made": "bootstrap"}));
    }

    let warehouse = &declaration.warehouse;
    let listed = api
        .call(Method::GET, "/management/v1/warehouse", None, OK)
        .await?;
    let found = listed["warehouses"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|item| item["name"] == warehouse.bucket.as_str())
        .and_then(|item| item["id"].as_str().map(str::to_owned));
    let warehouse_id = if let Some(id) = found {
        let live = api
            .call(
                Method::GET,
                &format!("/management/v1/warehouse/{id}"),
                None,
                OK,
            )
            .await?;
        let mut found = warehouse_drift(&live, warehouse);
        // The layout is set, not refused: it places new tables only, and the profile's other fields are
        // unchanged (upstream storage-layout and update-storage-profile, v0.15.1). The update replaces
        // the profile and its credential at once, so it sends the credential it made the warehouse with.
        if !found.is_empty() && found.iter().all(|line| line.starts_with(LAYOUT_DRIFT)) {
            let request = warehouse_request(warehouse, &settings::required(R2_CREDENTIAL_ENV)?)?;
            api.call(
                Method::POST,
                &format!("/management/v1/warehouse/{id}/storage"),
                Some(&json!({
                    "storage-profile": request["storage-profile"],
                    "storage-credential": request["storage-credential"],
                })),
                DONE,
            )
            .await?;
            println!(
                "{}",
                json!({"updated": "storage-layout", "name": warehouse.bucket, "layout": warehouse.layout})
            );
            found.clear();
        }
        drift.extend(found);
        id
    } else {
        let credential = settings::required(R2_CREDENTIAL_ENV)?;
        let request = warehouse_request(warehouse, &credential)?;
        let made = api
            .call(
                Method::POST,
                "/management/v1/warehouse",
                Some(&request),
                DONE,
            )
            .await?;
        let id = made["warehouse-id"]
            .as_str()
            .or_else(|| made["id"].as_str())
            .context("the new warehouse's answer holds no id")?
            .to_owned();
        println!(
            "{}",
            json!({"made": "warehouse", "name": warehouse.bucket, "id": id})
        );
        id
    };

    let catalog: Arc<dyn Catalog> =
        lakehouse_rest_catalog::open(settings.catalog_properties(&warehouse.bucket)).await?;
    for name in &warehouse.namespaces {
        let namespace = NamespaceIdent::new(name.clone());
        if !catalog.namespace_exists(&namespace).await? {
            catalog.create_namespace(&namespace, HashMap::new()).await?;
            println!("{}", json!({"made": "namespace", "name": name}));
        }
    }
    for namespace in catalog.list_namespaces(None).await? {
        let name = namespace.to_url_string();
        if !warehouse.namespaces.contains(&name) {
            drift.push(format!("namespace {name}: not declared"));
        }
    }

    let rest = settings
        .rest_catalog(&warehouse.bucket)
        .await?
        .with_allowed_tables(AllowedTables::default())
        .as_stored();
    bring_back_dropped(&api, &warehouse_id, catalog.as_ref(), &contracts).await?;
    let stood = tables_stand(&rest, &catalog, &declaration, &contracts).await?;
    drift.extend(stood.drift);
    let table_ids = stood.ids;
    for gone in &stood.retired {
        let (namespace, name) = (
            gone.identifier().namespace().to_url_string(),
            gone.identifier().name(),
        );
        let protection = protection_path(&warehouse_id, &gone.metadata().uuid().to_string());
        drop_retired(&api, &warehouse.bucket, &namespace, name, &protection).await?;
        println!(
            "{}",
            json!({"dropped": "table", "name": gone.identifier().to_string(), "purged": true})
        );
    }

    for lane in declaration.lanes.keys() {
        let request =
            json!({"id": lane, "name": lane, "user-type": "application", "update-if-exists": true});
        api.call(Method::POST, "/management/v1/user", Some(&request), DONE)
            .await?;
    }
    let mut undeclared = vec![
        api.settle_grants(
            &format!("/management/v1/permissions/warehouse/{warehouse_id}/assignments"),
            "the warehouse",
            &declared_warehouse_grants(&declaration),
            &declaration,
        )
        .await?,
    ];
    for (table, id) in &table_ids {
        if declaration.protects(table) {
            let path = protection_path(&warehouse_id, id);
            let live = api.call(Method::GET, &path, None, OK).await?;
            if live["protected"] != Value::Bool(true) {
                api.call(Method::POST, &path, Some(&json!({"protected": true})), OK)
                    .await?;
                println!("{}", json!({"made": "protection", "table": table}));
            }
        }
        let path =
            format!("/management/v1/permissions/warehouse/{warehouse_id}/table/{id}/assignments");
        let declared = declared_grants(&declaration, table);
        undeclared.push(
            api.settle_grants(&path, table, &declared, &declaration)
                .await?,
        );
    }
    let (take, leave) = taken_back(declaration.drift, undeclared);
    for on in take.iter().filter(|on| !on.grants.is_empty()) {
        for request in grant_requests("deletes", &on.grants) {
            api.call(Method::POST, &on.path, Some(&request), DONE)
                .await?;
        }
        println!(
            "{}",
            json!({"done": TAKEN_BACK, "on": on.what, "grants": on.grants})
        );
    }
    drift.extend(leave.iter().flat_map(|on| {
        on.grants
            .iter()
            .map(|(kind, user)| format!("grant {kind} on {} to {user}: not declared", on.what))
    }));

    judged(&declaration, table_ids.len(), &drift)
}

/// `reconcile-lakehouse-tables`: the declared tables alone, at the catalog this run's environment names, opened as every
/// run opens it.
pub(crate) async fn run_tables() -> anyhow::Result<()> {
    let declaration = read_declaration(&settings::required(DECLARATION_ENV)?)?;
    let contracts = validate(&declaration)?;
    let settings = CatalogSettings::from_env()?;
    let (catalog, _) = settings.open(&[]).await?;
    let rest = settings
        .rest_catalog()
        .await?
        .with_allowed_tables(AllowedTables::default())
        .as_stored();
    let stood = tables_stand(&rest, &catalog, &declaration, &contracts).await?;
    for gone in &stood.retired {
        catalog
            .drop_table(gone.identifier())
            .await
            .with_context(|| format!("failed to drop the retired {}", gone.identifier()))?;
        println!(
            "{}",
            json!({"dropped": "table", "name": gone.identifier().to_string(), "purged": false})
        );
    }
    judged(&declaration, stood.ids.len(), &stood.drift)
}

/// Brings back every declared table that is gone but still held by the warehouse's soft deletion.
async fn bring_back_dropped(
    api: &Management,
    warehouse_id: &str,
    catalog: &dyn Catalog,
    contracts: &[&LakehouseTableContract],
) -> anyhow::Result<()> {
    let deleted = newest_deleted(deleted_tabulars(api, warehouse_id).await?);
    for contract in contracts {
        let table = contract.table_name;
        let Some(gone) = deleted.get(table.as_str()) else {
            continue;
        };
        if catalog
            .table_exists(&TableIdent::from_strs(table.split('.'))?)
            .await?
        {
            continue;
        }
        api.call(
            Method::POST,
            &format!("/management/v1/warehouse/{warehouse_id}/deleted-tabulars/undrop"),
            Some(&json!({"targets": [{"type": "table", "id": gone.id}]})),
            DONE,
        )
        .await
        .with_context(|| format!("failed to bring back the dropped {table}"))?;
        println!(
            "{}",
            json!({"restored": "table", "name": table, "id": gone.id,
                   "deleted_at": gone.deleted_at.to_rfc3339()})
        );
    }
    Ok(())
}

/// The declared tables, each at its contract, and what else the catalog holds.
struct Stood {
    /// {table: its id} of the declared tables.
    ids: BTreeMap<String, String>,
    /// The tables the declaration retires, still there: each place drops one its own way.
    retired: Vec<Table>,
    drift: Vec<String>,
}

/// Makes every declared table that is absent and brings each to its contract, its properties and, once all stand, its
/// release mark.
async fn tables_stand(
    rest: &IcebergRestCatalog,
    catalog: &Arc<dyn Catalog>,
    declaration: &Declaration,
    contracts: &[&'static LakehouseTableContract],
) -> anyhow::Result<Stood> {
    let (properties, no_longer_made) = (declared_properties()?, retired_tags()?);
    let committer = LakehouseDataCommitter::new(Arc::clone(catalog));
    for contract in contracts {
        if committer.create_table_if_absent(contract).await? {
            println!("{}", json!({"made": "table", "name": contract.table_name}));
        }
    }
    let mut stood = Stood {
        ids: BTreeMap::new(),
        retired: Vec::new(),
        drift: Vec::new(),
    };
    for name in &declaration.warehouse.namespaces {
        for ident in catalog
            .list_tables(&NamespaceIdent::new(name.clone()))
            .await?
        {
            let table = format!("{name}.{}", ident.name());
            let live = catalog.load_table(&ident).await?;
            let Some(contract) = contracts.iter().find(|c| c.table_name == table) else {
                if retires(declaration, &table, rows_held(live.metadata())) {
                    stood.retired.push(live);
                } else {
                    stood.drift.push(format!("table {table}: not declared"));
                }
                continue;
            };
            let rebuild_id = declaration.rebuild.get(&table);
            let started = match rebuild_id {
                Some(id) if live.metadata().properties().get(REBUILD_PROPERTY) != Some(id) => {
                    rebuild(rest, &committer, catalog.as_ref(), contract, live, id).await?
                }
                _ => live,
            };
            let live = brought(
                rest,
                catalog.as_ref(),
                contract,
                declaration.renames(&table),
                rebuild_id.map(|id| rebuild_branch(id)).as_deref(),
                started,
            )
            .await?;
            let (schema, _, _) = contract_layout(contract)?;
            if let Some(found) = schema_drift(live.metadata().current_schema(), &schema) {
                stood.drift.push(format!("table {table}: {found}"));
            }
            let wanted = table_properties(&properties, contract);
            let wrong = declared_properties_set(catalog.as_ref(), &table, &live, &wanted).await?;
            stood.drift.extend(wrong);
            if !no_longer_made.is_empty() {
                take_off_tags(rest, contract.table_name, &no_longer_made).await?;
            }
            stood.ids.insert(table, live.metadata().uuid().to_string());
        }
    }
    settle_releases(rest, contracts).await?;
    Ok(stood)
}

/// Sets the properties `wanted` that `live` lacks, and says which it holds at another value.
async fn declared_properties_set(
    catalog: &dyn Catalog,
    table: &str,
    live: &Table,
    wanted: &BTreeMap<String, String>,
) -> anyhow::Result<Vec<String>> {
    let (missing, wrong) = property_changes(live.metadata().properties(), wanted);
    if !missing.is_empty() {
        let transaction = Transaction::new(live);
        missing
            .iter()
            .fold(
                transaction.update_table_properties(),
                |action, (key, value)| action.set(key.clone(), value.clone()),
            )
            .apply(transaction)?
            .commit(catalog)
            .await
            .with_context(|| format!("failed to set the properties of {table}"))?;
        println!(
            "{}",
            json!({"made": "properties", "table": table, "properties": missing})
        );
    }
    Ok(wrong
        .into_iter()
        .map(|found| format!("table {table}: {found}"))
        .collect())
}

/// Takes the retired tags off `table`, in one commit.
async fn take_off_tags(
    rest: &IcebergRestCatalog,
    table: TableName,
    retired: &[String],
) -> anyhow::Result<()> {
    let refs = rest
        .load_snapshot_refs(table)
        .await?
        .with_context(|| format!("{table} is gone from the catalog"))?;
    if let Some((tags, change)) = untagged(table, &refs, retired) {
        rest.commit_change(&change)
            .await
            .with_context(|| format!("failed to take the retired tags off {table}"))?;
        println!(
            "{}",
            json!({"removed": "tags", "table": table, "tags": tags})
        );
    }
    Ok(())
}

/// Says what stands and what is drift, which fails the run where the declaration has it so.
fn judged(declaration: &Declaration, tables: usize, drift: &[String]) -> anyhow::Result<()> {
    println!(
        "{}",
        json!({"reconciled": declaration.warehouse.bucket, "tables": tables, "drift": drift, "mode": format!("{:?}", declaration.drift)})
    );
    ensure!(
        declaration.drift == DriftMode::Report || drift.is_empty(),
        "{} drift item(s) and the drift mode is fail",
        drift.len()
    );
    Ok(())
}

#[cfg(test)]
mod tests;
