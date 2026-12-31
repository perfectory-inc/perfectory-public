//! Contract tests for the Iceberg REST catalog adapter.
#![allow(
    clippy::disallowed_methods,
    reason = "the adapter's own tests build it directly; a run opens its catalog from its settings"
)]

use std::error::Error;

use lakehouse_application::ports::LakehouseCatalog;
use lakehouse_domain::SILVER_INDUSTRIAL_COMPLEXES;
use lakehouse_infrastructure::{
    iceberg_rest_catalog::TableChange, IcebergRestCatalog, LakehouseCatalogConfig,
    LakehouseCatalogProvider,
};
use uuid::Uuid;
use wiremock::matchers::{header, method, path, query_param};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn config(server: &MockServer) -> LakehouseCatalogConfig {
    LakehouseCatalogConfig {
        provider: LakehouseCatalogProvider::R2DataCatalog,
        catalog_uri: server.uri(),
        warehouse: "foundation-platform".to_owned(),
        catalog_token: Some("secret-token".to_owned()),
    }
}

fn config_with_uri(catalog_uri: String) -> LakehouseCatalogConfig {
    LakehouseCatalogConfig {
        provider: LakehouseCatalogProvider::R2DataCatalog,
        catalog_uri,
        warehouse: "foundation-platform".to_owned(),
        catalog_token: Some("secret-token".to_owned()),
    }
}

async fn mount_catalog_config(server: &MockServer, prefix: &str) {
    Mock::given(method("GET"))
        .and(path("/v1/config"))
        .and(query_param("warehouse", "foundation-platform"))
        .and(header("authorization", "Bearer secret-token"))
        .and(header("x-iceberg-access-delegation", "vended-credentials"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "overrides": {
                "prefix": prefix
            },
            "defaults": {}
        })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn loads_current_snapshot_through_catalog_config_prefix() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path("/v1/cloudflare-catalog-prefix/namespaces/silver/tables/industrial_complexes"))
        .and(header("authorization", "Bearer secret-token"))
        .and(header(
            "x-iceberg-access-delegation",
            "vended-credentials",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://foundation-platform-lakehouse/silver/industrial_complexes/metadata/00001.json",
            "metadata": {
                "current-snapshot-id": 123_456_789
            }
        })))
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let snapshot = catalog
        .get_current_snapshot(lakehouse_domain::TableName::fixture(
            "silver.industrial_complexes",
        ))
        .await?
        .ok_or_else(|| std::io::Error::other("table should exist"))?;

    assert_eq!(snapshot.table_name, "silver.industrial_complexes");
    assert_eq!(snapshot.snapshot_id, "123456789");
    assert_eq!(
        snapshot.metadata_location,
        "r2://foundation-platform-lakehouse/silver/industrial_complexes/metadata/00001.json"
    );
    Ok(())
}

#[tokio::test]
async fn loads_table_uuid_and_complete_snapshot_identity_set() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(
            "/v1/cloudflare-catalog-prefix/namespaces/silver/tables/parcel_boundary",
        ))
        .and(header("authorization", "Bearer secret-token"))
        .and(header(
            "x-iceberg-access-delegation",
            "vended-credentials",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://foundation-platform-lakehouse/silver/parcel_boundaries/metadata/00003.json",
            "metadata": {
                "table-uuid": "2f7bf2d1-3e08-4d1a-936e-556d8ebfd055",
                "current-snapshot-id": 841_361_364_657_368_626_i64,
                "snapshots": [
                    {"snapshot-id": 841_361_364_657_368_624_i64},
                    {"snapshot-id": 841_361_364_657_368_626_i64}
                ]
            }
        })))
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let metadata = catalog
        .get_table_metadata(lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name)
        .await?
        .ok_or_else(|| std::io::Error::other("table should exist"))?;

    assert_eq!(
        metadata.table_uuid,
        Uuid::parse_str("2f7bf2d1-3e08-4d1a-936e-556d8ebfd055")?
    );
    assert_eq!(
        metadata.snapshot_ids,
        vec![841_361_364_657_368_624, 841_361_364_657_368_626]
    );
    assert_eq!(metadata.current_snapshot_id, Some(841_361_364_657_368_626));
    assert_eq!(metadata.table_name, "silver.parcel_boundary");
    Ok(())
}

#[tokio::test]
async fn current_manifest_list_carries_the_snapshot_update_timestamp() -> Result<(), Box<dyn Error>>
{
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(
            "/v1/cloudflare-catalog-prefix/namespaces/silver/tables/parcel_boundary",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "s3://foundation-platform-lakehouse-prod/silver/parcel_boundaries/metadata/00003.json",
            "metadata": {
                "current-snapshot-id": 841_361_364_657_368_626_i64,
                "snapshots": [{
                    "snapshot-id": 841_361_364_657_368_626_i64,
                    "timestamp-ms": 1_777_777_777_000_i64,
                    "manifest-list": "s3://foundation-platform-lakehouse-prod/silver/parcel_boundaries/metadata/snap-3.avro"
                }]
            }
        })))
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let snapshot = catalog
        .load_current_snapshot_manifest_list(lakehouse_domain::SILVER_PARCEL_BOUNDARIES.table_name)
        .await?
        .ok_or_else(|| std::io::Error::other("current snapshot should exist"))?;

    assert_eq!(snapshot.snapshot_id, 841_361_364_657_368_626);
    assert_eq!(snapshot.snapshot_timestamp_ms, 1_777_777_777_000);
    Ok(())
}

#[tokio::test]
async fn accepts_catalog_uri_that_already_ends_with_v1() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(
            "/v1/cloudflare-catalog-prefix/namespaces/silver/tables/industrial_complexes",
        ))
        .and(header("authorization", "Bearer secret-token"))
        .and(header(
            "x-iceberg-access-delegation",
            "vended-credentials",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://foundation-platform-lakehouse/silver/industrial_complexes/metadata/00001.json",
            "metadata": {
                "current-snapshot-id": 123_456_789
            }
        })))
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config_with_uri(format!("{}/v1", server.uri())))?;
    let snapshot = catalog
        .get_current_snapshot(lakehouse_domain::TableName::fixture(
            "silver.industrial_complexes",
        ))
        .await?;

    assert!(snapshot.is_some());
    Ok(())
}

