//! The admin map-edit route: who may call it, and what each outcome answers.

use super::*;
use catalog_application::ports::{
    MapEditAppended, MapEditRecord, MapEditStore, MapEditStoreError, ServedReleases,
};
use foundation_shared_kernel::ids::VectorTileReleaseId;

/// The number the editor signs in by, which the store and the chain name them by.
const EDITOR: &str = "900000000000000001";

#[derive(Default)]
struct RecordingMapEditStore {
    records: Mutex<Vec<MapEditRecord>>,
}

#[async_trait]
impl MapEditStore for RecordingMapEditStore {
    async fn append(&self, record: &MapEditRecord) -> Result<MapEditAppended, MapEditStoreError> {
        let mut records = self.records.lock().await;
        records.push(record.clone());
        Ok(MapEditAppended {
            change_seq: u64::try_from(records.len()).unwrap_or(u64::MAX),
            replayed: false,
        })
    }
}

/// Every unit serves one synthetic release, so no test reads the catalog.
struct OneServedRelease;

#[async_trait]
impl ServedReleases for OneServedRelease {
    async fn active_release(
        &self,
        _unit: &str,
    ) -> Result<Option<VectorTileReleaseId>, catalog_domain::CatalogError> {
        Ok(Some(VectorTileReleaseId::new(uuid::Uuid::from_u128(
            0x0000_0000_0000_7000_8000_0000_0000_0001,
        ))))
    }
}

// The reserved synthetic coordinate namespace of tools/semgrep/rules/public-repository-safety.yml; the range
// is half-open, so every corner stays strictly inside it.
const SQUARE: &str = r#"{"type":"Polygon","coordinates":[[[127.1231,36.1231],[127.1234,36.1231],[127.1234,36.1234],[127.1231,36.1234],[127.1231,36.1231]]]}"#;
const BOW_TIE: &str = r#"{"type":"Polygon","coordinates":[[[127.1231,36.1231],[127.1234,36.1234],[127.1234,36.1231],[127.1231,36.1234],[127.1231,36.1231]]]}"#;

fn edit(geometry: &str) -> String {
    format!(
        r#"{{"feature_id":"00000000-0000-5000-8000-000000000001","op":"upsert","geometry":{geometry},"properties":{{"official_complex_code":"SYN"}},"idempotency_key":"synthetic-key"}}"#
    )
}

fn post(body: String, role: Option<&str>) -> Result<Request<Body>, axum::http::Error> {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri("/catalog/v1/map-edits/complex")
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", uuid::Uuid::now_v7().to_string());
    if let Some(role) = role {
        request = request.header(header::AUTHORIZATION, format!("Bearer {EDITOR}:{role}"));
    }
    request.body(Body::from(body))
}

#[tokio::test]
async fn a_map_edit_without_a_token_or_the_role_is_refused_before_anything_runs(
) -> Result<(), Box<dyn Error>> {
    let store = Arc::new(RecordingMapEditStore::default());
    let state = AppState::for_test()?
        .with_served_releases(Arc::new(OneServedRelease))
        .with_map_edit_store(store.clone());
    for (role, status) in [
        (None, StatusCode::UNAUTHORIZED),
        (Some("LineageSteward"), StatusCode::FORBIDDEN),
    ] {
        let response = app(&state)?.oneshot(post(edit(SQUARE), role)?).await?;
        assert_eq!(response.status(), status, "{role:?}");
    }
    assert!(store.records.lock().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn an_editors_edit_is_saved_under_their_number() -> Result<(), Box<dyn Error>> {
    let store = Arc::new(RecordingMapEditStore::default());
    let state = AppState::for_test()?
        .with_served_releases(Arc::new(OneServedRelease))
        .with_map_edit_store(store.clone());
    let response = app(&state)?
        .oneshot(post(edit(SQUARE), Some("MapEditor"))?)
        .await?;
    assert_eq!(response.status(), StatusCode::CREATED);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
    assert_eq!(
        body,
        serde_json::json!({"unit": "complex", "change_seq": 1, "replayed": false})
    );
    let editors: Vec<String> = store
        .records
        .lock()
        .await
        .iter()
        .map(|record| record.editor.clone())
        .collect();
    assert_eq!(editors, [EDITOR]);
    Ok(())
}

#[tokio::test]
async fn an_invalid_polygon_answers_422_and_never_reaches_the_store() -> Result<(), Box<dyn Error>>
{
    let store = Arc::new(RecordingMapEditStore::default());
    let state = AppState::for_test()?
        .with_served_releases(Arc::new(OneServedRelease))
        .with_map_edit_store(store.clone());
    let response = app(&state)?
        .oneshot(post(edit(BOW_TIE), Some("MapEditor"))?)
        .await?;
    assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(store.records.lock().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn without_a_configured_store_an_edit_answers_503_not_success() -> Result<(), Box<dyn Error>>
{
    let state = AppState::for_test()?.with_served_releases(Arc::new(OneServedRelease));
    let response = app(&state)?
        .oneshot(post(edit(SQUARE), Some("MapEditor"))?)
        .await?;
    assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn an_edit_is_audited_before_and_after_the_store_without_its_geometry(
) -> Result<(), Box<dyn Error>> {
    // The request before the store is asked, the store's answer after.
    let audit = Arc::new(crate::state::MemoryAuditStore::default());
    let store = Arc::new(RecordingMapEditStore::default());
    let state = AppState::for_test()?
        .with_served_releases(Arc::new(OneServedRelease))
        .with_map_edit_store(store.clone())
        .with_audit_event_store(audit.clone());
    let response = app(&state)?
        .oneshot(post(edit(SQUARE), Some("MapEditor"))?)
        .await?;
    assert_eq!(response.status(), StatusCode::CREATED);
    let appended = audit.appended.lock().map_err(|_| "poisoned")?.clone();
    let steps: Vec<(&str, &str)> = appended
        .iter()
        .map(|event| {
            (
                event.source_event_id.rsplit(':').next().unwrap_or(""),
                event.result.as_str(),
            )
        })
        .collect();
    assert_eq!(
        steps,
        [("requested", "requested"), ("answered", "succeeded")]
    );
    assert!(appended
        .iter()
        .all(|event| event.action == "map_edit.upsert"
            && event.actor_subject.as_deref() == Some(EDITOR)
            && event.request_id.is_some()
            && event.object_id.starts_with("complex/")));
    assert_eq!(appended[0].change_id, appended[1].change_id);
    let text = format!("{appended:?}");
    assert!(
        !text.contains("coordinates"),
        "the geometry reached the chain: {text}"
    );
    assert_eq!(
        appended[1]
            .after
            .as_ref()
            .and_then(|after| after["change_seq"].as_u64()),
        Some(1)
    );
    Ok(())
}
