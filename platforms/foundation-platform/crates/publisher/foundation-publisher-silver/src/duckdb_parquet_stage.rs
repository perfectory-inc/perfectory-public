//! `DuckDB` stages a transform's rows as Parquet files an Iceberg table can adopt.
//!
//! `DuckDB` inside the publisher computes every transform; this is where its
//! rows leave it. The file is written by `DuckDB` itself (`COPY … FIELD_IDS`):
//! every column carries the table's Iceberg field id, so any engine reads it without a name
//! mapping, and the footer carries the counts and bounds the manifest entry is built from
//! (`foundation_publisher_core::lakehouse_data_commit`). Nothing here commits.
//!
//! Every `DuckDB` the publisher opens is opened by [`open_engine`]: its memory, threads and spill follow what runs the
//! process, and no extension is installed
//! or loaded at run time. A stage that does not read the lakehouse also reads and writes no file
//! outside its directory.

use foundation_shared_kernel::settings;
use std::path::Path;

use anyhow::{bail, ensure, Context};
use chrono::{DateTime, Utc};
use duckdb::Connection;
pub use foundation_duckdb_engine::engine::{clone_engine, in_any_order, open_engine, sql_path};
use foundation_publisher_core::lakehouse_catalog::CatalogAccess;
use foundation_publisher_core::lakehouse_data_commit::{StagedFile, TableShape};
use lakehouse_domain::LakehouseTableContract;

/// The version of the rows this module shapes.
///
/// Raise it in the change that changes a row here. Every lane whose code reaches this module
/// counts it in its code version, so Dagster re-runs them; CI fails a change that moves a
/// lane's fixture output without raising it.
pub const CODE_VERSION: &str = "1";

/// About how many bytes one staged file holds: a load's rows past it go to more files (the commit
/// reads a file whole into memory to upload it).
pub const STAGED_FILE_BYTES: u64 = 256 * 1024 * 1024;

/// Each row `query` answers on `connection`, as `to_json` renders it, handed to `each` as it is
/// read. The first error `each` returns stops the read.
///
/// The result streams a vector at a time (`stream_arrow`, `DuckDB`'s streaming execution), so a
/// read of millions of rows never holds them all. `Statement::query` would not do: it runs the
/// statement to a materialized result first, which held every changed document of 서울's 641,810
/// 실거래 keys and ran its 9.4 GiB out (2026-12-11, run e7149ecd).
///
/// # Errors
/// The query fails, a row cannot be rendered, or `each` refused one.
pub fn each_json_row(
    connection: &Connection,
    query: &str,
    mut each: impl FnMut(String) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    use duckdb::arrow::{array::Array as _, compute::cast, datatypes::DataType};

    let mut statement = connection
        .prepare(&format!("SELECT to_json(q)::VARCHAR FROM ({query}) AS q"))
        .context("DuckDB refused the query")?;
    let batches = statement
        .stream_arrow([])
        .context("DuckDB failed to run the query")?;
    for batch in batches {
        let batch = batch.context("DuckDB failed to read a row")?;
        // VARCHAR arrives as a string or a string view, by DuckDB's settings: one form here.
        let column = cast(batch.column(0), &DataType::Utf8)
            .context("DuckDB answered a row that is not text")?;
        let text = column
            .as_any()
            .downcast_ref::<duckdb::arrow::array::StringArray>()
            .context("DuckDB answered a row that is not text")?;
        for index in 0..text.len() {
            if text.is_null(index) {
                bail!("DuckDB answered a row with no value");
            }
            each(text.value(index).to_owned())?;
        }
    }
    Ok(())
}

/// The bytes of the files under `directory`.
fn directory_bytes(directory: &Path) -> std::io::Result<u64> {
    let mut bytes = 0;
    for entry in std::fs::read_dir(directory)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        if kind.is_dir() {
            bytes += directory_bytes(&entry.path())?;
        } else if kind.is_file() {
            bytes += entry.metadata()?.len();
        }
    }
    Ok(bytes)
}

