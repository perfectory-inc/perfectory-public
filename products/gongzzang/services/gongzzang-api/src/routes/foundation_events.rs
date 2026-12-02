//! Receiver for the Foundation Platform outbox webhook
//! (platforms/foundation-platform/docs/runbooks/outbox-webhook-fanout.md).
//!
//! The publisher signs `<x-foundation-platform-timestamp>.<raw body>` with HMAC-SHA256 and sends
//! `x-foundation-platform-signature: v1=<hex>`. This receiver checks that signature with
//! `FOUNDATION_PLATFORM_WEBHOOK_SECRET`, which only the publisher shares, and refuses a timestamp
//! more than five minutes away. It used to take the web BFF's `INTERNAL_AUTH_SECRET` instead:
//! whoever held the BFF's secret could inject anchor events, and the publisher, which never sends
//! that header, could not deliver one (W125 NV-10).

use std::sync::Arc;

use axum::{
    body::Bytes,
    extract::State,
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};
use gongzzang_persistence::foundation_anchor::{
    self, FoundationPlatformEventInboxInsert, FoundationPlatformEventInboxStatus,
};
use hmac::{Hmac, Mac as _};
use serde::Deserialize;
use serde_json::Value;
use sha2::Sha256;
use sqlx::PgPool;
use subtle::ConstantTimeEq;

const SIGNATURE_HEADER: &str = "x-foundation-platform-signature";
const TIMESTAMP_HEADER: &str = "x-foundation-platform-timestamp";
/// How far a signed timestamp may be from now; outside it a captured request is refused.
const SIGNATURE_TOLERANCE_SECONDS: u64 = 300;
const GOLD_POINTER_EVENT_TYPE: &str = "catalog.industrial_complex.gold_pointer.published.v1";
const PARCEL_ANCHOR_SNAPSHOT_EVENT_TYPE: &str =
    "catalog.parcel_marker_anchor.snapshot.published.v1";

/// Route state.
#[derive(Clone)]
pub struct FoundationPlatformEventsState {
    /// Shared Postgres pool.
    pub pool: PgPool,
    /// The secret the Foundation outbox publisher signs with (`FOUNDATION_PLATFORM_WEBHOOK_SECRET`).
    pub webhook_secret: Arc<str>,
}

/// Foundation Platform event envelope forwarded by the public receiver.
#[derive(Debug, Deserialize)]
pub struct FoundationPlatformEventEnvelope {
    event_id: String,
    event_type: String,
    occurred_at: String,
    scope: String,
    payload: Value,
}

/// Handler for `/internal/foundation-platform/events`.
pub async fn post_foundation_platform_event(
    State(state): State<FoundationPlatformEventsState>,
    headers: HeaderMap,
    body: Bytes,
) -> impl IntoResponse {
    if !signature_ok(&headers, &body, &state.webhook_secret, unix_now()) {
        return json_response(
            StatusCode::UNAUTHORIZED,
            serde_json::json!({"status": "rejected", "reason": "unauthorized"}),
        );
    }
    let Ok(event) = serde_json::from_slice::<FoundationPlatformEventEnvelope>(&body) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({"status": "rejected", "reason": "invalid_body"}),
        );
    };
    handle_event(state, event).await
}

// ---------------------------------------------------------------------------
// Shared business logic
// ---------------------------------------------------------------------------

async fn handle_event(
    state: FoundationPlatformEventsState,
    event: FoundationPlatformEventEnvelope,
) -> (StatusCode, Json<Value>) {
    let Ok(row) = inbox_insert_from_event(&event) else {
        return json_response(
            StatusCode::BAD_REQUEST,
            serde_json::json!({"status": "rejected", "reason": "invalid_event"}),
        );
    };
    let effect = row.effect.clone();
    match foundation_anchor::insert_inbox_event(&state.pool, &row).await {
        Ok(_) => {
            tracing::info!(
                event_id = %event.event_id,
                event_type = %event.event_type,
                effect = %effect,
                "foundation_platform_event_accepted"
            );
            json_response(
                StatusCode::ACCEPTED,
                serde_json::json!({
                    "event_id": event.event_id,
                    "effect": effect,
                    "status": "accepted"
                }),
            )
        }
        Err(error) => {
            tracing::error!(
                event_id = %event.event_id,
                event_type = %event.event_type,
                error = %error,
                "failed to persist foundation platform event"
            );
            json_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                serde_json::json!({"status": "rejected", "reason": "inbox_write_failed"}),
            )
        }
    }
}