#[tokio::test]
async fn missing_table_returns_none_instead_of_infrastructure_error() -> Result<(), Box<dyn Error>>
{
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(
            "/v1/cloudflare-catalog-prefix/namespaces/silver/tables/industrial_complexes",
        ))
        .and(header("authorization", "Bearer secret-token"))
        .and(header("x-iceberg-access-delegation", "vended-credentials"))
        .respond_with(ResponseTemplate::new(404))
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let snapshot = catalog
        .get_current_snapshot(SILVER_INDUSTRIAL_COMPLEXES.table_name)
        .await?;

    assert!(snapshot.is_none());
    Ok(())
}

#[tokio::test]
async fn load_table_retries_transient_failures_until_success() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    // One transient 503 and one 412 (the catalog got no storage credential), then the real table.
    for transient in [503, 412] {
        Mock::given(method("GET"))
            .and(path(
                "/v1/cloudflare-catalog-prefix/namespaces/silver/tables/industrial_complexes",
            ))
            .respond_with(ResponseTemplate::new(transient))
            .up_to_n_times(1)
            .expect(1)
            .mount(&server)
            .await;
    }
    Mock::given(method("GET"))
        .and(path(
            "/v1/cloudflare-catalog-prefix/namespaces/silver/tables/industrial_complexes",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://foundation-platform-lakehouse/silver/industrial_complexes/metadata/00003.json",
            "metadata": {
                "current-snapshot-id": 42
            }
        })))
        .expect(1)
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let snapshot = catalog
        .get_current_snapshot(lakehouse_domain::TableName::fixture(
            "silver.industrial_complexes",
        ))
        .await?
        .ok_or_else(|| std::io::Error::other("table should exist after retry"))?;

    assert_eq!(snapshot.snapshot_id, "42");
    Ok(())
}

#[tokio::test]
async fn load_table_does_not_retry_malformed_json_payloads() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    // expect(1): a decode failure is fatal — only transport-level body failures retry.
    Mock::given(method("GET"))
        .and(path(
            "/v1/cloudflare-catalog-prefix/namespaces/silver/tables/industrial_complexes",
        ))
        .respond_with(
            ResponseTemplate::new(200)
                .insert_header("content-type", "application/json")
                .set_body_string("<html>not json</html>"),
        )
        .expect(1)
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let error = catalog
        .get_current_snapshot(lakehouse_domain::TableName::fixture(
            "silver.industrial_complexes",
        ))
        .await
        .err()
        .ok_or_else(|| std::io::Error::other("expected JSON decode failure"))?;

    assert!(
        !error.to_string().contains("attempts"),
        "decode failures must not be retried: {error}"
    );
    Ok(())
}

#[tokio::test]
async fn load_table_fails_fast_on_non_retryable_status() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    // expect(1): a 401 must not be retried even though the policy allows multiple attempts.
    Mock::given(method("GET"))
        .and(path(
            "/v1/cloudflare-catalog-prefix/namespaces/silver/tables/industrial_complexes",
        ))
        .respond_with(ResponseTemplate::new(401))
        .expect(1)
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let error = catalog
        .get_current_snapshot(lakehouse_domain::TableName::fixture(
            "silver.industrial_complexes",
        ))
        .await
        .err()
        .ok_or_else(|| std::io::Error::other("expected non-retryable load table failure"))?;

    assert!(
        error
            .to_string()
            .contains("Iceberg REST load table failed with status 401"),
        "unexpected error: {error}"
    );
    Ok(())
}

#[tokio::test]
async fn ensure_table_returns_existing_snapshot_without_cloudflare_business_api(
) -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path("/v1/cloudflare-catalog-prefix/namespaces/silver/tables/industrial_complex"))
        .and(header("authorization", "Bearer secret-token"))
        .and(header(
            "x-iceberg-access-delegation",
            "vended-credentials",
        ))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://foundation-platform-lakehouse/silver/industrial_complex/metadata/00002.json",
            "metadata": {
                "current-snapshot-id": "987654321"
            }
        })))
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let snapshot = catalog.ensure_table(&SILVER_INDUSTRIAL_COMPLEXES).await?;

    assert_eq!(snapshot.table_name, "silver.industrial_complex");
    assert_eq!(snapshot.snapshot_id, "987654321");
    Ok(())
}

// ---- Tags that pin a served snapshot ------------------------------------------
//
// Snapshot ids sit in the repository's synthetic namespace (`tools/semgrep/rules/public-repository-safety.yml`).

const TAGGED: i64 = 999_990_000_000_000_001;
const OTHER: i64 = 999_990_000_000_000_002;
const MERGED: i64 = 999_990_000_000_000_031;
const EQUALITY: i64 = 999_990_000_000_000_032;
const GOLD_PATH: &str = "/v1/cloudflare-catalog-prefix/namespaces/gold/tables/parcel_profile";

async fn mount_gold(server: &MockServer, refs: serde_json::Value) {
    Mock::given(method("GET"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://lakehouse/gold/parcel_profile/metadata/00002.json",
            "metadata": {
                "current-snapshot-id": OTHER,
                "snapshots": [{"snapshot-id": TAGGED}, {"snapshot-id": OTHER}],
                "refs": refs
            }
        })))
        .mount(server)
        .await;
}

const STAGED: i64 = 999_990_000_000_000_004;

#[tokio::test]
async fn ingested_batch_objects_are_the_identities_main_records() -> Result<(), Box<dyn Error>> {
    // A load staged on its branch is not in the table readers see until published.
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://lakehouse/gold/parcel_profile/metadata/00003.json",
            "metadata": {
                "current-snapshot-id": OTHER,
                "refs": {
                    "main": {"snapshot-id": OTHER, "type": "branch"},
                    "refresh_fixture": {"snapshot-id": STAGED, "type": "branch"}
                },
                "snapshots": [
                    {"snapshot-id": TAGGED, "summary": {
                        "operation": "append",
                        "foundation.ingest-batch-objects": "fixture-load-a,fixture-load-b"}},
                    {"snapshot-id": OTHER, "parent-snapshot-id": TAGGED, "summary": {"operation": "replace"}},
                    {"snapshot-id": STAGED, "parent-snapshot-id": OTHER, "summary": {
                        "operation": "append",
                        "foundation.ingest-batch-objects": "fixture-load-c"}}
                ]
            }
        })))
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    let ingested = catalog
        .load_ingested_batch_objects(lakehouse_domain::GOLD_PARCEL_PROFILE.table_name)
        .await?
        .ok_or_else(|| std::io::Error::other("table should exist"))?;
    assert_eq!(
        ingested.into_iter().collect::<Vec<_>>(),
        ["fixture-load-a", "fixture-load-b"]
    );
    Ok(())
}

