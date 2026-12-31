use std::{collections::HashMap, sync::Arc};

use async_trait::async_trait;
use iceberg::{
    spec::{
        NestedField, Operation, PrimitiveType, Schema, Snapshot, SnapshotReference,
        SnapshotRetention, Summary, TableMetadata, TableMetadataBuilder, Type,
    },
    TableCreation, TableIdent,
};
use lakehouse_domain::LakehouseError;
use lakehouse_infrastructure::{
    IcebergRestCatalog, LakehouseCatalogClient, LakehouseCatalogConfig, LakehouseCatalogProvider,
    TableMetadataSource,
};

use super::{load_table_answer, table_ident, CatalogSettings, OBJECT_KEY_PAIRS, SDK_KEYS};

fn lakekeeper() -> LakehouseCatalogConfig {
    LakehouseCatalogConfig {
        provider: LakehouseCatalogProvider::IcebergRest,
        catalog_uri: "http://catalog.invalid:8181/catalog".to_owned(),
        warehouse: "fixture-warehouse".to_owned(),
        catalog_token: None,
    }
}

fn client() -> LakehouseCatalogClient {
    LakehouseCatalogClient {
        client_id: "fixture-client".to_owned(),
        client_secret: "fixture-secret-value".to_owned(),
        token_uri: "https://issuer.invalid/oauth2/token".to_owned(),
        scope: "catalog-fixture/catalog".to_owned(),
    }
}

fn nothing_set(_: &str) -> bool {
    false
}

#[test]
fn lakekeeper_mode_opens_with_the_client_and_vended_credentials_only() -> anyhow::Result<()> {
    let settings = CatalogSettings::checked(lakekeeper(), Some(client()), nothing_set)?;
    let storage = [(
        "s3.access-key-id".to_owned(),
        "fixture-static-key".to_owned(),
    )];
    let properties = settings.properties(&storage);
    assert_eq!(
        properties.get("credential").map(String::as_str),
        Some("fixture-client:fixture-secret-value")
    );
    assert_eq!(
        properties.get("oauth2-server-uri").map(String::as_str),
        Some("https://issuer.invalid/oauth2/token")
    );
    assert_eq!(
        properties.get("scope").map(String::as_str),
        Some("catalog-fixture/catalog")
    );
    assert_eq!(
        properties
            .get("header.X-Iceberg-Access-Delegation")
            .map(String::as_str),
        Some("vended-credentials")
    );
    assert!(
        properties
            .keys()
            .all(|key| !key.starts_with("s3.") && key != "token"),
        "no storage key and no token beside the client: {:?}",
        properties.keys().collect::<Vec<_>>()
    );
    Ok(())
}

#[test]
fn the_current_catalog_keeps_its_token_and_storage_settings() -> anyhow::Result<()> {
    let config = LakehouseCatalogConfig {
        provider: LakehouseCatalogProvider::R2DataCatalog,
        catalog_token: Some("fixture-token".to_owned()),
        ..lakekeeper()
    };
    let settings = CatalogSettings::checked(config, None, nothing_set)?;
    let storage = [(
        "s3.access-key-id".to_owned(),
        "fixture-static-key".to_owned(),
    )];
    let properties = settings.properties(&storage);
    assert_eq!(
        properties.get("token").map(String::as_str),
        Some("fixture-token")
    );
    assert_eq!(
        properties.get("s3.access-key-id").map(String::as_str),
        Some("fixture-static-key")
    );
    assert!(!properties.contains_key("credential"));
    Ok(())
}

#[test]
fn lakekeeper_mode_refuses_a_static_key_a_token_or_another_provider() {
    for name in SDK_KEYS {
        let refused = CatalogSettings::checked(lakekeeper(), Some(client()), |set| set == *name);
        assert!(
            refused.is_err(),
            "{name} set beside the client must be refused"
        );
    }
    for (key, session, process) in OBJECT_KEY_PAIRS {
        let static_pair = CatalogSettings::checked(lakekeeper(), Some(client()), |set| set == *key);
        assert!(static_pair.is_err(), "{key} alone is a static key");
        // W109g: a session token alone expires within a long run (the ILIS rebuild, 2026-12-02).
        let one_shot = CatalogSettings::checked(lakekeeper(), Some(client()), |set| {
            set == *key || set == *session
        });
        assert!(
            one_shot.is_err(),
            "{key} with {session} but no {process} is a one-shot key"
        );
        for renewed in [&[*key, *process][..], &[*key, *session, *process][..]] {
            let short = CatalogSettings::checked(lakekeeper(), Some(client()), |set| {
                renewed.contains(&set)
            });
            assert!(
                short.is_ok(),
                "{key} with {process} is the issuing function's short credential, renewed"
            );
        }
    }
    let with_token = LakehouseCatalogConfig {
        catalog_token: Some("fixture-token".to_owned()),
        ..lakekeeper()
    };
    assert!(CatalogSettings::checked(with_token, Some(client()), nothing_set).is_err());
    let basin = LakehouseCatalogConfig {
        provider: LakehouseCatalogProvider::R2DataCatalog,
        ..lakekeeper()
    };
    assert!(CatalogSettings::checked(basin, Some(client()), nothing_set).is_err());
}

