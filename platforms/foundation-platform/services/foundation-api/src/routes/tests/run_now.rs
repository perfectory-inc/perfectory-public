//! The run-now route: who may call it, and what each outcome
//! answers.

use super::*;
use catalog_application::ports::{
    OperatorActionLedger, OperatorActionLedgerError, OperatorActionRecord,
};

/// The number the operator signs in by.
const OPERATOR: &str = "900000000000000001";

#[derive(Default)]
struct RecordingLedger {
    records: Mutex<Vec<OperatorActionRecord>>,
    down: bool,
}

#[async_trait]
impl OperatorActionLedger for RecordingLedger {
    async fn record(&self, record: &OperatorActionRecord) -> Result<(), OperatorActionLedgerError> {
        if self.down {
            return Err(OperatorActionLedgerError::Unavailable(
                "synthetic outage".to_owned(),
            ));
        }
        self.records.lock().await.push(record.clone());
        Ok(())
    }
}

/// A lane the generated job list declares (a definition's `aws_jobs` in `datasets/` or `jobs/`).
const LANE: &str = "admin_boundary_release";

fn post(lane: &str, body: &str, role: Option<&str>) -> Result<Request<Body>, axum::http::Error> {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(format!("/data-catalog/v1/lanes/{lane}/run-now"))
        .header(header::CONTENT_TYPE, "application/json")
        .header("idempotency-key", uuid::Uuid::now_v7().to_string());
    if let Some(role) = role {
        request = request.header(header::AUTHORIZATION, format!("Bearer {OPERATOR}:{role}"));
    }
    request.body(Body::from(body.to_owned()))
}

async fn ask(
    ledger: Arc<RecordingLedger>,
    request: Request<Body>,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    let state = AppState::for_test()?.with_operator_action_ledger(ledger);
    let response = app(&state)?.oneshot(request).await?;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await?;
    Ok((
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    ))
}

const RUN_NOW: &str = r#"{"reason":"a supervised run after the source round"}"#;

#[tokio::test]
async fn a_request_without_a_token_or_the_role_records_nothing() -> Result<(), Box<dyn Error>> {
    let ledger = Arc::new(RecordingLedger::default());
    let (status, _) = ask(ledger.clone(), post(LANE, RUN_NOW, None)?).await?;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = ask(ledger.clone(), post(LANE, RUN_NOW, Some("DataReader"))?).await?;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(ledger.records.lock().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn an_authorized_run_now_is_recorded_once_with_its_ten_minute_expiry(
) -> Result<(), Box<dyn Error>> {
    let ledger = Arc::new(RecordingLedger::default());
    let (status, body) = ask(ledger.clone(), post(LANE, RUN_NOW, Some("LaneOperator"))?).await?;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let records = ledger.records.lock().await.clone();
    let [record] = records.as_slice() else {
        return Err(format!("expected one record, got {}", records.len()).into());
    };
    assert_eq!(record.lane_id, LANE);
    assert_eq!(record.reason, "a supervised run after the source round");
    assert_eq!((record.expires_at - record.requested_at).num_minutes(), 10);
    assert_eq!(body["id"], record.id.to_string());
    assert_eq!(body["lane_id"], LANE);
    assert_eq!(body["actor"], OPERATOR);
    Ok(())
}

#[tokio::test]
async fn a_request_that_breaks_a_rule_is_refused_before_the_ledger() -> Result<(), Box<dyn Error>> {
    let ledger = Arc::new(RecordingLedger::default());
    for (lane, body, expected) in [
        ("no_such_lane", RUN_NOW, StatusCode::NOT_FOUND),
        (
            LANE,
            r#"{"reason":"   "}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            LANE,
            r#"{"reason":"two\nlines"}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let (status, answer) = ask(ledger.clone(), post(lane, body, Some("LaneOperator"))?).await?;
        assert_eq!(status, expected, "{lane} {body}: {answer}");
    }
    assert!(ledger.records.lock().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_ledger_that_cannot_be_written_answers_503() -> Result<(), Box<dyn Error>> {
    let ledger = Arc::new(RecordingLedger {
        down: true,
        ..RecordingLedger::default()
    });
    let (status, _) = ask(ledger, post(LANE, RUN_NOW, Some("LaneOperator"))?).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}
