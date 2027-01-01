//! Glue's answers against the files they name, over the whole signed way to the catalog.

use std::{collections::HashMap, io::Write as _};

use anyhow::Context;
use iceberg::{
    spec::TableMetadataBuilder,
    transaction::{ApplyTransactionAction, Transaction},
};
use lakehouse_infrastructure::{LakehouseCatalogConfig, LakehouseCatalogProvider};
use serde_json::json;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

use super::*;
use crate::{
    lakehouse_catalog::IcebergRustTables,
    lakehouse_data_commit::{contract_layout, LakehouseDataCommitter},
    lakehouse_rest_catalog::opened,
    lakehouse_role::{tests::arrived_as_signed, tests::signing, RoleSession},
};

const CONTRACT: &lakehouse_domain::LakehouseTableContract =
    &lakehouse_domain::GOLD_PLACE_ID_REGISTRY;
const DATABASE: &str = "/iceberg/v1/catalogs/000000000000/namespaces/gold";
const TABLE: &str = "/iceberg/v1/catalogs/000000000000/namespaces/gold/tables/place_id_registry";
const FIRST: &str = "memory://lake/place_id_registry/metadata/00000-fixture.gz.metadata.json";
const SECOND: &str = "memory://lake/place_id_registry/metadata/00001-fixture.metadata.json";
const MARK: &str = "foundation.mark";

/// What Glue answers of a table registered without its columns: metadata of its own, without a schema.
fn named(metadata_file: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "metadata-location": metadata_file,
        "metadata": {"format-version": 2, "properties": {MARK: "of the answer"}}
    }))
}

/// The metadata of the table, as a file of it holds them.
fn metadata(mark: &str) -> anyhow::Result<serde_json::Value> {
    let (schema, partition, sort_order) = contract_layout(CONTRACT)?;
    let creation = TableCreation::builder()
        .name("place_id_registry".to_owned())
        .location("memory://lake/place_id_registry".to_owned())
        .schema(schema)
        .partition_spec(partition)
        .sort_order(sort_order)
        .properties(HashMap::from([(MARK.to_owned(), mark.to_owned())]))
        .build();
    let built = TableMetadataBuilder::from_table_creation(creation)?.build()?;
    Ok(serde_json::to_value(&built.metadata)?)
}

struct Glue {
    server: MockServer,
    signing: RoleSession,
    tables: GlueTables,
}

impl Glue {
    /// The catalog with one table: its first metadata file as the old catalog writes one, and the one a commit
    /// leaves.
    async fn open() -> anyhow::Result<Self> {
        let server = MockServer::start().await;
        Mock::given(path("/iceberg/v1/config"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "defaults": {}, "overrides": {"prefix": "catalogs/000000000000"}
            })))
            .mount(&server)
            .await;
        let files = FileIO::new_with_memory();
        let mut zipped = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        zipped.write_all(&serde_json::to_vec(&metadata("first")?)?)?;
        files
            .new_output(FIRST)?
            .write(zipped.finish()?.into())
            .await?;
        files
            .new_output(SECOND)?
            .write(serde_json::to_vec(&metadata("second")?)?.into())
            .await?;

        let signing = signing();
        let config = LakehouseCatalogConfig {
            provider: LakehouseCatalogProvider::AwsGlue,
            catalog_uri: format!("{}/iceberg", server.uri()),
            warehouse: "000000000000".to_owned(),
            catalog_token: None,
        };
        let properties = HashMap::from([
            ("uri".to_owned(), config.catalog_uri.clone()),
            ("warehouse".to_owned(), config.warehouse.clone()),
        ]);
        let (inner, session) = opened(properties, Some(signing.clone())).await?;
        let asked = IcebergRustTables {
            catalog: Arc::clone(&inner),
            session,
        };
        let rest = IcebergRestCatalog::with_table_source(config, Arc::new(asked))?;
        Ok(Self {
            server,
            signing,
            tables: GlueTables::new(inner, rest, files),
        })
    }

    async fn answers(&self, asked: &str, answer: ResponseTemplate, times: u64) {
        Mock::given(method(asked))
            .and(path(TABLE))
            .respond_with(answer)
            .up_to_n_times(times)
            .expect(times)
            .mount(&self.server)
            .await;
    }

    /// Commits the property `MARK` to the table through iceberg-rust.
    async fn mark(&self) -> anyhow::Result<iceberg::Result<Table>> {
        let table = self.tables.load_table(&ident()?).await?;
        let transaction = Transaction::new(&table);
        let transaction = transaction
            .update_table_properties()
            .set(MARK.to_owned(), "second".to_owned())
            .apply(transaction)?;
        Ok(transaction.commit(&self.tables).await)
    }
}