fn glue() -> LakehouseCatalogConfig {
    LakehouseCatalogConfig {
        provider: LakehouseCatalogProvider::AwsGlue,
        catalog_uri: "https://glue.ap-northeast-2.amazonaws.com/iceberg".to_owned(),
        warehouse: "000000000000".to_owned(),
        catalog_token: None,
    }
}

#[test]
fn a_run_on_aws_glue_is_known_by_its_role_and_holds_no_key() -> anyhow::Result<()> {
    let settings = CatalogSettings::checked(glue(), None, nothing_set)?;
    let storage = [(
        "s3.access-key-id".to_owned(),
        "fixture-static-key".to_owned(),
    )];
    let mut properties: Vec<_> = settings.properties(&storage).into_iter().collect();
    properties.sort();
    let expected = [
        ("client.region", "ap-northeast-2"),
        ("rest.signing-name", "glue"),
        ("rest.signing-region", "ap-northeast-2"),
        ("rest.sigv4-enabled", "true"),
        ("uri", "https://glue.ap-northeast-2.amazonaws.com/iceberg"),
        ("warehouse", "000000000000"),
    ];
    assert_eq!(
        properties,
        expected.map(|(name, value)| (name.to_owned(), value.to_owned()))
    );

    for name in SDK_KEYS {
        assert!(CatalogSettings::checked(glue(), None, |set| set == *name).is_err());
    }
    let elsewhere = LakehouseCatalogConfig {
        catalog_uri: "https://catalog.invalid/iceberg".to_owned(),
        ..glue()
    };
    let with_token = LakehouseCatalogConfig {
        catalog_token: Some("fixture-token".to_owned()),
        ..glue()
    };
    for refused in [elsewhere, with_token] {
        assert!(CatalogSettings::checked(refused, None, nothing_set).is_err());
    }
    assert!(CatalogSettings::checked(glue(), Some(client()), nothing_set).is_err());
    Ok(())
}

#[test]
fn a_static_key_on_the_current_catalog_is_its_business() -> anyhow::Result<()> {
    let config = LakehouseCatalogConfig {
        provider: LakehouseCatalogProvider::R2DataCatalog,
        catalog_token: Some("fixture-token".to_owned()),
        ..lakekeeper()
    };
    CatalogSettings::checked(config, None, |_| true)?;
    Ok(())
}

#[test]
fn table_names_become_iceberg_identifiers() -> anyhow::Result<()> {
    let ident = table_ident(lakehouse_domain::TableName::fixture("silver.fixture_reads"))?;
    assert_eq!(ident.name(), "fixture_reads");
    assert_eq!(ident.namespace().to_url_string(), "silver");
    assert!(table_ident(lakehouse_domain::TableName::fixture("fixture_reads")).is_err());
    assert!(table_ident(lakehouse_domain::TableName::fixture("silver.")).is_err());
    Ok(())
}

/// iceberg-rust's metadata of a table whose one snapshot recorded one loaded object.
fn one_load() -> anyhow::Result<TableMetadata> {
    let schema = Schema::builder()
        .with_fields(vec![NestedField::required(
            1,
            "id",
            Type::Primitive(PrimitiveType::Long),
        )
        .into()])
        .build()?;
    let creation = TableCreation::builder()
        .name("fixture_reads".to_owned())
        .location("s3://fixture-bucket/tables/silver/fixture_reads".to_owned())
        .schema(schema)
        .build();
    let snapshot = Snapshot::builder()
        .with_snapshot_id(7)
        .with_sequence_number(1)
        .with_timestamp_ms(chrono::Utc::now().timestamp_millis())
        .with_manifest_list("s3://fixture-bucket/tables/silver/fixture_reads/metadata/snap-7.avro")
        .with_summary(Summary {
            operation: Operation::Append,
            additional_properties: HashMap::from([(
                "foundation.ingest-batch-objects".to_owned(),
                "fixture-object".to_owned(),
            )]),
        })
        .with_schema_id(0)
        .build();
    Ok(TableMetadataBuilder::from_table_creation(creation)?
        .add_snapshot(snapshot)?
        .set_ref(
            "main",
            SnapshotReference::new(7, SnapshotRetention::branch(None, None, None)),
        )?
        .build()?
        .metadata)
}