#[tokio::test]
async fn an_expired_ingest_record_is_read_from_the_durable_property() -> Result<(), Box<dyn Error>>
{
    // The snapshot that appended fixture-load-a is expired; the maintenance job had
    // copied its record into a table property first, so the object still reads as loaded.
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://lakehouse/gold/parcel_profile/metadata/00005.json",
            "metadata": {
                "current-snapshot-id": OTHER,
                "refs": {"main": {"snapshot-id": OTHER, "type": "branch"}},
                "properties": {
                    format!("foundation.ingest-batch-objects.{TAGGED}"): "fixture-load-a,fixture-load-b",
                    "foundation.edition.202610": "1"
                },
                "snapshots": [
                    {"snapshot-id": OTHER, "summary": {
                        "operation": "append",
                        "foundation.ingest-batch-objects": "fixture-load-c"}}
                ]
            }
        })))
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    let ingested = catalog
        .load_ingested_batch_objects(lakehouse_domain::GOLD_PARCEL_PROFILE.table_name)
        .await?
        .ok_or_else(|| std::io::Error::other("table should exist"))?;
    assert_eq!(
        ingested.into_iter().collect::<Vec<_>>(),
        ["fixture-load-a", "fixture-load-b", "fixture-load-c"]
    );
    Ok(())
}

#[tokio::test]
async fn the_ingest_commit_log_names_each_load_s_snapshot_and_every_held_instant(
) -> Result<(), Box<dyn Error>> {
    // `unit_official_price.batch_commit_order`'s reads: main's records (a staged branch's not), the
    // durable copy of an expired one, and every held snapshot with its parent and instant. A copy its
    // own commit wrote is named by its batch token: a live one is the summary's, an
    // expired one has no place in the order.
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://lakehouse/gold/parcel_profile/metadata/00006.json",
            "metadata": {
                "current-snapshot-id": OTHER,
                "refs": {
                    "main": {"snapshot-id": OTHER, "type": "branch"},
                    "refresh_fixture": {"snapshot-id": STAGED, "type": "branch"}
                },
                "properties": {
                    "foundation.ingest-batch-objects.71": "fixture-load-a",
                    "foundation.ingest-batch-objects.cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc": "fixture-load-c",
                    "foundation.ingest-batch-objects.eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee": "fixture-load-e"
                },
                "snapshots": [
                    {"snapshot-id": TAGGED, "timestamp-ms": 1_000, "summary": {
                        "foundation.ingest-batch-objects": "fixture-load-b"}},
                    {"snapshot-id": OTHER, "parent-snapshot-id": TAGGED, "timestamp-ms": 2_000,
                     "summary": {"foundation.ingest-batch-objects": "fixture-load-c"}},
                    {"snapshot-id": STAGED, "parent-snapshot-id": OTHER, "timestamp-ms": 3_000,
                     "summary": {"foundation.ingest-batch-objects": "fixture-load-d"}}
                ]
            }
        })))
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    let log = catalog
        .load_ingest_commit_log(lakehouse_domain::GOLD_PARCEL_PROFILE.table_name)
        .await?
        .ok_or_else(|| std::io::Error::other("table should exist"))?;
    assert_eq!(log.head, Some(OTHER));
    assert_eq!(
        log.ingested.into_iter().collect::<Vec<_>>(),
        [
            ("fixture-load-a".to_owned(), 71),
            ("fixture-load-b".to_owned(), TAGGED),
            ("fixture-load-c".to_owned(), OTHER)
        ]
    );
    assert_eq!(
        log.snapshots.into_iter().collect::<Vec<_>>(),
        [
            (TAGGED, (None, 1_000)),
            (OTHER, (Some(TAGGED), 2_000)),
            (STAGED, (Some(OTHER), 3_000))
        ]
    );
    Ok(())
}

async fn mount_staged(server: &MockServer, main: i64) {
    Mock::given(method("GET"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://lakehouse/gold/parcel_profile/metadata/00004.json",
            "metadata": {
                "current-snapshot-id": main,
                "refs": {
                    "main": {"snapshot-id": main, "type": "branch"},
                    "refresh_fixture": {"snapshot-id": STAGED, "type": "branch"}
                },
                "snapshots": [
                    {"snapshot-id": TAGGED, "summary": {"operation": "append"}},
                    {"snapshot-id": OTHER, "parent-snapshot-id": TAGGED, "summary": {"operation": "replace"}},
                    {"snapshot-id": STAGED, "parent-snapshot-id": TAGGED, "summary": {"operation": "append"}}
                ]
            }
        })))
        .mount(server)
        .await;
}