fn ident() -> iceberg::Result<TableIdent> {
    TableIdent::from_strs(["gold", "place_id_registry"])
}

fn mark(table: &Table) -> Option<&str> {
    table.metadata().properties().get(MARK).map(String::as_str)
}

#[tokio::test]
async fn a_table_is_its_file_whatever_the_answer_lacks() -> anyhow::Result<()> {
    let glue = Glue::open().await?;
    // Asked too often: Glue refuses, and the same read is asked again after a pause.
    glue.answers("GET", ResponseTemplate::new(429), 1).await;
    glue.answers("GET", named(FIRST), 1).await;
    let table = glue.tables.load_table(&ident()?).await?;
    assert_eq!(
        (mark(&table), table.metadata_location()),
        (Some("first"), Some(FIRST))
    );
    assert_eq!(
        table.metadata().current_schema().as_struct().fields().len(),
        CONTRACT.columns.len()
    );
    glue.answers("GET", ResponseTemplate::new(404), 1).await;
    let missing = glue.tables.load_table(&ident()?).await.err();
    assert_eq!(
        missing.map(|error| error.kind()),
        Some(ErrorKind::TableNotFound)
    );
    Ok(())
}

/// A commit's own answer names the file it left: a load after it may find another writer's.
#[tokio::test]
async fn a_commit_gives_the_table_it_left_and_every_request_arrives_as_it_was_signed(
) -> anyhow::Result<()> {
    let glue = Glue::open().await?;
    glue.answers("GET", named(FIRST), 3).await;
    // The first loses to another writer: iceberg-rust loads the table and commits again.
    glue.answers("POST", ResponseTemplate::new(409), 1).await;
    glue.answers("POST", named(SECOND), 1).await;
    let committed = glue.mark().await??;
    assert_eq!(
        (mark(&committed), committed.metadata_location()),
        (Some("second"), Some(SECOND))
    );
    let received = glue.server.received_requests().await.context("recorded")?;
    for request in &received {
        assert!(
            arrived_as_signed(&glue.signing, request).await?,
            "{} {}",
            request.method,
            request.url
        );
    }
    let commit = received
        .last()
        .context("the commit")?
        .body_json::<serde_json::Value>()?;
    assert_eq!(
        commit["updates"][0],
        json!({"action": "set-properties", "updates": {MARK: "second"}})
    );
    Ok(())
}

/// Glue refuses a table without a place, and reads no partitioning without its number.
#[tokio::test]
async fn a_table_is_made_beside_the_others_of_its_database_in_a_folder_of_its_own(
) -> anyhow::Result<()> {
    let glue = Glue::open().await?;
    glue.answers("GET", ResponseTemplate::new(404), 1).await;
    glue.answers("GET", named(FIRST), 1).await;
    Mock::given(method("GET"))
        .and(path(DATABASE))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "namespace": ["gold"], "properties": {"location": "s3://lake/tables/gold/"}
        })))
        .mount(&glue.server)
        .await;
    Mock::given(method("POST"))
        .and(path(format!("{DATABASE}/tables")))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "metadata-location": FIRST, "metadata": metadata("of the answer")?
        })))
        .mount(&glue.server)
        .await;
    let committer = LakehouseDataCommitter::new(Arc::new(glue.tables));
    assert!(committer.create_table_if_absent(CONTRACT).await?);
    let received = glue.server.received_requests().await.context("recorded")?;
    let asked = received
        .iter()
        .find(|request| request.method.as_str() == "POST")
        .context("the request for the table")?
        .body_json::<serde_json::Value>()?;
    let folder = asked["location"]
        .as_str()
        .and_then(|home| home.strip_prefix("s3://lake/tables/gold/place_id_registry-"))
        .context("a folder of its own")?;
    assert!(Uuid::parse_str(folder).is_ok(), "{folder}");
    assert_eq!(asked["partition-spec"]["spec-id"], 0);
    Ok(())
}

/// Whether a commit whose answer is a refusal landed is the caller's to find out, so it is never sent again.
#[tokio::test]
async fn a_commit_refused_for_asking_too_often_is_not_sent_again() -> anyhow::Result<()> {
    let glue = Glue::open().await?;
    glue.answers("GET", named(FIRST), 2).await;
    glue.answers("POST", ResponseTemplate::new(429), 1).await;
    assert!(glue.mark().await?.is_err());
    glue.server.verify().await;
    Ok(())
}