#[derive(Debug)]
struct Loaded(serde_json::Value);

#[async_trait]
impl TableMetadataSource for Loaded {
    async fn load_table(
        &self,
        table_name: lakehouse_domain::TableName,
    ) -> Result<Option<serde_json::Value>, LakehouseError> {
        Ok((table_name == "silver.fixture_reads").then(|| self.0.clone()))
    }

    async fn authorize(&self, request: &mut reqwest::Request) -> Result<(), LakehouseError> {
        request.headers_mut().insert(
            reqwest::header::AUTHORIZATION,
            reqwest::header::HeaderValue::from_static("Bearer fixture-session"),
        );
        Ok(())
    }
}

#[tokio::test]
async fn iceberg_rust_metadata_reads_as_the_rest_answer() -> anyhow::Result<()> {
    let answer = load_table_answer(
        Some("s3://fixture-bucket/tables/silver/fixture_reads/metadata/00001.json"),
        &one_load()?,
    )?;
    let catalog = IcebergRestCatalog::with_table_source(lakekeeper(), Arc::new(Loaded(answer)))?;
    let ingested = catalog
        .load_ingested_batch_objects(lakehouse_domain::TableName::fixture("silver.fixture_reads"))
        .await?
        .ok_or_else(|| anyhow::anyhow!("the table should exist"))?;
    assert_eq!(ingested.into_iter().collect::<Vec<_>>(), ["fixture-object"]);
    let current = catalog
        .load_current_snapshot_manifest_list(lakehouse_domain::TableName::fixture(
            "silver.fixture_reads",
        ))
        .await?
        .ok_or_else(|| anyhow::anyhow!("the snapshot should exist"))?;
    assert_eq!(current.snapshot_id, 7);
    assert!(current.manifest_list_location.ends_with("snap-7.avro"));
    Ok(())
}

const TABLE_PATH: &str = "/catalog/v1/fixture-prefix/namespaces/silver/tables/fixture_reads";
const BEARER: &str = "Bearer fixture-access-token";

/// Lakekeeper refuses every call without the client's bearer. A Lakekeeper-mode client must carry it
/// on iceberg-rust's calls (config, load) and on the ones this repository makes itself: the
/// catalog's prefix and the ref commit (`commit_table`) that every tag and branch move goes through.
#[tokio::test]
async fn a_lakekeeper_client_carries_its_token_on_a_tag_commit() -> anyhow::Result<()> {
    use wiremock::{
        matchers::{header, method, path},
        Mock, MockServer, ResponseTemplate,
    };

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": "fixture-access-token", "token_type": "bearer", "expires_in": 3600
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/catalog/v1/config"))
        .and(header("authorization", BEARER))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "defaults": {}, "overrides": {"prefix": "fixture-prefix"}
        })))
        .mount(&server)
        .await;
    let mut answer = load_table_answer(
        Some("s3://fixture-bucket/tables/silver/fixture_reads/metadata/00001.json"),
        &one_load()?,
    )?;
    answer["config"] = serde_json::json!({"s3.region": "auto", "s3.endpoint": server.uri()});
    Mock::given(method("GET"))
        .and(path(TABLE_PATH))
        .and(header("authorization", BEARER))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(TABLE_PATH))
        .and(header("authorization", BEARER))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .expect(1)
        .named("the tag commit with the client's bearer")
        .mount(&server)
        .await;

    let settings = CatalogSettings::checked(
        LakehouseCatalogConfig {
            catalog_uri: format!("{}/catalog", server.uri()),
            ..lakekeeper()
        },
        Some(LakehouseCatalogClient {
            token_uri: format!("{}/oauth2/token", server.uri()),
            ..client()
        }),
        nothing_set,
    )?;
    settings
        .rest_catalog()
        .await?
        .create_tag(
            lakehouse_domain::TableName::fixture("silver.fixture_reads"),
            "fixture-pin",
            7,
        )
        .await?;
    Ok(())
}