const fn json_response(status: StatusCode, body: Value) -> (StatusCode, Json<Value>) {
    (status, Json(body))
}

fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs())
}

/// The publisher's `v1=` HMAC-SHA256 over `<timestamp>.<body>` (foundation-outbox `sign_webhook_body`),
/// with a timestamp within [`SIGNATURE_TOLERANCE_SECONDS`] of `now`.
fn signature_ok(headers: &HeaderMap, body: &[u8], secret: &str, now: u64) -> bool {
    let header = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let (Some(timestamp), Some(signature)) = (header(TIMESTAMP_HEADER), header(SIGNATURE_HEADER))
    else {
        return false;
    };
    let Ok(sent_at) = timestamp.parse::<u64>() else {
        return false;
    };
    if now.abs_diff(sent_at) > SIGNATURE_TOLERANCE_SECONDS {
        return false;
    }
    let Some(provided) = signature.strip_prefix("v1=") else {
        return false;
    };
    let Ok(mut mac) = Hmac::<Sha256>::new_from_slice(secret.as_bytes()) else {
        return false;
    };
    mac.update(timestamp.as_bytes());
    mac.update(b".");
    mac.update(body);
    let expected = format!("{:x}", mac.finalize().into_bytes());
    expected.len() == provided.len()
        && expected.as_bytes().ct_eq(provided.as_bytes()).unwrap_u8() == 1
}