#[tokio::test]
async fn a_branch_is_published_as_main_in_one_commit_only_as_a_fast_forward(
) -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    // main is still TAGGED, the snapshot the branch was staged on.
    mount_staged(&server, TAGGED).await;
    Mock::given(method("POST"))
        .and(path(GOLD_PATH))
        .and(wiremock::matchers::body_json(serde_json::json!({
            "requirements": [
                {"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": TAGGED},
                {"type": "assert-ref-snapshot-id", "ref": "refresh_fixture", "snapshot-id": STAGED}
            ],
            "updates": [
                {"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": STAGED},
                {"action": "remove-snapshot-ref", "ref-name": "refresh_fixture"}
            ]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    assert_eq!(
        catalog
            .publish_branch(
                lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                "refresh_fixture"
            )
            .await?,
        STAGED
    );
    assert!(
        catalog
            .publish_branch(
                lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                "no_such_branch"
            )
            .await
            .is_err(),
        "a missing branch was published"
    );
    // The branch is current: a resumed load keeps it.
    assert!(
        !catalog
            .remove_stale_branch(
                lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                "refresh_fixture"
            )
            .await?
    );
    Ok(())
}

/// An edition's record outlives its snapshot summary. Without it, `refuse_older_edition`
/// stops refusing an older vintage 30 days after the newer one landed.
#[tokio::test]
async fn publishing_a_branch_records_its_new_editions_as_table_properties_in_the_same_commit(
) -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://lakehouse/gold/parcel_profile/metadata/00004.json",
            "metadata": {
                "current-snapshot-id": TAGGED,
                "properties": {"foundation.edition.209908": "1"},
                "refs": {
                    "main": {"snapshot-id": TAGGED, "type": "branch"},
                    "changes_fixture": {"snapshot-id": STAGED, "type": "branch"}
                },
                "snapshots": [
                    {"snapshot-id": TAGGED, "summary": {"operation": "append", "foundation.edition": "209908"}},
                    {"snapshot-id": STAGED, "parent-snapshot-id": TAGGED,
                     "summary": {"operation": "append", "foundation.edition": "209911"}}
                ]
            }
        })))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path(GOLD_PATH))
        .and(wiremock::matchers::body_json(serde_json::json!({
            "requirements": [
                {"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": TAGGED},
                {"type": "assert-ref-snapshot-id", "ref": "changes_fixture", "snapshot-id": STAGED}
            ],
            "updates": [
                {"action": "set-snapshot-ref", "ref-name": "main", "type": "branch", "snapshot-id": STAGED},
                {"action": "remove-snapshot-ref", "ref-name": "changes_fixture"},
                {"action": "set-properties", "updates": {"foundation.edition.209911": STAGED.to_string()}}
            ]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    assert_eq!(
        catalog
            .publish_branch(
                lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                "changes_fixture"
            )
            .await?,
        STAGED
    );
    Ok(())
}

#[tokio::test]
async fn several_tables_move_in_one_commit() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    let tables = [
        lakehouse_domain::GOLD_PLACE_ID_REGISTRY.table_name,
        lakehouse_domain::GOLD_PLACE_ID_BRIDGE.table_name,
    ];
    let part = |snapshot: i64| {
        (
            serde_json::json!({"type": "assert-ref-snapshot-id", "ref": "main", "snapshot-id": snapshot}),
            serde_json::json!({"action": "set-snapshot-ref", "ref-name": "main", "type": "branch",
                               "snapshot-id": snapshot + 1}),
        )
    };
    let change = |name: &str, snapshot: i64| {
        let (requirement, update) = part(snapshot);
        serde_json::json!({"identifier": {"namespace": ["gold"], "name": name},
                           "requirements": [requirement], "updates": [update]})
    };
    Mock::given(method("POST"))
        .and(path("/v1/cloudflare-catalog-prefix/transactions/commit"))
        .and(wiremock::matchers::body_json(serde_json::json!({
            "table-changes": [change("place_id_registry", 1), change("place_id_bridge", 5)]
        })))
        .respond_with(ResponseTemplate::new(204))
        .expect(1)
        .mount(&server)
        .await;
    let changes = tables
        .into_iter()
        .zip([1, 5])
        .map(|(table, snapshot)| {
            let (requirement, update) = part(snapshot);
            TableChange {
                table,
                requirements: vec![requirement],
                updates: vec![update],
            }
        })
        .collect();
    IcebergRestCatalog::new(config(&server))?
        .commit_tables(changes)
        .await?;
    Ok(())
}

/// AWS Glue has no commit of several tables: one goes to its table's own address, under a prefix of two parts.
#[tokio::test]
async fn aws_glue_commits_a_table_at_a_time() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    Mock::given(path("/v1/config"))
        .respond_with(ResponseTemplate::new(200).set_body_json(
            serde_json::json!({"defaults": {}, "overrides": {"prefix": "catalogs/000000000000"}}),
        ))
        .mount(&server)
        .await;
    let change = |table: lakehouse_domain::TableName| TableChange {
        table,
        requirements: vec![],
        updates: vec![serde_json::json!({"action": "set-properties", "updates": {"fixture": "1"}})],
    };
    let [registry, bridge] = [
        lakehouse_domain::GOLD_PLACE_ID_REGISTRY.table_name,
        lakehouse_domain::GOLD_PLACE_ID_BRIDGE.table_name,
    ]
    .map(change);
    Mock::given(method("POST"))
        .and(path(
            "/v1/catalogs/000000000000/namespaces/gold/tables/place_id_registry",
        ))
        .and(wiremock::matchers::body_json(serde_json::json!({
            "requirements": [], "updates": registry.updates.clone()
        })))
        .respond_with(
            ResponseTemplate::new(200)
                .set_body_json(serde_json::json!({"metadata-location": "s3://lake/00002.json"})),
        )
        .expect(2)
        .mount(&server)
        .await;
    let glue = IcebergRestCatalog::new(LakehouseCatalogConfig {
        provider: LakehouseCatalogProvider::AwsGlue,
        ..config(&server)
    })?;
    assert_eq!(glue.commit_change(&registry).await?, "s3://lake/00002.json");
    glue.commit_tables(vec![registry.clone()]).await?;
    assert!(glue.commit_tables(vec![registry, bridge]).await.is_err());
    Ok(())
}

#[tokio::test]
async fn a_branch_main_moved_away_from_is_never_published_and_is_removed_as_stale(
) -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    // main moved to OTHER after the branch was staged on TAGGED.
    mount_staged(&server, OTHER).await;
    Mock::given(method("POST"))
        .and(path(GOLD_PATH))
        .and(wiremock::matchers::body_json(serde_json::json!({
            "requirements": [
                {"type": "assert-ref-snapshot-id", "ref": "refresh_fixture", "snapshot-id": STAGED}
            ],
            "updates": [{"action": "remove-snapshot-ref", "ref-name": "refresh_fixture"}]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .expect(1)
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    let refused = catalog
        .publish_branch(
            lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
            "refresh_fixture",
        )
        .await
        .err()
        .ok_or_else(|| std::io::Error::other("a branch off main's lineage was published"))?;
    assert!(refused.to_string().contains("main moved"), "{refused}");
    assert!(
        catalog
            .remove_stale_branch(
                lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                "refresh_fixture"
            )
            .await?
    );
    Ok(())
}

/// The parcel panel's commits of 2026-11-11..13: a merge-on-read MERGE, a compaction that rewrote
/// the merged files and kept their delete files (17 deletes now point at no live file), and an
/// empty append. Its rows stay 39,861,511; the summary arithmetic alone read 39,861,494.
#[tokio::test]
async fn a_compaction_that_keeps_its_delete_files_does_not_lose_rows() -> Result<(), Box<dyn Error>>
{
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://lakehouse/gold/parcel_profile/metadata/00003.json",
            "metadata": {
                "current-snapshot-id": 14,
                "snapshots": [
                    {"snapshot-id": 10, "summary": {"operation": "overwrite", "total-records": "39861511",
                                                    "total-position-deletes": "0"}},
                    {"snapshot-id": 12, "parent-snapshot-id": 10,
                     "summary": {"operation": "overwrite", "added-records": "1389",
                                 "added-position-deletes": "70600", "total-records": "39932111",
                                 "total-position-deletes": "70600"}},
                    {"snapshot-id": 13, "parent-snapshot-id": 12,
                     "summary": {"operation": "replace", "deleted-records": "70600", "added-records": "70583",
                                 "total-records": "39932094", "total-position-deletes": "70600"}},
                    {"snapshot-id": 14, "parent-snapshot-id": 13,
                     "summary": {"operation": "append", "total-records": "39932094",
                                 "total-position-deletes": "70600"}},
                    {"snapshot-id": 15, "parent-snapshot-id": 14,
                     "summary": {"operation": "overwrite", "added-records": "5", "removed-position-deletes": "100",
                                 "added-position-deletes": "105", "total-records": "39932099",
                                 "total-position-deletes": "70605"}}
                ]
            }
        })))
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    for snapshot in [12, 13, 14] {
        assert_eq!(
            catalog
                .load_snapshot_record_count(
                    lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                    snapshot
                )
                .await?,
            Some(39_861_511),
            "snapshot {snapshot}"
        );
    }
    let refused = catalog
        .load_snapshot_record_count(lakehouse_domain::GOLD_PARCEL_PROFILE.table_name, 15)
        .await;
    assert!(
        refused
            .as_ref()
            .is_err_and(|error| error.to_string().contains("dangle")),
        "a merge that removes deletes while some dangle was counted: {refused:?}"
    );
    Ok(())
}