/// Leaves every statement after it the `folders` and the `files` alone, and no setting
/// ([`DuckDbParquetStage::lock_to`]).
fn lock_connection(
    connection: &Connection,
    folders: &[&str],
    files: &[&str],
) -> anyhow::Result<()> {
    ensure!(
        folders
            .iter()
            .chain(files)
            .all(|address| !address.is_empty() && !address.contains(QUOTE)),
        "an address to read is empty or holds a quote"
    );
    let list = |addresses: &[&str]| -> String {
        addresses
            .iter()
            .map(|address| format!("'{address}'"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    connection
        .execute_batch(&format!(
            "SET allowed_directories = [{}]; SET allowed_paths = [{}]; \
             SET enable_external_access = false; SET lock_configuration = true",
            list(folders),
            list(files)
        ))
        .context("DuckDB refused the lock")
}

/// Names the Parquet files of `folder` for the statements after it: `kept('<name>')` is the rows of `<name>.parquet`.
fn name_kept(connection: &Connection, folder: &str) -> anyhow::Result<()> {
    ensure!(
        folder.ends_with('/') && !folder.contains(QUOTE),
        "a folder of kept answers ends in no slash or holds a quote"
    );
    connection
        .execute_batch(&format!(
            "CREATE MACRO kept(name) AS TABLE \
             SELECT * FROM read_parquet('{folder}' || name || '.parquet')"
        ))
        .context("DuckDB refused the name of the kept answers")
}

/// Writes the answer to `relation` as the Parquet file `target` and says how many rows it has.
fn keep(connection: &Connection, relation: &str, target: &str) -> anyhow::Result<i64> {
    ensure!(
        !target.contains(QUOTE),
        "the name of a kept answer holds a quote"
    );
    connection
        .query_row(
            &format!("COPY ({relation}) TO '{target}' (FORMAT parquet, COMPRESSION zstd)"),
            [],
            |row| row.get(0),
        )
        .context("the answer could not be kept")
}

/// [`DuckDbParquetStage::only_selects`] on `connection`.
fn only_selects(connection: &Connection, relation: &str) -> anyhow::Result<()> {
    let refused: Option<String> = connection.query_row(
        "SELECT json_extract_string(json_serialize_sql(?::VARCHAR), '$.error_message')",
        [format!("SELECT 1 FROM ({relation}) AS q")],
        |row| row.get(0),
    )?;
    match refused {
        None => Ok(()),
        Some(why) => bail!("{why}"),
    }
}

/// The name a stage that reads the lakehouse attaches its catalog under.
pub const LAKEHOUSE_CATALOG: &str = "lakehouse";

/// How a stage attaches the lakehouse catalog: read-only.
///
/// `DuckDB` refuses every statement that would write an attached database in this mode
/// ("attached in read-only mode", v2.0.0
/// `ClientContext`), the Iceberg extension's catalog included (it takes `ATTACH`'s access mode,
/// duckdb-iceberg `IcebergCatalog`). A `DuckDB` commit would carry none of the summary properties
/// every reader of a table depends on; the publisher commits.
pub const LAKEHOUSE_ACCESS: &str = "READ_ONLY";

/// How the one stage that keeps current tables attaches the catalog: read-write.
///
/// An exception to the read-only attach. A current table (`<table>__current`) is a read
/// model no reader takes summary properties from, and its `DELETE` of the rows a commit replaced is
/// what iceberg-rust cannot write (its transactions append, 0.11.0): `DuckDB`'s `DELETE` and
/// `INSERT` write it, and the publisher still commits every versioned table. Not `READ_WRITE`: duckdb-iceberg's
/// `ATTACH` refuses every access option but `read_only` (`iceberg_attach.cpp`; first AWS run, 2026-12-17).
pub const CURRENT_TABLE_ACCESS: &str = "READ_ONLY false";

/// How httpfs widens the wait between two R2 requests: it doubles, as the other R2 reads do
/// (`R2ReadPolicy::delay` in foundation-outbox, Spark's `S3FileIO`).
const HTTP_RETRY_BACKOFF: f32 = 2.0;

/// The engine contract's R2 read retries (`r2_read`) as `DuckDB`'s own httpfs
/// settings, for every request of the stage: the data files' ranged reads and the Iceberg REST
/// catalog's calls (duckdb-iceberg's requests take the same session parameters).
///
/// httpfs (77392a7, the extension pinned for v2.0.0) asks again on a transport error, a 408, 429
/// or 5xx, on a new connection, after `http_retry_wait_ms × http_retry_backoff^(n-1)` with full
/// jitter, capped at 20 s by `DuckDB` (`HTTPRetryBudget::MAX_BACKOFF_MS`, not a setting; the
/// contract's `max_wait_ms` is 30 s). A body cut short by the connection is a transport error and
/// is asked again.
fn r2_read_settings() -> anyhow::Result<String> {
    let policy = crate::lakehouse_engine_contract::r2_read_policy()?;
    Ok(format!(
        "SET http_retries = {}; SET http_retry_wait_ms = {}; SET http_retry_backoff = {HTTP_RETRY_BACKOFF};",
        policy.num_retries, policy.min_wait_ms
    ))
}

/// The statement that attaches `warehouse` at `catalog_uri` as [`LAKEHOUSE_CATALOG`].
fn attach_lakehouse(warehouse: &str, catalog_uri: &str, access: &str) -> String {
    format!(
        "ATTACH '{warehouse}' AS {LAKEHOUSE_CATALOG} \
         (TYPE iceberg, URI '{catalog_uri}', ACCESS_DELEGATION_MODE 'none', {access})"
    )
}

/// The statement that attaches the Lakekeeper `warehouse` at `catalog_uri` as [`LAKEHOUSE_CATALOG`]:
/// access delegation is duckdb-iceberg's default, the credential the catalog vends per table on load
/// (T9), so the stage holds no storage key.
fn attach_lakehouse_vended(warehouse: &str, catalog_uri: &str, access: &str) -> String {
    format!(
        "ATTACH '{warehouse}' AS {LAKEHOUSE_CATALOG} \
         (TYPE iceberg, URI '{catalog_uri}', SECRET lakehouse_catalog, {access})"
    )
}

/// The secret AWS Glue's catalog and its tables' files are reached with: what the SDK's default chain gives, the role the
/// task runs as. `DuckDB` asks the chain again as it signs a catalog request, and when the store refuses the keys it
/// holds. It names no bucket, so the lane's own objects keep their narrower secrets ([`object_secret`],
/// [`work_store_secret`]): the lakehouse's bucket has one name on R2 and on S3.
fn role_secret(region: &str) -> String {
    format!(
        "CREATE SECRET lakehouse_catalog (TYPE s3, PROVIDER credential_chain, REFRESH auto, REGION '{region}')"
    )
}

/// The statement that attaches AWS Glue's catalog of the account `warehouse` as [`LAKEHOUSE_CATALOG`].
///
/// `DuckDB` makes its address from the secret's Region, and signs with the secret. A table is read from the metadata file
/// the catalog names: Glue's own answer holds metadata it rebuilds, which may lack the table's schema.
fn attach_lakehouse_glue(warehouse: &str, access: &str) -> String {
    format!(
        "ATTACH '{warehouse}' AS {LAKEHOUSE_CATALOG} (TYPE iceberg, ENDPOINT_TYPE 'glue', SECRET lakehouse_catalog, \
         ACCESS_DELEGATION_MODE 'none', USE_METADATA_LOCATION true, {access})"
    )
}

/// The secret a stage reads the lane's own objects with (its Bronze and handoff prefixes):
/// no table's vended credential reaches them (incident: B1's land lanes on AWS, 2026-12-03 20:41Z,
/// read their handoff parts with no R2 secret and were answered 404 by AWS S3). Scoped to the
/// `bronze` and `work` roots, apart from the tables' own vended secrets under `tables/`.
///
/// `DuckDB` asks the lane's credential command for fresh keys when the store refuses the ones it holds ([`ObjectPair`]).
fn object_secret(
    objects: &foundation_outbox::object_storage::R2ObjectStorageConfig,
) -> anyhow::Result<String> {
    let pair = ObjectPair::of(objects)?;
    // One secret per root the lanes' own prefixes live under, so none reaches `tables/`.
    let mut statements = String::new();
    for root in ["bronze", "work"] {
        statements.push_str(&pair.secret(
            &format!("lakehouse_objects_{root}"),
            &format!("s3://{}/{root}", objects.bucket_name),
        )?);
    }
    Ok(statements)
}

/// The secret a stage reads and writes its run's handoffs in the work store with.
///
/// W140, contract `collect.work_store`: S3 in the tasks' Region, scoped to the bucket, with the credentials the SDK's
/// default chain gives (the task role's). A handoff kept on R2 left AWS as internet egress and came back.
///
/// `DuckDB` asks the chain again when the store refuses the keys it holds, inside a statement too, so a statement may
/// outlive the role's credentials.
///
/// # Errors
/// A setting is empty or holds a quote.
pub fn work_store_secret(
    store: &foundation_outbox::object_storage::WorkStoreSettings,
) -> anyhow::Result<String> {
    for value in [&store.bucket, &store.region] {
        ensure!(
            !value.is_empty() && !value.contains(QUOTE),
            "a work store setting is empty or holds a quote"
        );
    }
    Ok(format!(
        "CREATE OR REPLACE SECRET work_store (TYPE s3, PROVIDER credential_chain, REFRESH auto, REGION '{}', \
         SCOPE 's3://{}/');",
        store.region, store.bucket
    ))
}

/// The lane's read pair as one secret statement writes it.
struct ObjectPair {
    keys: ObjectKeys,
    endpoint: String,
}

/// How `DuckDB` holds the pair.
enum ObjectKeys {
    /// The AWS profile whose `credential_process` is the lane's credential command: `DuckDB` runs it now, and again
    /// when the store refuses the keys, inside a statement too.
    Profile(String),
    /// The keys themselves: a run with no profile (a laptop, a test).
    Text {
        key: String,
        secret: String,
        token: Option<String>,
    },
}

impl ObjectPair {
    fn of(
        objects: &foundation_outbox::object_storage::R2ObjectStorageConfig,
    ) -> anyhow::Result<Self> {
        let keys = match (&objects.credential_profile, &objects.credential_process) {
            (Some(profile), _) => ObjectKeys::Profile(profile.clone()),
            (None, Some(command)) => {
                let (key, secret, token) = fresh_credentials(command)?;
                ObjectKeys::Text { key, secret, token }
            }
            (None, None) => ObjectKeys::Text {
                key: objects.access_key_id.clone(),
                secret: objects.secret_access_key.clone(),
                token: objects.session_token.clone(),
            },
        };
        let endpoint = objects
            .endpoint
            .trim_start_matches("https://")
            .trim_end_matches('/')
            .to_owned();
        let held: Vec<&String> = match &keys {
            ObjectKeys::Profile(profile) => vec![profile],
            ObjectKeys::Text { key, secret, token } => {
                [key, secret].into_iter().chain(token.as_ref()).collect()
            }
        };
        for value in held.into_iter().chain([&endpoint, &objects.bucket_name]) {
            ensure!(
                !value.is_empty() && !value.contains(QUOTE),
                "a lane object setting is empty or holds a quote"
            );
        }
        Ok(Self { keys, endpoint })
    }

    fn secret(&self, name: &str, scope: &str) -> anyhow::Result<String> {
        ensure!(
            !name.is_empty()
                && name
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
                && !scope.contains(QUOTE),
            "a lane object secret's name or scope is not plain"
        );
        let keys = match &self.keys {
            ObjectKeys::Profile(profile) => format!(
                "PROVIDER credential_chain, CHAIN 'process', PROFILE '{profile}', REFRESH auto"
            ),
            ObjectKeys::Text { key, secret, token } => {
                let token = token
                    .as_ref()
                    .map_or_else(String::new, |token| format!(", SESSION_TOKEN '{token}'"));
                format!("KEY_ID '{key}', SECRET '{secret}'{token}")
            }
        };
        let endpoint = &self.endpoint;
        Ok(format!(
            "CREATE OR REPLACE SECRET {name} (TYPE s3, {keys}, \
             ENDPOINT '{endpoint}', URL_STYLE 'path', REGION 'auto', SCOPE '{scope}');"
        ))
    }
}

/// The key, secret and session token an AWS `credential_process` command prints (its JSON:
/// `AccessKeyId`, `SecretAccessKey`, `SessionToken`), run as the SDK runs it (`sh -c`).
fn fresh_credentials(command: &str) -> anyhow::Result<(String, String, Option<String>)> {
    let output = std::process::Command::new("sh")
        .args(["-c", command])
        .output()
        .context("the lane's credential command did not start")?;
    ensure!(
        output.status.success(),
        "the lane's credential command failed ({})",
        output.status
    );
    let answer: serde_json::Value = serde_json::from_slice(&output.stdout)
        .context("the lane's credential command printed no JSON")?;
    let field = |name: &str| {
        answer[name]
            .as_str()
            .map(str::to_owned)
            .with_context(|| format!("the lane's credential command printed no {name}"))
    };
    Ok((
        field("AccessKeyId")?,
        field("SecretAccessKey")?,
        answer["SessionToken"].as_str().map(str::to_owned),
    ))
}

mod line_parts;

/// `table` of the lakehouse catalog as it was at `snapshot`.
///
/// A relation a query may alias, join and filter like any other. The pin says what keeps that snapshot: the readers of a
/// snapshot by id are the callers of this function and of [`table_at_in`], [`rows_at`].
///
/// The one place that writes a time travel read. `DuckDB` takes no alias after
/// `AT (VERSION => n)`, so the bare form read `... AT (VERSION => n) r` as a
/// syntax error: 2026-11-21 the first release compares failed on `... g`, 2026-11-23 the court
/// auction load's first compare against a table that already held editions failed on `... r`, each
/// in a query whose every earlier run had read a table with no snapshot. Inside a subquery the
/// clause is closed, whatever follows.
///
/// # Errors
/// Refuses a `table` outside the run's list of tables (`lakehouse_infrastructure::AllowedTables`):
/// `DuckDB` reads the attached catalog without the publisher's table load, so the list is checked
/// here too.
pub fn table_at(
    table: &str,
    snapshot: lakehouse_infrastructure::SnapshotPin,
) -> anyhow::Result<String> {
    table_at_in(LAKEHOUSE_CATALOG, table, snapshot)
}

/// Every row of `contract`'s table at `snapshot`, read by `DuckDB`.
///
/// The read is the run's lakehouse read (`LakehouseRead::from_env`: on Lakekeeper the lane's client
/// and the credential the catalog vends, on the host's catalog the read-only token and key pair), and
/// the rows are rendered as [`scan_shaped_select`] renders them. The reader every snapshot read of a
/// whole table goes through (closed 2026-12-16: `DuckDB` reads the
/// Iceberg tables, no hand-written scan).
///
/// # Errors
/// The stage cannot open, the table is outside the run's list, or `DuckDB` fails the read.
pub fn rows_at(
    contract: &LakehouseTableContract,
    snapshot: lakehouse_infrastructure::SnapshotPin,
) -> anyhow::Result<Vec<serde_json::Map<String, serde_json::Value>>> {
    let stage = DuckDbParquetStage::open_reading_lakehouse(
        &std::env::temp_dir(),
        &LakehouseRead::from_env()?,
    )?;
    stage
        .json_rows(&scan_shaped_select(
            contract,
            &table_at(contract.table_name.as_str(), snapshot)?,
        )?)?
        .iter()
        .map(|row| Ok(serde_json::from_str(row)?))
        .collect()
}

/// `SELECT` of every column of `contract` from `relation`, each as the snapshot scan renders it.
///
/// The publisher's hand-written snapshot scan handed on a date as `YYYY-MM-DD`, an instant as
/// `YYYY-MM-DDTHH:MM:SSZ` and a decimal as its exact text; other values as `DuckDB` gives them. A
/// reader written against the scan's rows takes these unchanged, so moving it to `DuckDB` changes no
/// parsing: the court auction collector's frontier reads, on either catalog. An instant is read as
/// its microseconds: no time zone database is loaded in the stage.
///
/// # Errors
/// A column name that is not a plain lower-case name.
pub fn scan_shaped_select(
    contract: &LakehouseTableContract,
    relation: &str,
) -> anyhow::Result<String> {
    let columns = contract
        .columns
        .iter()
        .map(|column| {
            let name = column.name;
            ensure!(
                name.bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_'),
                "{name} is not a plain column name"
            );
            Ok(match column.logical_type {
                "date" => format!("strftime({name}, '%Y-%m-%d') AS {name}"),
                "timestamp" => format!(
                    "strftime(make_timestamp(epoch_us({name})), '%Y-%m-%dT%H:%M:%SZ') AS {name}"
                ),
                decimal if decimal.starts_with("decimal(") => {
                    format!("CAST({name} AS VARCHAR) AS {name}")
                }
                _ => name.to_owned(),
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(format!("SELECT {} FROM {relation}", columns.join(", ")))
}

/// [`table_at`] in the catalog a stage attached under another name.
///
/// # Errors
/// As [`table_at`].
pub fn table_at_in(
    catalog: &str,
    table: &str,
    snapshot: lakehouse_infrastructure::SnapshotPin,
) -> anyhow::Result<String> {
    Ok(format!(
        "(SELECT * FROM {} AT (VERSION => {}))",
        table_in(catalog, table)?,
        snapshot.id()
    ))
}

/// The rows the commits of `batches` (their tokens, `Appended::Commits`) appended to `table`, read
/// at `snapshot`: those of the data files their batches name.
///
/// `DuckDB`'s Iceberg reader has no read of what changed between two snapshots. It opens only the
/// files a filter on its virtual column `filename` keeps (2.0.0, `EXPLAIN ANALYZE`: "Total Files
/// Read").
///
/// # Errors
/// As [`table_at`].
pub fn appended_rows(
    table: &str,
    snapshot: lakehouse_infrastructure::SnapshotPin,
    batches: &[String],
) -> anyhow::Result<String> {
    use foundation_publisher_core::lakehouse_data_commit::batch_file_ending;

    let named = batches
        .iter()
        .map(|batch| format!("ends_with(filename, '{}')", batch_file_ending(batch)))
        .collect::<Vec<_>>();
    let named = if named.is_empty() {
        "FALSE".to_owned()
    } else {
        named.join(" OR ")
    };
    Ok(format!(
        "(SELECT * FROM {} AT (VERSION => {}) WHERE {named})",
        table_in(LAKEHOUSE_CATALOG, table)?,
        snapshot.id()
    ))
}

/// `table` of the catalog a stage attached as `catalog`, at its head: the one place a `DuckDB` read
/// names a lakehouse table without a snapshot.
///
/// # Errors
/// As [`table_at`].
pub fn table_in(catalog: &str, table: &str) -> anyhow::Result<String> {
    listed_table_in(
        &lakehouse_infrastructure::AllowedTables::from_env()?,
        catalog,
        table,
    )
}

fn listed_table_in(
    allowed: &lakehouse_infrastructure::AllowedTables,
    catalog: &str,
    table: &str,
) -> anyhow::Result<String> {
    allowed.check(table)?;
    Ok(format!("{catalog}.{table}"))
}
/// The Python Silver loads' readers of a JSON value (`py_text`, `py_truthy`, `py_json_dumps`, …).
///
/// Every stage that reads a Bronze JSON object runs it first, so the loads that leave Spark read
/// values as one Python did.
pub const PYTHON_VALUES_SQL: &str = include_str!("python_values.sql");
const QUOTE: char = '\'';

/// What a stage needs to read the lakehouse on R2: reader credentials only.
///
/// The catalog and its token, and the key pair the data files are read with. `DuckDB` never holds
/// a writer credential: the data files are read with the read-only pair, the catalog is attached
/// `READ_ONLY`, and the commit stays the publisher's own (iceberg-rust `fast_append`).
pub struct LakehouseRead {
    /// Where the release keeps its extension files (`duckdb_extensions::release_directory`).
    pub extensions: std::path::PathBuf,
    /// The Iceberg REST catalog's URI.
    pub catalog_uri: String,
    /// The warehouse name.
    pub warehouse: String,
    /// How the catalog and its data files are reached.
    pub access: LakehouseReadAccess,
}

/// How a stage reaches the catalog and its tables' data files.
pub enum LakehouseReadAccess {
    /// The current catalog: its read-only token, and the read-only key pair the data files are read
    /// with (access delegation off).
    Keys {
        /// The catalog token.
        catalog_token: String,
        /// The R2 endpoint of the lakehouse bucket.
        s3_endpoint: String,
        /// The access key id the data files are read with.
        s3_access_key_id: String,
        /// Its secret.
        s3_secret_access_key: String,
    },
    /// The Lakekeeper catalog: the lane's `OAuth2` client, and each table's data
    /// files through the read credential the catalog vends for it on load. No storage key for a table.
    Client {
        /// The lane's catalog client.
        client: lakehouse_infrastructure::LakehouseCatalogClient,
        /// The lane's own read pair, for the objects no table holds (its Bronze and handoff
        /// prefixes, `read_json`/`read_parquet` of an `s3://` URL); `None` for a lane with none.
        objects: Option<Box<foundation_outbox::object_storage::R2ObjectStorageConfig>>,
    },
    /// AWS Glue's catalog: the role the task runs as signs the catalog's requests and opens the tables' files.
    Role {
        /// The catalog's Region, and its tables' bucket's.
        region: String,
        /// As [`Self::Client`]'s.
        objects: Option<Box<foundation_outbox::object_storage::R2ObjectStorageConfig>>,
    },
}

impl LakehouseRead {
    /// The catalog of [`read_catalog_config`] and the read-only key pair, with this release's
    /// extensions.
    ///
    /// # Errors
    /// Returns an error when a setting is missing; the error never carries a credential.
    pub fn from_env() -> anyhow::Result<Self> {
        let settings =
            foundation_publisher_core::lakehouse_catalog::CatalogSettings::reader_from_env()
                .context("failed to configure the lakehouse catalog for a DuckDB read")?;
        // A lane that names no prefix of its own reads tables only.
        let objects = || {
            foundation_outbox::object_storage::R2ObjectStorageConfig::lakehouse_reader_from_env()
                .ok()
                .map(Box::new)
        };
        let access = match settings.access() {
            CatalogAccess::Token => return Self::with_catalog(&read_catalog_config()?),
            CatalogAccess::Client(client) => LakehouseReadAccess::Client {
                client: client.clone(),
                objects: objects(),
            },
            CatalogAccess::Role { region } => LakehouseReadAccess::Role {
                region: region.to_owned(),
                objects: objects(),
            },
        };
        Ok(Self {
            extensions: crate::duckdb_extensions::release_directory()?,
            catalog_uri: settings.config.catalog_uri,
            warehouse: settings.config.warehouse,
            access,
        })
    }

    /// `catalog` and the read-only key pair (`R2ObjectStorageConfig::lakehouse_reader_from_env`),
    /// for a reader that has loaded its catalog settings itself.
    ///
    /// # Errors
    /// Returns an error when a setting is missing; the error never carries a credential.
    pub fn with_catalog(
        catalog: &lakehouse_infrastructure::LakehouseCatalogConfig,
    ) -> anyhow::Result<Self> {
        let storage =
            foundation_outbox::object_storage::R2ObjectStorageConfig::lakehouse_reader_from_env()
                .context(
                "failed to configure lakehouse R2 reads with the reader pair for a DuckDB read",
            )?;
        Ok(Self {
            extensions: crate::duckdb_extensions::release_directory()?,
            catalog_uri: catalog.catalog_uri.clone(),
            warehouse: catalog.warehouse.clone(),
            access: LakehouseReadAccess::Keys {
                catalog_token: catalog
                    .catalog_token
                    .clone()
                    .context("the lakehouse catalog token is required")?,
                s3_endpoint: storage.endpoint,
                s3_access_key_id: storage.access_key_id,
                s3_secret_access_key: storage.secret_access_key,
            },
        })
    }

    /// The statement that makes the catalog's secret, the one that attaches it with `access`, and the pair of the
    /// lane's own objects.
    fn statements(
        &self,
        access: &str,
    ) -> anyhow::Result<(
        String,
        String,
        Option<&foundation_outbox::object_storage::R2ObjectStorageConfig>,
    )> {
        let (warehouse, uri) = (&self.warehouse, &self.catalog_uri);
        plain([warehouse, uri])?;
        Ok(match &self.access {
            LakehouseReadAccess::Keys {
                catalog_token,
                s3_endpoint,
                s3_access_key_id,
                s3_secret_access_key,
            } => {
                plain([
                    catalog_token,
                    s3_endpoint,
                    s3_access_key_id,
                    s3_secret_access_key,
                ])?;
                let endpoint = s3_endpoint
                    .trim_start_matches("https://")
                    .trim_end_matches('/');
                let secrets = format!(
                    "CREATE SECRET lakehouse_catalog (TYPE iceberg, TOKEN '{catalog_token}'); \
                     CREATE SECRET lakehouse_objects (TYPE s3, KEY_ID '{s3_access_key_id}', \
                     SECRET '{s3_secret_access_key}', ENDPOINT '{endpoint}', URL_STYLE 'path', REGION 'auto')"
                );
                (secrets, attach_lakehouse(warehouse, uri, access), None)
            }
            LakehouseReadAccess::Client { client, objects } => {
                plain([
                    &client.client_id,
                    &client.client_secret,
                    &client.token_uri,
                    &client.scope,
                ])?;
                // The process's token of the client when it holds one (a step handed its run's, or its
                // own Rust catalog's): the stage starts with it and asks the client's endpoint only
                // when it expires or is refused, not once a stage (2026-12-10: 26 of 190 tokens an
                // hour, W136).
                let token = foundation_publisher_core::lakehouse_rest_catalog::kept_token(
                    &client.token_uri,
                    &client.client_id,
                    &client.scope,
                )
                .filter(|(token, _)| !token.contains(QUOTE))
                .map_or_else(String::new, |(token, attached)| {
                    format!("TOKEN '{token}', EXPIRES_IN {attached}, ")
                });
                let secret = format!(
                    "CREATE SECRET lakehouse_catalog (TYPE iceberg, {token}CLIENT_ID '{}', CLIENT_SECRET '{}', \
                     OAUTH2_SERVER_URI '{}', OAUTH2_SCOPE '{}')",
                    client.client_id, client.client_secret, client.token_uri, client.scope
                );
                (
                    secret,
                    attach_lakehouse_vended(warehouse, uri, access),
                    objects.as_deref(),
                )
            }
            LakehouseReadAccess::Role { region, objects } => {
                plain([region])?;
                (
                    role_secret(region),
                    attach_lakehouse_glue(warehouse, access),
                    objects.as_deref(),
                )
            }
        })
    }
}

/// Refuses a setting that cannot stand between a statement's quotes.
fn plain<const N: usize>(values: [&String; N]) -> anyhow::Result<()> {
    ensure!(
        values
            .iter()
            .all(|value| !value.is_empty() && !value.contains(QUOTE)),
        "a lakehouse read setting is empty or holds a quote"
    );
    Ok(())
}

/// The catalog settings a stage reads with: the read-only token when the environment holds one,
/// the unit's own token otherwise.
///
/// The fallback is for a unit that loads no read-only catalog token;
/// there `DuckDB` still cannot
/// write, for the catalog is attached `READ_ONLY` and the data files are read with the read-only
/// pair. An AWS task holds the read-only token, because [`LakehouseRead::settings`] names it.
///
/// # Errors
/// Returns an error when a setting is missing or invalid.
pub fn read_catalog_config() -> anyhow::Result<lakehouse_infrastructure::LakehouseCatalogConfig> {
    use lakehouse_infrastructure::LakehouseCatalogConfig;
    Ok(
        if settings::one(LakehouseCatalogConfig::READER_TOKEN_ENV)?.is_some() {
            LakehouseCatalogConfig::reader_from_env()?
        } else {
            LakehouseCatalogConfig::from_env()?
        },
    )
}

/// One transform's `DuckDB` and the directory its staged files and spill live in.
///
/// Dropping it removes the directory, so a staged file is committed (uploaded) before that.
pub struct DuckDbParquetStage {
    connection: Connection,
    directory: tempfile::TempDir,
}

/// Says, as the stage closes, how many bytes its directory holds (its database, the staged files
/// it has not dropped, its spill): the measurement a job's `disk_measured` is taken from, by a pull
/// request that copies the logged value into its definition (nothing is kept between runs).
impl Drop for DuckDbParquetStage {
    fn drop(&mut self) {
        use std::io::Write as _;
        if let Ok(bytes) = directory_bytes(self.directory.path()) {
            // The journal keeps it whatever the log filter (the publisher logs errors only by default).
            let _ = writeln!(
                std::io::stderr().lock(),
                "duckdb stage closed: disk_bytes={bytes} ({})",
                self.directory.path().display()
            );
        }
    }
}

impl DuckDbParquetStage {
    /// Opens an in-memory `DuckDB` whose only file access is a new directory under `parent`.
    ///
    /// # Errors
    /// Returns an error when the directory cannot be made or `DuckDB` refuses the configuration.
    pub fn open(parent: &Path) -> anyhow::Result<Self> {
        Self::open_with(parent, |_| Ok(()))
    }

    /// [`Self::open`] with `load` run before the stage gives up external access (`DuckDB` loads
    /// no extension after it): a test loads what [`Self::open_reading_lakehouse`] would.
    pub(crate) fn open_with(
        parent: &Path,
        load: impl FnOnce(&Connection) -> anyhow::Result<()>,
    ) -> anyhow::Result<Self> {
        std::fs::create_dir_all(parent)?;
        let directory = tempfile::Builder::new()
            .prefix(".duckdb-stage-")
            .tempdir_in(parent)?;
        let root = sql_path(directory.path())?;
        let connection = open_engine(None, Some(&directory.path().join("spill")))?;
        load(&connection)?;
        // The stage directory is the only place a statement may read or write.
        connection.execute_batch(&format!(
            "SET allowed_directories=['{root}']; SET enable_external_access=false"
        ))?;
        Ok(Self {
            connection,
            directory,
        })
    }

    /// The stage's own directory: the only place an [`Self::open`] stage may read, so a lane writes
    /// the files `DuckDB` reads here (a provider's CSV made UTF-8, `provider_csv`), and a test the
    /// files it reads.
    pub(crate) fn directory(&self) -> &Path {
        self.directory.path()
    }

    /// Opens a `DuckDB` that reads the lakehouse on R2 through its own Iceberg reader, attached as
    /// `LAKEHOUSE_CATALOG`.
    ///
    /// The release's extensions are loaded by path (`duckdb_extensions`) and nothing is
    /// installed or auto-loaded. Unlike [`Self::open`] the database is a file in the stage
    /// directory, so a group's intermediate tables spill to disk instead of the buffer, and
    /// external access stays on: reading R2 is the point. The reads are by the keys given, never
    /// by credentials the catalog vends (a read token is refused them), and the catalog is
    /// attached [`LAKEHOUSE_ACCESS`]: no statement of the stage can write it.
    ///
    /// # Errors
    /// Returns an error when the directory cannot be made, an extension does not load, a setting
    /// holds a quote, or the catalog refuses the token. The error never carries a credential.
    pub fn open_reading_lakehouse(parent: &Path, read: &LakehouseRead) -> anyhow::Result<Self> {
        Self::open_lakehouse(parent, read, LAKEHOUSE_ACCESS)
    }

    /// [`Self::open_reading_lakehouse`] with the catalog attached read-write
    /// ([`CURRENT_TABLE_ACCESS`]): only the keeper of current tables opens it.
    ///
    /// # Errors
    /// As [`Self::open_reading_lakehouse`].
    pub fn open_keeping_current_tables(
        parent: &Path,
        read: &LakehouseRead,
    ) -> anyhow::Result<Self> {
        Self::open_lakehouse(parent, read, CURRENT_TABLE_ACCESS)
    }

    fn open_lakehouse(parent: &Path, read: &LakehouseRead, access: &str) -> anyhow::Result<Self> {
        std::fs::create_dir_all(parent)?;
        let directory = tempfile::Builder::new()
            .prefix(".duckdb-stage-")
            .tempdir_in(parent)?;
        let connection = open_engine(
            Some(&directory.path().join("stage.duckdb")),
            Some(&directory.path().join("spill")),
        )?;
        crate::duckdb_extensions::load(&connection, &read.extensions)?;
        connection.execute_batch(&r2_read_settings()?)?;
        let (secret, attach, objects) = read.statements(access)?;
        // DuckDB's message for a failed statement repeats the statement: a secret's is dropped, since it
        // holds the credential; an attach's is kept, since it holds none and is the only word of why
        // (2026-12-17: a lane's first attach failed and said nothing more).
        connection
            .execute_batch(&secret)
            .map_err(|_| anyhow::anyhow!("DuckDB refused the lakehouse credentials"))?;
        connection.execute_batch(&attach).map_err(|error| {
            anyhow::anyhow!("DuckDB could not attach the lakehouse catalog: {error}")
        })?;
        if let Some(objects) = objects {
            connection
                .execute_batch(&object_secret(objects)?)
                .map_err(|_| anyhow::anyhow!("DuckDB refused the lane's object credentials"))?;
        }
        Ok(Self {
            connection,
            directory,
        })
    }

    /// Holds a lakehouse stage to `tables` (each its name and its folder in the lakehouse), to the folder
    /// `kept` of the work store ([`Self::keep`]) and to the catalog at `catalog_uri` for as long as it is
    /// open: no other address and no other file is read or written, no extension loaded and no setting
    /// changed, by any statement after it.
    ///
    /// `DuckDB`'s own order of the statements (v2.0 "Securing `DuckDB`",
    /// <https://duckdb.org/docs/2.0/operations_manual/securing_duckdb/overview>), but for
    /// `disabled_filesystems = 'LocalFileSystem'`, which would take the spill with it: `DuckDB` allows its
    /// own database file and its spill by itself, and refuses the rest of the disk. A row of each table is
    /// read first: the certificates an HTTPS request is checked by are a file, read at the first one.
    ///
    /// # Errors
    /// A table cannot be read, an address holds a quote, or `DuckDB` refuses a setting.
    pub fn lock_to(
        &self,
        tables: &[(&str, String)],
        (store, kept): (&foundation_outbox::object_storage::WorkStoreSettings, &str),
        catalog_uri: &str,
        token_uri: Option<&str>,
    ) -> anyhow::Result<()> {
        for (table, _) in tables {
            self.json_rows(&format!("FROM {LAKEHOUSE_CATALOG}.{table} LIMIT 1"))
                .with_context(|| format!("DuckDB could not read {table}"))?;
        }
        self.connection
            .execute_batch(&work_store_secret(store)?)
            .map_err(|_| anyhow::anyhow!("DuckDB refused the work store's credentials"))?;
        let kept = store.url(kept);
        name_kept(&self.connection, &kept)?;
        let folders: Vec<&str> = tables
            .iter()
            .map(|(_, folder)| folder.as_str())
            .chain([catalog_uri, &kept])
            .collect();
        lock_connection(&self.connection, &folders, token_uri.as_slice())
    }

    /// Refuses a text that, read as one relation, is anything but `SELECT`s.
    ///
    /// A statement slipped in after a closing bracket would run too, and a `CREATE SECRET` can send an
    /// allowed folder's name to another address. `DuckDB`'s own parser says what the text is
    /// (`json_serialize_sql`, which takes `SELECT` alone).
    ///
    /// # Errors
    /// The parser's word for it.
    pub fn only_selects(&self, relation: &str) -> anyhow::Result<()> {
        only_selects(&self.connection, relation)
    }

    /// Writes the answer to `relation` as the Parquet file `target` and says how many rows it has. A later
    /// question reads it by name (`kept`, [`Self::lock_to`]).
    ///
    /// # Errors
    /// The question fails, or the stage may not write there.
    pub fn keep(&self, relation: &str, target: &str) -> anyhow::Result<i64> {
        keep(&self.connection, relation, target)
    }

    /// The connection a transform loads its inputs into and computes on.
    #[must_use]
    pub const fn connection(&self) -> &Connection {
        &self.connection
    }

    /// The rows `query` answers, one JSON object per row as `DuckDB`'s `to_json` writes it, for a
    /// reader that loads them somewhere else (the Silver-to-Postgres loads: they read
    /// through Trino's CLI before, one JSON object per row as well).
    ///
    /// # Errors
    /// The query fails or a row cannot be rendered.
    pub fn json_rows(&self, query: &str) -> anyhow::Result<Vec<String>> {
        let mut rows = Vec::new();
        self.each_json_row(query, |row| {
            rows.push(row);
            Ok(())
        })?;
        Ok(rows)
    }

    /// Each row `query` answers, as [`Self::json_rows`] renders it, handed to `each` as it is read
    /// ([`each_json_row`] on this stage's session).
    ///
    /// # Errors
    /// The query fails, a row cannot be rendered, or `each` refused one.
    pub fn each_json_row(
        &self,
        query: &str,
        each: impl FnMut(String) -> anyhow::Result<()>,
    ) -> anyhow::Result<()> {
        each_json_row(&self.connection, query, each)
    }

    /// Writes the rows of `query` as one Parquet file carrying the table's field ids.
    ///
    /// `query` returns one column per column of `shape`, by name; `name` names the file for the
    /// commit.
    ///
    /// A query that lacks a column of the table fails in `DuckDB`; whether the rows are fit to be
    /// appended (types, nulls in required columns, one partition per file) is the commit's to
    /// refuse.
    ///
    /// # Errors
    /// Returns an error when a column name is not a plain identifier or `DuckDB` fails the copy.
    pub fn write(&self, shape: &TableShape, query: &str, name: &str) -> anyhow::Result<StagedFile> {
        let (columns, field_ids) = copy_columns(shape, name)?;
        let local_path = self.directory.path().join(format!("{name}.parquet"));
        let target = sql_path(&local_path)?;
        self.connection
            .execute_batch(&format!(
                "COPY (SELECT {columns} FROM ({query})) TO '{target}' \
                 (FORMAT parquet, COMPRESSION zstd, FIELD_IDS {{{field_ids}}})"
            ))
            .with_context(|| format!("DuckDB failed to stage {name}.parquet"))?;
        Ok(StagedFile {
            local_path,
            name: name.to_owned(),
        })
    }

    /// [`Self::write`] of a query whose rows were counted: `rows`, which its file must hold.
    ///
    /// # Errors
    /// What [`Self::write`] refuses, or a file that holds another number of rows.
    pub fn write_counted(
        &self,
        shape: &TableShape,
        query: &str,
        name: &str,
        rows: u64,
    ) -> anyhow::Result<StagedFile> {
        let file = self.write(shape, query, name)?;
        let held: u64 = self.connection.query_row(
            &format!(
                "SELECT num_rows::UBIGINT FROM parquet_file_metadata('{}')",
                sql_path(&file.local_path)?
            ),
            [],
            |row| row.get(0),
        )?;
        ensure!(
            held == rows,
            "{name}.parquet holds {held} rows, not the {rows} counted for it: nothing was appended"
        );
        Ok(file)
    }
}

impl DuckDbParquetStage {
    /// [`Self::write`] into files of about `max_bytes` each, named `name-0000`, `name-0001`, …:
    /// one pass over `query`, for rows too many for one file (the commit reads a file whole
    /// into memory). The split falls on row-group boundaries, so a file may
    /// run over `max_bytes` by one group. A query of no row writes no file.
    ///
    /// # Errors
    /// What [`Self::write`] refuses, or `DuckDB` fails the copy.
    pub fn write_split(
        &self,
        shape: &TableShape,
        query: &str,
        name: &str,
        max_bytes: u64,
    ) -> anyhow::Result<Vec<StagedFile>> {
        self.copy_parts(shape, query, None, name, max_bytes)
    }

    /// [`Self::write_split`] of the table `rows`, one set of files per hash bucket of its text
    /// column `key` (a table partitioned by `bucket(buckets, key)`): named `name-pNN-0000`, ….
    ///
    /// The bucket is Iceberg's own transform as `DuckDB`'s iceberg extension computes it
    /// (`iceberg_bucket`, loaded by [`Self::open_reading_lakehouse`]; the committer asks the same
    /// transform of every value), and one `COPY … PARTITION_BY` writes every bucket in one pass.
    /// A partitioned `COPY` keeps no order inside its files (measured on `DuckDB` v2.0.0, W143
    /// 2026-12-16: 3,000,000 rows `ORDER BY` two columns into four partitions, 12 of the 15 files
    /// out of order inside a row group), which a bucketed table asks none of; a write that keeps
    /// a sort order copies one partition value at a time (`silver_load_pass`).
    ///
    /// # Errors
    /// What [`Self::write_split`] refuses, a null key, or `DuckDB` fails the copy.
    pub fn write_bucketed(
        &self,
        shape: &TableShape,
        rows: &str,
        key: &str,
        buckets: u32,
        name: &str,
        max_bytes: u64,
    ) -> anyhow::Result<Vec<StagedFile>> {
        let nulls: i64 = self.connection.query_row(
            &format!("SELECT count(*) FROM {rows} WHERE {key} IS NULL"),
            [],
            |row| row.get(0),
        )?;
        ensure!(nulls == 0, "{rows} holds a null {key}");
        self.copy_parts(
            shape,
            &format!("SELECT * FROM {rows}"),
            Some(&format!("iceberg_bucket({buckets}, {key})")),
            name,
            max_bytes,
        )
    }

    /// One `COPY` of `query` into files of about `max_bytes` each, with `partition` one set of
    /// files per value of that expression. Each file's rows come from its footer, not a second read
    /// of the file: a query of no row still leaves one empty file, which is not a file to commit.
    fn copy_parts(
        &self,
        shape: &TableShape,
        query: &str,
        partition: Option<&str>,
        name: &str,
        max_bytes: u64,
    ) -> anyhow::Result<Vec<StagedFile>> {
        const PART: &str = "stage_part";
        let (columns, field_ids) = copy_columns(shape, name)?;
        let directory = self.directory.path().join(format!("{name}.parts"));
        let target = sql_path(&directory)?;
        let (select, by) = partition.map_or_else(
            || (format!("SELECT {columns} FROM ({query})"), String::new()),
            |expression| {
                (
                    format!("SELECT {columns}, {expression} AS {PART} FROM ({query})"),
                    format!(", PARTITION_BY ({PART})"),
                )
            },
        );
        self.connection
            .execute_batch(&format!(
                "COPY ({select}) TO '{target}' (FORMAT parquet, COMPRESSION zstd, \
                 FIELD_IDS {{{field_ids}}}, FILE_SIZE_BYTES {max_bytes}{by})"
            ))
            .with_context(|| format!("DuckDB failed to stage {name}"))?;
        // The rows of each file from its footer. Not `RETURN_STATS`: its `extra_info` column is a
        // VARIANT, which the Rust client cannot decode (duckdb 1.20000.1, W143 2026-12-16).
        let pattern = if partition.is_some() {
            format!("{target}/*/*.parquet")
        } else {
            format!("{target}/*.parquet")
        };
        let found: i64 = self.connection.query_row(
            &format!("SELECT count(*) FROM glob('{pattern}')"),
            [],
            |row| row.get(0),
        )?;
        // A partitioned copy of no rows writes no file at all.
        if found == 0 {
            return Ok(Vec::new());
        }
        let mut written = self
            .connection
            .prepare(&format!(
                "SELECT file_name, num_rows FROM parquet_file_metadata('{pattern}')"
            ))?
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        written.sort();
        let mut files = Vec::with_capacity(written.len());
        let mut per_part = std::collections::BTreeMap::<u32, usize>::new();
        for (path, rows) in written {
            if rows == 0 {
                continue;
            }
            let local_path = std::path::PathBuf::from(path);
            let file_name = if partition.is_some() {
                // A partitioned copy writes `<directory>/stage_part=<value>/data_<n>.parquet`.
                let part: u32 = local_path
                    .parent()
                    .and_then(Path::file_name)
                    .and_then(std::ffi::OsStr::to_str)
                    .and_then(|folder| folder.strip_prefix(PART)?.strip_prefix('='))
                    .with_context(|| format!("{} is in no partition folder", local_path.display()))?
                    .parse()?;
                let index = per_part.entry(part).or_default();
                *index += 1;
                format!("{name}-p{part:02}-{:04}", *index - 1)
            } else {
                format!("{name}-{:04}", files.len())
            };
            files.push(StagedFile {
                name: file_name,
                local_path,
            });
        }
        Ok(files)
    }
}

/// The projection and the field ids of a staged file of `shape`, after `name` and the columns are
/// checked to be plain identifiers.
fn copy_columns(shape: &TableShape, name: &str) -> anyhow::Result<(String, String)> {
    ensure!(
        !name.is_empty()
            && name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-' || byte == b'_'),
        "staged file name {name:?} must be ASCII letters, digits, '-' or '_'"
    );
    for field in &shape.fields {
        ensure!(
            !field.name.is_empty()
                && field
                    .name
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_'),
            "column {:?} is not a plain identifier",
            field.name
        );
    }
    let columns = shape
        .fields
        .iter()
        .map(|field| format!("\"{}\"", field.name))
        .collect::<Vec<_>>()
        .join(", ");
    let field_ids = shape
        .fields
        .iter()
        .map(|field| format!("\"{}\": {}", field.name, field.id))
        .collect::<Vec<_>>()
        .join(", ");
    Ok((columns, field_ids))
}

/// A pinned table reference with the nullable contract columns it lacks read as NULL.
///
/// `source` itself when it lacks none. Every pinned read that runs a contract's current-rows query
/// reads through it.
///
/// A read pinned by snapshot id has that snapshot's schema, so a table that gained a nullable
/// column after its last data commit is read without it, and the contract's current-rows query
/// names a column the read does not have. On 2026-11-19 the first Onbid load here refused the
/// register titles for lacking their removal column. Iceberg reads such a column as null from every file
/// written before it; this is the same answer (Spark: `platform_contracts.with_contract_columns`).
/// A required column is never invented: a query that names one the read lacks fails in `DuckDB`.
///
/// # Errors
/// `DuckDB` cannot describe `source`, or it lacks a nullable column whose type has no null reader
/// here.
pub fn with_contract_columns(
    connection: &Connection,
    contract: &LakehouseTableContract,
    source: &str,
) -> anyhow::Result<String> {
    let have = connection
        .prepare(&format!("DESCRIBE SELECT * FROM {source}"))
        .with_context(|| format!("DuckDB could not describe {source}"))?
        .query_map([], |row| row.get::<_, String>(0))?
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    let mut added = Vec::new();
    for column in contract.columns {
        if column.required || have.contains(column.name) {
            continue;
        }
        let Some(sql_type) = duckdb_type(column.logical_type) else {
            anyhow::bail!(
                "{} ({source}) lacks {}, and a {} column has no null reader",
                contract.table_name,
                column.name,
                column.logical_type
            );
        };
        added.push(format!("CAST(NULL AS {sql_type}) AS \"{}\"", column.name));
    }
    if added.is_empty() {
        return Ok(source.to_owned());
    }
    Ok(format!("(SELECT *, {} FROM {source})", added.join(", ")))
}

/// `contract`'s table as one that holds no row, with every contract column.
///
/// # Errors
/// A column whose type has no null reader here.
pub fn no_rows_of(contract: &LakehouseTableContract) -> anyhow::Result<String> {
    let columns = contract
        .columns
        .iter()
        .map(|column| {
            let sql_type = duckdb_type(column.logical_type)
                .with_context(|| format!("a {} column has no null reader", column.logical_type))?;
            Ok(format!("CAST(NULL AS {sql_type}) AS \"{}\"", column.name))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    Ok(format!("(SELECT {} WHERE false)", columns.join(", ")))
}

/// The `DuckDB` type of a contract column's logical type; `None` for one it has no reader for.
pub(crate) fn duckdb_type(logical_type: &str) -> Option<&str> {
    Some(match logical_type {
        "string" => "VARCHAR",
        "int" => "INTEGER",
        "long" => "BIGINT",
        "double" => "DOUBLE",
        "boolean" => "BOOLEAN",
        "date" => "DATE",
        "timestamp" => "TIMESTAMPTZ",
        "binary" => "BLOB",
        decimal if decimal.starts_with("decimal(") => decimal,
        _ => return None,
    })
}

/// The columns of `contract` as SQL names them: quoted, for one may be a word SQL keeps (`check`).
pub(crate) fn sql_columns(contract: &LakehouseTableContract) -> Vec<String> {
    contract
        .columns
        .iter()
        .map(|column| format!("\"{}\"", column.name))
        .collect()
}

/// An empty table `name` in the stage with exactly the columns of `contract`, each of its type.
///
/// The shape a load holds a lakehouse table's rows in (`silver_load_pass`), and a test's stand-in
/// for the table, whose shape a lane's SQL must not assume beyond its contract.
///
/// # Errors
/// A column of a type `DuckDB` has no reader for here, or a `DuckDB` failure.
pub fn create_contract_table(
    connection: &Connection,
    contract: &LakehouseTableContract,
    name: &str,
) -> anyhow::Result<()> {
    let columns = contract
        .columns
        .iter()
        .map(|column| {
            let sql_type = duckdb_type(column.logical_type)
                .with_context(|| format!("a {} column has no reader", column.logical_type))?;
            // Quoted: a column may be a word SQL keeps (`check`).
            Ok(format!("\"{}\" {sql_type}", column.name))
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    connection.execute_batch(&format!(
        "CREATE OR REPLACE TABLE {name} ({})",
        columns.join(", ")
    ))?;
    Ok(())
}

/// [`create_contract_table`] filled by `rows` (a query naming any of its columns; every other
/// column is NULL).
///
/// # Errors
/// As [`create_contract_table`].
#[cfg(test)]
pub(crate) fn contract_table(
    connection: &Connection,
    contract: &LakehouseTableContract,
    name: &str,
    rows: &str,
) -> anyhow::Result<()> {
    create_contract_table(connection, contract, name)?;
    connection.execute_batch(&format!("INSERT INTO {name} BY NAME {rows};"))?;
    Ok(())
}

#[cfg(test)]
mod tests;

/// `'text'` as a SQL literal.
pub(crate) fn literal(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// `instant` as a SQL expression.
pub(crate) fn epoch(instant: DateTime<Utc>) -> String {
    format!("to_timestamp({})", instant.timestamp())
}

pub(crate) fn column_names(contract: &LakehouseTableContract) -> Vec<&'static str> {
    contract.columns.iter().map(|column| column.name).collect()
}

/// The rows of `query` (a relation, or one with its `WHERE`).
pub(crate) fn count(stage: &DuckDbParquetStage, query: &str) -> anyhow::Result<u64> {
    let value: i64 =
        stage
            .connection()
            .query_row(&format!("SELECT count(*) FROM {query}"), [], |row| {
                row.get(0)
            })?;
    Ok(u64::try_from(value)?)
}