fn inbox_insert_from_event(
    event: &FoundationPlatformEventEnvelope,
) -> Result<FoundationPlatformEventInboxInsert, &'static str> {
    if event.scope != "catalog" {
        return Err("scope");
    }
    if event.occurred_at.trim().is_empty() {
        return Err("occurred_at");
    }

    match event.event_type.as_str() {
        GOLD_POINTER_EVENT_TYPE => Ok(FoundationPlatformEventInboxInsert {
            event_id: event.event_id.clone(),
            event_type: event.event_type.clone(),
            scope: event.scope.clone(),
            effect: "invalidate_catalog_cache".to_owned(),
            status: FoundationPlatformEventInboxStatus::Accepted,
            payload: event.payload.clone(),
            anchor_snapshot_id: None,
            source_geometry_version: None,
        }),
        PARCEL_ANCHOR_SNAPSHOT_EVENT_TYPE => {
            let anchor_snapshot_id = event
                .payload
                .get("anchor_snapshot_id")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
                .filter(|value| !value.trim().is_empty())
                .ok_or("anchor_snapshot_id")?;
            let source_geometry_version = event
                .payload
                .get("source_geometry_version")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned)
                .filter(|value| !value.trim().is_empty())
                .ok_or("source_geometry_version")?;

            Ok(FoundationPlatformEventInboxInsert {
                event_id: event.event_id.clone(),
                event_type: event.event_type.clone(),
                scope: event.scope.clone(),
                effect: "enqueue_anchor_projection_import".to_owned(),
                status: FoundationPlatformEventInboxStatus::PendingImport,
                payload: event.payload.clone(),
                anchor_snapshot_id: Some(anchor_snapshot_id),
                source_geometry_version: Some(source_geometry_version),
            })
        }
        _ => Err("event_type"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SECRET: &str = "synthetic-webhook-secret-0123456789";
    const NOW: u64 = 1_800_000_000;
    const BODY: &[u8] =
        br#"{"event_id":"e","event_type":"t","occurred_at":"o","scope":"catalog","payload":{}}"#;

    fn signed(secret: &str, timestamp: u64, body: &[u8]) -> Result<HeaderMap, String> {
        let mut mac =
            Hmac::<Sha256>::new_from_slice(secret.as_bytes()).map_err(|e| e.to_string())?;
        mac.update(format!("{timestamp}.").as_bytes());
        mac.update(body);
        let mut headers = HeaderMap::new();
        headers.insert(
            TIMESTAMP_HEADER,
            timestamp.to_string().parse().map_err(|_| "ts")?,
        );
        let signature = format!("v1={:x}", mac.finalize().into_bytes());
        headers.insert(SIGNATURE_HEADER, signature.parse().map_err(|_| "sig")?);
        Ok(headers)
    }

    #[test]
    fn only_the_publishers_signature_on_these_bytes_within_five_minutes_is_accepted(
    ) -> Result<(), String> {
        assert!(signature_ok(&signed(SECRET, NOW, BODY)?, BODY, SECRET, NOW));
        assert!(signature_ok(
            &signed(SECRET, NOW - 300, BODY)?,
            BODY,
            SECRET,
            NOW
        ));
        // Another body, another secret, a stale or future timestamp.
        assert!(!signature_ok(
            &signed(SECRET, NOW, BODY)?,
            b"{}",
            SECRET,
            NOW
        ));
        assert!(!signature_ok(
            &signed("another-secret-0123456789abcdef", NOW, BODY)?,
            BODY,
            SECRET,
            NOW
        ));
        assert!(!signature_ok(
            &signed(SECRET, NOW - 301, BODY)?,
            BODY,
            SECRET,
            NOW
        ));
        assert!(!signature_ok(
            &signed(SECRET, NOW + 301, BODY)?,
            BODY,
            SECRET,
            NOW
        ));
        Ok(())
    }

    #[test]
    fn the_web_bffs_internal_auth_header_is_no_longer_a_way_in() {
        // W125 NV-10: the BFF's INTERNAL_AUTH_SECRET in x-internal-auth used to be enough.
        let mut headers = HeaderMap::new();
        headers.insert(
            "x-internal-auth",
            axum::http::HeaderValue::from_static(SECRET),
        );
        assert!(!signature_ok(&headers, BODY, SECRET, NOW));
    }

    #[test]
    fn anchor_snapshot_event_maps_to_pending_import_inbox_row() -> Result<(), &'static str> {
        let event = FoundationPlatformEventEnvelope {
            event_id: "0196f0b0-3e01-7000-8000-000000000002".to_owned(),
            event_type: PARCEL_ANCHOR_SNAPSHOT_EVENT_TYPE.to_owned(),
            occurred_at: "2026-05-28T12:00:00Z".to_owned(),
            scope: "catalog".to_owned(),
            payload: serde_json::json!({
                "type": PARCEL_ANCHOR_SNAPSHOT_EVENT_TYPE,
                "schema_version": 1,
                "anchor_snapshot_id": "anchor-snapshot-20260528T120000Z",
                "source_geometry_version": "silver.parcel_boundaries@20260528",
                "artifact_manifest_url": "https://foundation-platform.example.com/artifacts/anchor-snapshot.json",
                "artifact_checksum_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "row_count": 1,
                "published_at": "2026-05-28T12:00:00Z"
            }),
        };

        let row = inbox_insert_from_event(&event)?;
        assert_eq!(row.event_id, event.event_id);
        assert_eq!(row.effect, "enqueue_anchor_projection_import");
        assert_eq!(
            row.anchor_snapshot_id.as_deref(),
            Some("anchor-snapshot-20260528T120000Z")
        );
        assert_eq!(
            row.source_geometry_version.as_deref(),
            Some("silver.parcel_boundaries@20260528")
        );
        Ok(())
    }

    #[test]
    fn foundation_platform_event_maps_to_catalog_cache_invalidation() -> Result<(), &'static str> {
        let event = FoundationPlatformEventEnvelope {
            event_id: "0196f0b0-3e01-7000-8000-000000000003".to_owned(),
            event_type: GOLD_POINTER_EVENT_TYPE.to_owned(),
            occurred_at: "2026-07-02T00:00:00Z".to_owned(),
            scope: "catalog".to_owned(),
            payload: serde_json::json!({
                "type": GOLD_POINTER_EVENT_TYPE,
                "schema_version": 1,
                "complex_id": "018f0000-0000-7000-8000-000000000001",
                "current_version": "0196e7e0-3c20-7000-8000-100000000001",
                "source_snapshot_id": "bronze:molit:2026-07-02",
                "iceberg_snapshot_id": "111"
            }),
        };

        let row = inbox_insert_from_event(&event)?;
        assert_eq!(row.effect, "invalidate_catalog_cache");
        assert_eq!(row.event_id, event.event_id);
        Ok(())
    }
}