/// A table of appended row versions holds every version of a key, and its rows
/// are the current ones its producer records (`foundation.current-records`), past a compaction.
#[tokio::test]
async fn a_versions_table_s_record_count_is_its_current_rows() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://lakehouse/gold/parcel_profile/metadata/00004.json",
            "metadata": {
                "current-snapshot-id": 23,
                "snapshots": [
                    {"snapshot-id": 21, "summary": {"operation": "append", "total-records": "100",
                                                    "foundation.version-seq": "1",
                                                    "foundation.current-records": "100"}},
                    {"snapshot-id": 22, "parent-snapshot-id": 21,
                     "summary": {"operation": "append", "total-records": "107",
                                 "foundation.version-seq": "2", "foundation.current-records": "99"}},
                    {"snapshot-id": 23, "parent-snapshot-id": 22,
                     "summary": {"operation": "replace", "total-records": "107"}}
                ]
            }
        })))
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    for (snapshot, rows) in [(21, 100), (22, 99), (23, 99)] {
        assert_eq!(
            catalog
                .load_snapshot_record_count(
                    lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                    snapshot
                )
                .await?,
            Some(rows),
            "snapshot {snapshot}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_snapshot_record_count_is_its_summary_total_records() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://lakehouse/gold/parcel_profile/metadata/00002.json",
            "metadata": {
                "current-snapshot-id": OTHER,
                "snapshots": [
                    {"snapshot-id": TAGGED, "summary": {"operation": "overwrite", "total-records": "5945767"}},
                    {"snapshot-id": OTHER, "summary": {"operation": "overwrite"}},
                    // A merge-on-read MERGE: 69,211 replaced rows still counted in
                    // total-records, deleted by position (the parcel panel, 2026-11-08).
                    {"snapshot-id": MERGED, "summary": {"operation": "overwrite", "total-records": "39930722",
                                                        "total-position-deletes": "69211",
                                                        "total-equality-deletes": "0"}},
                    {"snapshot-id": EQUALITY, "summary": {"operation": "overwrite", "total-records": "10",
                                                          "total-equality-deletes": "2"}}
                ]
            }
        })))
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    assert_eq!(
        catalog
            .load_snapshot_record_count(lakehouse_domain::GOLD_PARCEL_PROFILE.table_name, TAGGED)
            .await?,
        Some(5_945_767)
    );
    assert_eq!(
        catalog
            .load_snapshot_record_count(lakehouse_domain::GOLD_PARCEL_PROFILE.table_name, MERGED)
            .await?,
        Some(39_861_511),
        "a merge-on-read snapshot's replaced rows were counted"
    );
    assert!(
        catalog
            .load_snapshot_record_count(lakehouse_domain::GOLD_PARCEL_PROFILE.table_name, EQUALITY)
            .await
            .is_err(),
        "equality deletes were read as a row count"
    );
    assert!(
        catalog
            .load_snapshot_record_count(lakehouse_domain::GOLD_PARCEL_PROFILE.table_name, OTHER)
            .await
            .is_err(),
        "a summary without total-records was read as a count"
    );
    assert!(
        catalog
            .load_snapshot_record_count(
                lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                999_990_000_000_000_009
            )
            .await
            .is_err(),
        "an expired snapshot was read as a count"
    );
    Ok(())
}

/// A bake pinned to the snapshot it started from reads that snapshot after `main`
/// moved on (generation 5 of the parcel lane was thrown away after 15 h on 2026-10-24 because the
/// bake read only the current snapshot); an expired pin is named as such.
#[tokio::test]
async fn a_pinned_snapshot_is_read_after_main_moved_and_an_expired_one_is_named(
) -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    Mock::given(method("GET"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://lakehouse/gold/parcel_profile/metadata/00003.json",
            "metadata": {
                "current-snapshot-id": OTHER,
                "snapshots": [
                    {"snapshot-id": TAGGED, "timestamp-ms": 1_777_777_000_000_i64,
                     "manifest-list": "r2://lakehouse/gold/parcel_profile/metadata/snap-pinned.avro"},
                    {"snapshot-id": OTHER, "timestamp-ms": 1_777_777_777_000_i64,
                     "manifest-list": "r2://lakehouse/gold/parcel_profile/metadata/snap-now.avro"}
                ]
            }
        })))
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    let pinned = catalog
        .load_snapshot_manifest_list(
            lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
            lakehouse_infrastructure::SnapshotPin::head(TAGGED),
        )
        .await?
        .ok_or("the table was not found")?;
    assert_eq!(pinned.snapshot_id, TAGGED);
    assert_eq!(
        pinned.manifest_list_location,
        "r2://lakehouse/gold/parcel_profile/metadata/snap-pinned.avro"
    );
    let expired = catalog
        .load_snapshot_manifest_list(
            lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
            lakehouse_infrastructure::SnapshotPin::head(999_990_000_000_000_009),
        )
        .await
        .err()
        .ok_or("an expired pin was read")?;
    assert!(
        expired.to_string().contains("no longer holds snapshot"),
        "{expired}"
    );
    Ok(())
}