/// iceberg-rust's own calls: a 503 to a read is asked again, one to a commit is not.
#[tokio::test]
async fn a_read_the_catalog_answers_503_is_asked_again_and_a_commit_is_not() -> anyhow::Result<()> {
    use iceberg::transaction::{ApplyTransactionAction, Transaction};
    use wiremock::{
        matchers::{method, path},
        Mock, MockServer, ResponseTemplate,
    };

    let server = MockServer::start().await;
    let config = "/catalog/v1/config";
    for read in [config, TABLE_PATH] {
        Mock::given(method("GET"))
            .and(path(read))
            .respond_with(ResponseTemplate::new(503))
            .up_to_n_times(2)
            .expect(2)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path(config))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "defaults": {}, "overrides": {"prefix": "fixture-prefix"}
        })))
        .mount(&server)
        .await;
    let answer = load_table_answer(
        Some("s3://fixture-bucket/tables/silver/fixture_reads/metadata/00001.json"),
        &one_load()?,
    )?;
    Mock::given(method("GET"))
        .and(path(TABLE_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(answer))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(TABLE_PATH))
        .respond_with(ResponseTemplate::new(503))
        .expect(1)
        .named("the commit, once")
        .mount(&server)
        .await;

    let catalog = crate::lakehouse_rest_catalog::open(HashMap::from([
        ("uri".to_owned(), format!("{}/catalog", server.uri())),
        ("warehouse".to_owned(), "fixture".to_owned()),
    ]))
    .await?;
    let ident = TableIdent::from_strs(["silver", "fixture_reads"])?;
    let table = catalog.load_table(&ident).await?;
    let transaction = Transaction::new(&table);
    let commit = transaction
        .update_table_properties()
        .set("fixture".to_owned(), "1".to_owned())
        .apply(transaction)?;
    assert!(commit.commit(catalog.as_ref()).await.is_err());
    Ok(())
}

/// A Lakekeeper catalog and its client's token endpoint, the endpoint answering `token` and
/// expecting `exchanges` calls; the catalog lists no namespace.
async fn token_fixture(
    token: String,
    exchanges: u64,
) -> anyhow::Result<(wiremock::MockServer, CatalogSettings)> {
    use wiremock::{
        matchers::{method, path},
        Mock, MockServer, ResponseTemplate,
    };

    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/oauth2/token"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "access_token": token, "token_type": "bearer", "expires_in": 3600
        })))
        .expect(exchanges)
        .named("the client-credentials exchange")
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/catalog/v1/config"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "defaults": {}, "overrides": {"prefix": "fixture-prefix"}
        })))
        .mount(&server)
        .await;
    Mock::given(method("GET"))
        .and(path("/catalog/v1/fixture-prefix/namespaces"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(serde_json::json!({"namespaces": []})),
        )
        .mount(&server)
        .await;
    let settings = CatalogSettings::checked(
        LakehouseCatalogConfig {
            catalog_uri: format!("{}/catalog", server.uri()),
            ..lakekeeper()
        },
        Some(LakehouseCatalogClient {
            token_uri: format!("{}/oauth2/token", server.uri()),
            ..client()
        }),
        nothing_set,
    )?;
    Ok((server, settings))
}

/// A JWT whose `exp` is `seconds` from now.
fn jwt_expiring_in(seconds: i64) -> String {
    use base64::Engine as _;
    let claims = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(format!(
        r#"{{"exp":{}}}"#,
        chrono::Utc::now().timestamp() + seconds
    ));
    format!("e30.{claims}.c2ln")
}

/// Cognito bills each token: every catalog a process opens with one client, and both sessions of each
/// (iceberg-catalog-rest's init and catalog session), attach that client's one token while it lives.
#[tokio::test]
async fn the_catalogs_of_a_process_share_their_clients_token() -> anyhow::Result<()> {
    let (server, settings) = token_fixture(jwt_expiring_in(3600), 1).await?;
    for _ in 0..3 {
        let (catalog, _) =
            crate::lakehouse_rest_catalog::open_with_session(settings.properties(&[])).await?;
        catalog.list_namespaces(None).await?;
    }
    server.verify().await;
    Ok(())
}

/// A token within two minutes of its `exp` is exchanged again before the next call.
#[tokio::test]
async fn a_token_about_to_expire_is_exchanged_again() -> anyhow::Result<()> {
    let (server, settings) = token_fixture(jwt_expiring_in(60), 2).await?;
    let (catalog, _) =
        crate::lakehouse_rest_catalog::open_with_session(settings.properties(&[])).await?;
    // The config call takes a token; the list finds it about to expire and takes another.
    catalog.list_namespaces(None).await?;
    server.verify().await;
    Ok(())
}