#[tokio::test]
async fn a_tag_is_committed_only_where_no_reference_of_its_name_exists(
) -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    mount_gold(
        &server,
        serde_json::json!({"main": {"snapshot-id": OTHER, "type": "branch"}}),
    )
    .await;
    Mock::given(method("POST"))
        .and(path(GOLD_PATH))
        .and(header("authorization", "Bearer secret-token"))
        .and(wiremock::matchers::body_json(serde_json::json!({
            "requirements": [
                {"type": "assert-ref-snapshot-id", "ref": "served-parcel-by-pnu-1", "snapshot-id": null}
            ],
            "updates": [{
                "action": "set-snapshot-ref",
                "ref-name": "served-parcel-by-pnu-1",
                "type": "tag",
                "snapshot-id": TAGGED
            }]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .expect(1)
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    catalog
        .create_tag(
            lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
            "served-parcel-by-pnu-1",
            TAGGED,
        )
        .await?;
    let refs = catalog
        .load_snapshot_refs(lakehouse_domain::GOLD_PARCEL_PROFILE.table_name)
        .await?
        .ok_or_else(|| std::io::Error::other("table should exist"))?;
    assert_eq!(refs.snapshot_ids, vec![TAGGED, OTHER]);
    assert_eq!(refs.refs["main"].kind, "branch");
    Ok(())
}

#[tokio::test]
async fn a_tag_is_never_moved_nor_set_on_an_expired_snapshot() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    mount_gold(
        &server,
        serde_json::json!({
            "main": {"snapshot-id": OTHER, "type": "branch"},
            "served-parcel-by-pnu-1": {"snapshot-id": TAGGED, "type": "tag"}
        }),
    )
    .await;
    Mock::given(method("POST"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(200))
        .expect(0)
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    // The same tag on the same snapshot is a re-run, not a second commit.
    catalog
        .create_tag(
            lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
            "served-parcel-by-pnu-1",
            TAGGED,
        )
        .await?;
    for (name, snapshot, refusal) in [
        ("served-parcel-by-pnu-1", OTHER, "never moved"),
        ("main", TAGGED, "never moved"),
        (
            "served-parcel-by-pnu-2",
            999_990_000_000_000_009,
            "no longer holds",
        ),
    ] {
        let error = catalog
            .create_tag(
                lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                name,
                snapshot,
            )
            .await
            .err()
            .ok_or_else(|| std::io::Error::other(format!("{name} on {snapshot} was tagged")))?;
        assert!(error.to_string().contains(refusal), "{error}");
    }
    Ok(())
}

#[tokio::test]
async fn a_tag_is_removed_only_while_it_names_the_expected_snapshot() -> Result<(), Box<dyn Error>>
{
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    mount_gold(
        &server,
        serde_json::json!({
            "main": {"snapshot-id": OTHER, "type": "branch"},
            "served-parcel-by-pnu-1": {"snapshot-id": TAGGED, "type": "tag"}
        }),
    )
    .await;
    Mock::given(method("POST"))
        .and(path(GOLD_PATH))
        .and(wiremock::matchers::body_json(serde_json::json!({
            "requirements": [
                {"type": "assert-ref-snapshot-id", "ref": "served-parcel-by-pnu-1", "snapshot-id": TAGGED}
            ],
            "updates": [{"action": "remove-snapshot-ref", "ref-name": "served-parcel-by-pnu-1"}]
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
        .expect(1)
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    catalog
        .remove_tag(
            lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
            "served-parcel-by-pnu-1",
            TAGGED,
        )
        .await?;
    // Absent is already removed; a branch and another snapshot's tag are never removed.
    catalog
        .remove_tag(
            lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
            "served-parcel-by-pnu-9",
            TAGGED,
        )
        .await?;
    for (name, snapshot) in [("main", OTHER), ("served-parcel-by-pnu-1", OTHER)] {
        assert!(
            catalog
                .remove_tag(
                    lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                    name,
                    snapshot
                )
                .await
                .is_err(),
            "{name} on {snapshot} was removed"
        );
    }
    Ok(())
}

#[tokio::test]
async fn a_conflicting_tag_commit_is_an_error() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
    mount_gold(
        &server,
        serde_json::json!({"main": {"snapshot-id": OTHER, "type": "branch"}}),
    )
    .await;
    Mock::given(method("POST"))
        .and(path(GOLD_PATH))
        .respond_with(ResponseTemplate::new(409))
        .expect(1)
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let error = catalog
        .create_tag(
            lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
            "served-parcel-by-pnu-1",
            TAGGED,
        )
        .await
        .err()
        .ok_or_else(|| std::io::Error::other("a refused commit was reported as a tag"))?;
    assert!(error.to_string().contains("conflicted"), "{error}");
    Ok(())
}

/// A token that may only read the catalog cannot pin: the refusal names the missing permission
/// instead of a bare status.
#[tokio::test]
async fn a_read_only_token_is_refused_naming_catalog_write() -> Result<(), Box<dyn Error>> {
    for status in [401, 403] {
        let server = MockServer::start().await;
        mount_catalog_config(&server, "cloudflare-catalog-prefix").await;
        mount_gold(
            &server,
            serde_json::json!({"main": {"snapshot-id": OTHER, "type": "branch"}}),
        )
        .await;
        Mock::given(method("POST"))
            .and(path(GOLD_PATH))
            .respond_with(ResponseTemplate::new(status))
            .mount(&server)
            .await;

        let catalog = IcebergRestCatalog::new(config(&server))?;
        let error = catalog
            .create_tag(
                lakehouse_domain::GOLD_PARCEL_PROFILE.table_name,
                "served-parcel-by-pnu-1",
                TAGGED,
            )
            .await
            .err()
            .ok_or_else(|| std::io::Error::other("a refused commit was reported as a tag"))?;
        assert!(
            error.to_string().contains("catalog write permission"),
            "{status}: {error}"
        );
    }
    Ok(())
}

#[tokio::test]
async fn reads_mains_snapshot_history_newest_first_without_other_branches(
) -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "prefix").await;
    Mock::given(method("GET"))
        .and(path("/v1/prefix/namespaces/gold/tables/synthetic_panel"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://bucket/gold/synthetic_panel/metadata/00004.json",
            "metadata": {
                "current-snapshot-id": 3,
                "refs": {
                    "main": {"snapshot-id": 3, "type": "branch"},
                    "staged": {"snapshot-id": 9, "type": "branch"}
                },
                "snapshots": [
                    {"snapshot-id": 1, "timestamp-ms": 1000, "summary": {"operation": "append", "added-records": "10",
                     "foundation.ingest-batch-objects": "bronze/a.zip,bronze/b.zip"}},
                    {"snapshot-id": 3, "parent-snapshot-id": 1, "timestamp-ms": 3000,
                     "summary": {"operation": "overwrite", "added-records": "12",
                                 "foundation.source-iceberg-snapshots": "{\"silver.a\":\"7\"}"}},
                    {"snapshot-id": 9, "parent-snapshot-id": 3, "timestamp-ms": 9000, "summary": {"operation": "append"}}
                ]
            }
        })))
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let history = catalog
        .load_main_snapshot_history(lakehouse_domain::TableName::fixture("gold.synthetic_panel"))
        .await?
        .ok_or_else(|| std::io::Error::other("table should exist"))?;

    let ids: Vec<i64> = history
        .iter()
        .map(|snapshot| snapshot.snapshot_id)
        .collect();
    assert_eq!(
        ids,
        vec![3, 1],
        "main's lineage, newest first, not the staged branch"
    );
    assert_eq!(history[0].timestamp_ms, Some(3000));
    assert_eq!(
        history[0].summary.get("added-records").map(String::as_str),
        Some("12")
    );
    assert_eq!(
        history[0]
            .summary
            .get("foundation.source-iceberg-snapshots")
            .map(String::as_str),
        Some("{\"silver.a\":\"7\"}")
    );
    assert_eq!(history[0].added_records(), Some(12));
    assert_eq!(
        history[0].source_snapshots(),
        std::collections::BTreeMap::from([("silver.a".to_owned(), 7)])
    );
    assert!(history[1].source_snapshots().is_empty());
    assert_eq!(
        history[1].ingested_objects(),
        vec!["bronze/a.zip", "bronze/b.zip"]
    );
    assert!(history[0].ingested_objects().is_empty());
    Ok(())
}

#[tokio::test]
async fn a_table_never_written_has_an_empty_history() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "prefix").await;
    // The R2 catalog leaves out `current-snapshot-id` and `snapshots` until the first commit.
    Mock::given(method("GET"))
        .and(path("/v1/prefix/namespaces/silver/tables/synthetic_empty"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://bucket/silver/synthetic_empty/metadata/00000.json",
            "metadata": {"format-version": 2, "last-sequence-number": 0, "refs": {}}
        })))
        .mount(&server)
        .await;

    let catalog = IcebergRestCatalog::new(config(&server))?;
    let history = catalog
        .load_main_snapshot_history(lakehouse_domain::TableName::fixture(
            "silver.synthetic_empty",
        ))
        .await?;
    assert_eq!(history, Some(Vec::new()));
    Ok(())
}

fn snapshot(id: i64, operation: &str) -> lakehouse_infrastructure::IcebergSnapshotSummary {
    lakehouse_infrastructure::IcebergSnapshotSummary {
        snapshot_id: id,
        timestamp_ms: None,
        summary: std::collections::BTreeMap::from([("operation".to_owned(), operation.to_owned())]),
    }
}

#[test]
fn an_input_is_pinned_where_its_rows_last_changed_not_at_a_compaction() {
    use lakehouse_infrastructure::{data_head, COMPACTION_OPERATION};
    let pinned = |history: &[lakehouse_infrastructure::IcebergSnapshotSummary]| {
        data_head(history).map(|snapshot| snapshot.snapshot_id)
    };
    // Newest first: two compactions over an append keep the append pinned.
    let history = [
        snapshot(3, COMPACTION_OPERATION),
        snapshot(2, COMPACTION_OPERATION),
        snapshot(1, "append"),
    ];
    assert_eq!(pinned(&history), Some(1));
    // A commit that changed rows after a compaction is the pin.
    let history = [
        snapshot(4, "overwrite"),
        snapshot(3, COMPACTION_OPERATION),
        snapshot(1, "append"),
    ];
    assert_eq!(pinned(&history), Some(4));
    // Only compactions held (the commit under them expired): the oldest, which the next keeps.
    let history = [
        snapshot(6, COMPACTION_OPERATION),
        snapshot(5, COMPACTION_OPERATION),
    ];
    assert_eq!(pinned(&history), Some(5));
    assert_eq!(pinned(&[]), None);
}

#[test]
fn an_input_that_holds_no_row_is_not_ready_whatever_it_held_before() {
    let holding = |id: i64, operation: &str, rows: &str| {
        let mut commit = snapshot(id, operation);
        commit
            .summary
            .insert("total-records".to_owned(), rows.to_owned());
        commit
    };
    let pinned = |history: &[lakehouse_infrastructure::IcebergSnapshotSummary]| {
        lakehouse_infrastructure::data_head(history).map(|snapshot| snapshot.snapshot_id)
    };
    let loaded = holding(1, "append", "10");
    let emptied = holding(2, "delete", "0");
    assert_eq!(pinned(std::slice::from_ref(&loaded)), Some(1));
    // The rows before it are not read in its place.
    assert_eq!(pinned(&[emptied.clone(), loaded.clone()]), None);
    assert_eq!(
        pinned(&[holding(3, "append", "4"), emptied, loaded]),
        Some(3)
    );
}

#[test]
fn only_an_append_known_to_change_nothing_moves_no_pin() {
    let moves = |operation: &str, more: &[(&str, &str)]| {
        let mut commit = snapshot(1, operation);
        commit
            .summary
            .extend(more.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())));
        commit.moves_pin()
    };
    let totals = [
        ("total-records", "10"),
        ("total-data-files", "1"),
        ("total-delete-files", "0"),
    ];
    let with = |more: &[(&'static str, &'static str)]| [&totals[..], more].concat();
    assert!(!moves("append", &totals));
    assert!(!moves("append", &with(&[("added-records", "0")])));
    // Rows removed only, and rows replaced by as many: an operation that is no append, or any count
    // of a change.
    assert!(moves("delete", &with(&[("deleted-records", "3")])));
    assert!(moves("overwrite", &totals));
    let replaced = [("added-records", "3"), ("deleted-records", "3")];
    assert!(moves("overwrite", &with(&replaced)));
    for change in [
        "added-records",
        "added-data-files",
        "deleted-records",
        "removed-data-files",
        "added-delete-files",
        "added-position-deletes",
        "removed-equality-deletes",
    ] {
        assert!(moves("append", &with(&[(change, "1")])), "{change}");
    }
    // A summary that counts nothing, or not every total, is not known to have changed nothing.
    assert!(moves("append", &[]));
    assert!(moves("append", &totals[..1]));
    assert!(moves(
        "append",
        &with(&[("foundation.edition", "synthetic:20261201")])
    ));
    // An edition set under the ones held adds rows and changes none a reader reads.
    assert!(!moves(
        "append",
        &with(&[
            ("added-records", "3"),
            (
                lakehouse_domain::PAST_EDITION_PROPERTY,
                "synthetic:20991101"
            )
        ])
    ));
}

/// Appends as the catalog serves them: `(id, parent, rows added, an edition)` over 10 rows.
fn appends(commits: &[(i64, Option<i64>, u32, bool)]) -> Vec<serde_json::Value> {
    commits
        .iter()
        .map(|(id, parent, added, edition)| {
            let mut summary = serde_json::json!({"operation": "append", "total-records": "10",
                                                 "total-data-files": "1", "total-delete-files": "0"});
            if *added > 0 {
                summary["added-records"] = added.to_string().into();
            }
            if *edition {
                summary["foundation.edition"] = "synthetic:20261201".into();
            }
            serde_json::json!({"snapshot-id": id, "parent-snapshot-id": parent,
                               "timestamp-ms": id * 1000, "summary": summary})
        })
        .collect()
}

#[tokio::test]
async fn an_input_is_not_read_while_its_rebuild_is_not_published() -> Result<(), Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "prefix").await;
    Mock::given(method("GET"))
        .and(path("/v1/prefix/namespaces/silver/tables/synthetic_codes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://bucket/silver/synthetic_codes/metadata/1.json",
            "metadata": {
                "current-snapshot-id": 1,
                "refs": {"main": {"snapshot-id": 1, "type": "branch"},
                         "rebuild-2099-synthetic": {"snapshot-id": 2, "type": "branch"}},
                "snapshots": appends(&[(1, None, 10, false), (2, Some(1), 0, false)])
            }
        })))
        .mount(&server)
        .await;
    let catalog = IcebergRestCatalog::new(config(&server))?;
    let table = lakehouse_domain::TableName::fixture("silver.synthetic_codes");
    let refused = catalog.load_input_pin(table).await;
    assert!(
        matches!(
            &refused,
            Err(lakehouse_domain::LakehouseError::InputRebuilding { table, branch })
                if table == "silver.synthetic_codes" && branch == "rebuild-2099-synthetic"
        ),
        "{refused:?}"
    );
    // What serves the table meanwhile reads `main`'s rows as before.
    let history = catalog.load_main_snapshot_history(table).await?;
    assert_eq!(history.map(|history| history.len()), Some(1));
    Ok(())
}

/// The pin of a table that holds `commits` at `head`, with the maintenance tag at `tagged`.
async fn pin_of(
    commits: &[(i64, Option<i64>, u32, bool)],
    head: i64,
    tagged: Option<i64>,
) -> Result<Option<i64>, Box<dyn Error>> {
    let server = MockServer::start().await;
    mount_catalog_config(&server, "prefix").await;
    let mut refs = serde_json::json!({"main": {"snapshot-id": head, "type": "branch"}});
    if let Some(tagged) = tagged {
        refs["foundation-rows"] = serde_json::json!({"snapshot-id": tagged, "type": "tag"});
    }
    Mock::given(method("GET"))
        .and(path("/v1/prefix/namespaces/silver/tables/synthetic_codes"))
        .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
            "metadata-location": "r2://bucket/silver/synthetic_codes/metadata/1.json",
            "metadata": {"current-snapshot-id": head, "refs": refs, "snapshots": appends(commits)}
        })))
        .mount(&server)
        .await;
    Ok(IcebergRestCatalog::new(config(&server))?
        .load_input_pin(lakehouse_domain::TableName::fixture(
            "silver.synthetic_codes",
        ))
        .await?
        .flatten())
}

#[tokio::test]
async fn an_append_of_no_row_moves_no_pin_even_once_the_rows_commit_left_the_window(
) -> Result<(), Box<dyn Error>> {
    // Two loads that found every row held, over the one that added rows.
    let held = [
        (1, None, 10, false),
        (2, Some(1), 0, false),
        (3, Some(2), 0, false),
    ];
    assert_eq!(pin_of(&held, 3, None).await?, Some(1));
    // A new edition of the same rows moves it: the day they hold is another.
    let edition = [(1, None, 10, false), (2, Some(1), 0, true)];
    assert_eq!(pin_of(&edition, 2, None).await?, Some(2));
    // The window passed long ago: every commit between is expired, and the tag alone keeps the
    // snapshot that added the rows.
    let expired = [
        (1, None, 10, false),
        (903, Some(902), 0, false),
        (904, Some(903), 0, false),
    ];
    assert_eq!(pin_of(&expired, 904, Some(1)).await?, Some(1));
    // A tag that stands behind a later change is not read.
    let changed = [
        (1, None, 10, false),
        (3, Some(2), 5, false),
        (4, Some(3), 0, false),
    ];
    assert_eq!(pin_of(&changed, 4, Some(1)).await?, Some(3));
    Ok(())
}
