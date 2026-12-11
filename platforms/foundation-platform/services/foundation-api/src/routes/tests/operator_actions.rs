//! The operator switch route (root ADR-0282): who may call it, and what each outcome answers.

use super::*;
use catalog_application::ports::{
    JobSwitchBoard, JobSwitchBoardError, OperatorActionLedger, OperatorActionLedgerError,
    OperatorActionRecord,
};

/// Grants exactly the staff job-operating capability and records what it was asked.
#[derive(Default)]
struct StaffJobOperatorAuthorization {
    asked: Mutex<Vec<(String, String, Option<String>)>>,
}

#[async_trait]
impl IdentityAuthorization for StaffJobOperatorAuthorization {
    async fn authorize(
        &self,
        _bearer: &str,
        required_principal_kind: RequiredPrincipalKind,
        resource: &str,
        action: &str,
        resource_id: Option<&str>,
        trace_id: &str,
    ) -> Result<AuthorizedPrincipal, IdentityAuthorizationError> {
        self.asked.lock().await.push((
            resource.to_owned(),
            action.to_owned(),
            resource_id.map(ToOwned::to_owned),
        ));
        if required_principal_kind == RequiredPrincipalKind::Staff
            && (resource, action) == ("foundation.operations", "operate")
        {
            return Ok(AuthorizedPrincipal {
                principal_id: uuid::Uuid::nil(),
                trace_id: trace_id.to_owned(),
            });
        }
        Err(IdentityAuthorizationError::Forbidden)
    }
}

/// Refuses every policy: a staff member without the job-operating capability.
struct StaffWithoutOperate;

#[async_trait]
impl IdentityAuthorization for StaffWithoutOperate {
    async fn authorize(
        &self,
        _bearer: &str,
        _required_principal_kind: RequiredPrincipalKind,
        _resource: &str,
        _action: &str,
        _resource_id: Option<&str>,
        _trace_id: &str,
    ) -> Result<AuthorizedPrincipal, IdentityAuthorizationError> {
        Err(IdentityAuthorizationError::Forbidden)
    }
}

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

/// Records what it switched; `ready` false is a host without the switch directory.
struct RecordingSwitchBoard {
    applied: std::sync::Mutex<Vec<OperatorActionRecord>>,
    ready: bool,
}

impl Default for RecordingSwitchBoard {
    fn default() -> Self {
        Self {
            applied: std::sync::Mutex::new(Vec::new()),
            ready: true,
        }
    }
}

#[async_trait::async_trait]
impl JobSwitchBoard for RecordingSwitchBoard {
    async fn ready(
        &self,
        _action: catalog_domain::operator_action::OperatorAction,
    ) -> Result<(), JobSwitchBoardError> {
        if self.ready {
            Ok(())
        } else {
            Err(JobSwitchBoardError::Unavailable(
                "synthetic: no switch directory".to_owned(),
            ))
        }
    }

    async fn apply(&self, record: &OperatorActionRecord) -> Result<(), JobSwitchBoardError> {
        self.ready(record.action).await?;
        self.applied
            .lock()
            .map_err(|_| JobSwitchBoardError::Unavailable("poisoned".to_owned()))?
            .push(record.clone());
        Ok(())
    }
}

fn post(job: &str, body: &str, bearer: bool) -> Result<Request<Body>, axum::http::Error> {
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(format!(
            "/data-catalog/v1/scheduled-jobs/{job}/operator-actions"
        ))
        .header(header::CONTENT_TYPE, "application/json");
    if bearer {
        request = request.header(header::AUTHORIZATION, "Bearer synthetic-staff-token");
    }
    request.body(Body::from(body.to_owned()))
}

async fn ask(
    authorization: Arc<dyn IdentityAuthorization>,
    ledger: Arc<RecordingLedger>,
    request: Request<Body>,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    ask_with(
        authorization,
        ledger,
        Arc::new(RecordingSwitchBoard::default()),
        request,
    )
    .await
}

async fn ask_with(
    authorization: Arc<dyn IdentityAuthorization>,
    ledger: Arc<RecordingLedger>,
    switches: Arc<RecordingSwitchBoard>,
    request: Request<Body>,
) -> Result<(StatusCode, serde_json::Value), Box<dyn Error>> {
    let state = AppState::bootstrap_for_test_with_identity_authorization(authorization)?
        .with_operator_action_ledger(ledger, switches);
    let response = router(Arc::new(state)).oneshot(request).await?;
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX).await?;
    Ok((
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    ))
}

const RUN_NOW: &str = r#"{"action":"run_now","reason":"a supervised run after the source round"}"#;

#[tokio::test]
async fn a_request_without_a_token_or_the_capability_records_nothing() -> Result<(), Box<dyn Error>>
{
    let ledger = Arc::new(RecordingLedger::default());
    let (status, _) = ask(
        Arc::new(StaffJobOperatorAuthorization::default()),
        ledger.clone(),
        post("shape_ledger_check", RUN_NOW, false)?,
    )
    .await?;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    let (status, _) = ask(
        Arc::new(StaffWithoutOperate),
        ledger.clone(),
        post("shape_ledger_check", RUN_NOW, true)?,
    )
    .await?;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(ledger.records.lock().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn an_authorized_run_now_is_recorded_once_with_its_ten_minute_expiry(
) -> Result<(), Box<dyn Error>> {
    let authorization = Arc::new(StaffJobOperatorAuthorization::default());
    let ledger = Arc::new(RecordingLedger::default());
    let (status, body) = ask(
        authorization.clone(),
        ledger.clone(),
        post("shape_ledger_check", RUN_NOW, true)?,
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(
        authorization.asked.lock().await.as_slice(),
        [(
            "foundation.operations".to_owned(),
            "operate".to_owned(),
            Some("shape_ledger_check".to_owned())
        )]
    );
    let records = ledger.records.lock().await.clone();
    let [record] = records.as_slice() else {
        return Err(format!("expected one record, got {}", records.len()).into());
    };
    assert_eq!(record.job_id, "shape_ledger_check");
    assert_eq!(record.reason, "a supervised run after the source round");
    assert_eq!(
        record
            .expires_at
            .map(|at| (at - record.requested_at).num_minutes()),
        Some(10)
    );
    assert_eq!(body["id"], record.id.to_string());
    assert_eq!(body["action"], "run_now");
    assert_eq!(body["actor"], uuid::Uuid::nil().to_string());
    Ok(())
}

#[tokio::test]
async fn a_request_that_breaks_a_rule_is_refused_before_the_ledger() -> Result<(), Box<dyn Error>> {
    let ledger = Arc::new(RecordingLedger::default());
    for (job, body, expected) in [
        ("no_such_job", RUN_NOW, StatusCode::NOT_FOUND),
        (
            "shape_ledger_check",
            r#"{"action":"drop","reason":"a reason"}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "shape_ledger_check",
            r#"{"action":"pause","reason":"   "}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "shape_ledger_check",
            r#"{"action":"pause","reason":"two\nlines"}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            "shape_ledger_check",
            r#"{"action":"run_now","reason":"a reason","drop_pending":true}"#,
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
    ] {
        let (status, answer) = ask(
            Arc::new(StaffJobOperatorAuthorization::default()),
            ledger.clone(),
            post(job, body, true)?,
        )
        .await?;
        assert_eq!(status, expected, "{job} {body}: {answer}");
    }
    assert!(ledger.records.lock().await.is_empty());
    let (status, _) = ask(
        Arc::new(StaffJobOperatorAuthorization::default()),
        ledger.clone(),
        post(
            "shape_ledger_check",
            r#"{"action":"pause","reason":"a stop for the night","drop_pending":true}"#,
            true,
        )?,
    )
    .await?;
    assert_eq!(
        status,
        StatusCode::CREATED,
        "a pause may drop what is pending"
    );
    Ok(())
}

#[tokio::test]
async fn a_ledger_that_cannot_be_written_answers_503() -> Result<(), Box<dyn Error>> {
    let ledger = Arc::new(RecordingLedger {
        down: true,
        ..RecordingLedger::default()
    });
    let (status, _) = ask(
        Arc::new(StaffJobOperatorAuthorization::default()),
        ledger,
        post("shape_ledger_check", RUN_NOW, true)?,
    )
    .await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    Ok(())
}

#[tokio::test]
async fn a_recorded_request_is_switched_and_a_host_without_the_switch_directory_records_nothing(
) -> Result<(), Box<dyn Error>> {
    // Root ADR-0282 §3: the runner reads the switch; without it the request is refused first.
    let ledger = Arc::new(RecordingLedger::default());
    let switches = Arc::new(RecordingSwitchBoard::default());
    let (status, _) = ask_with(
        Arc::new(StaffJobOperatorAuthorization::default()),
        ledger.clone(),
        switches.clone(),
        post("shape_ledger_check", RUN_NOW, true)?,
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED);
    let applied = switches
        .applied
        .lock()
        .map_err(|_| "poisoned")?
        .iter()
        .map(|record| record.id)
        .collect::<Vec<_>>();
    let recorded = ledger
        .records
        .lock()
        .await
        .iter()
        .map(|record| record.id)
        .collect::<Vec<_>>();
    assert_eq!(
        applied, recorded,
        "the switched request is the recorded one"
    );

    let ledger = Arc::new(RecordingLedger::default());
    let (status, _) = ask_with(
        Arc::new(StaffJobOperatorAuthorization::default()),
        ledger.clone(),
        Arc::new(RecordingSwitchBoard {
            ready: false,
            ..RecordingSwitchBoard::default()
        }),
        post("shape_ledger_check", RUN_NOW, true)?,
    )
    .await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        ledger.records.lock().await.is_empty(),
        "recorded without a switch board"
    );
    Ok(())
}

#[tokio::test]
async fn a_window_override_is_recorded_with_its_end_and_a_bad_one_is_refused(
) -> Result<(), Box<dyn Error>> {
    // A job's contract window (the court auction's 01:00-06:00 KST) overridden for a bounded time.
    let ledger = Arc::new(RecordingLedger::default());
    let (status, body) = ask(
        Arc::new(StaffJobOperatorAuthorization::default()),
        ledger.clone(),
        post(
            "shape_ledger_check",
            r#"{"action":"set_window","reason":"collect in the day once","window_start":"09:00","window_end":"18:00","window_hours":3}"#,
            true,
        )?,
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["window_start"], "09:00");
    assert_eq!(body["window_end"], "18:00");
    let records = ledger.records.lock().await.clone();
    let [record] = records.as_slice() else {
        return Err(format!("expected one record, got {}", records.len()).into());
    };
    assert_eq!(
        record
            .expires_at
            .map(|at| (at - record.requested_at).num_hours()),
        Some(3)
    );
    for body in [
        r#"{"action":"set_window","reason":"r","window_start":"09:00","window_end":"18:00"}"#,
        r#"{"action":"set_window","reason":"r"}"#,
        r#"{"action":"set_window","reason":"r","window_start":"9:00","window_end":"18:00","window_hours":3}"#,
        r#"{"action":"set_window","reason":"r","window_start":"09:00","window_end":"18:00","window_hours":169}"#,
        r#"{"action":"pause","reason":"r","window_start":"09:00","window_end":"18:00","window_hours":3}"#,
    ] {
        let (status, answer) = ask(
            Arc::new(StaffJobOperatorAuthorization::default()),
            ledger.clone(),
            post("shape_ledger_check", body, true)?,
        )
        .await?;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}: {answer}");
    }
    assert_eq!(
        ledger.records.lock().await.len(),
        1,
        "a refused window was recorded"
    );
    Ok(())
}

#[tokio::test]
async fn a_promotion_request_names_its_edition_and_is_asked_of_the_readiness_check(
) -> Result<(), Box<dyn Error>> {
    // Root ADR-0381: the console asks to serve another edition; the readiness check grants it.
    let ledger = Arc::new(RecordingLedger::default());
    let (status, body) = ask(
        Arc::new(StaffJobOperatorAuthorization::default()),
        ledger.clone(),
        post(
            "parcel_edition_readiness",
            r#"{"action":"promote_edition","reason":"the newer edition is all there","edition":"209910"}"#,
            true,
        )?,
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["edition"], "209910");
    let records = ledger.records.lock().await.clone();
    let [record] = records.as_slice() else {
        return Err(format!("expected one record, got {}", records.len()).into());
    };
    assert_eq!(
        record
            .expires_at
            .map(|at| (at - record.requested_at).num_hours()),
        Some(48)
    );
    for (job, body) in [
        (
            "parcel_edition_readiness",
            r#"{"action":"promote_edition","reason":"r"}"#,
        ),
        (
            "parcel_edition_readiness",
            r#"{"action":"promote_edition","reason":"r","edition":"2099-10"}"#,
        ),
        (
            "parcel_edition_readiness",
            r#"{"action":"run_now","reason":"r","edition":"209910"}"#,
        ),
        (
            "shape_ledger_check",
            r#"{"action":"promote_edition","reason":"r","edition":"209910"}"#,
        ),
    ] {
        let (status, answer) = ask(
            Arc::new(StaffJobOperatorAuthorization::default()),
            ledger.clone(),
            post(job, body, true)?,
        )
        .await?;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{job} {body}: {answer}"
        );
    }
    assert_eq!(
        ledger.records.lock().await.len(),
        1,
        "a refused promotion was recorded"
    );
    Ok(())
}

#[tokio::test]
async fn a_cut_over_is_approved_of_its_runner_and_a_full_bake_of_a_bake_job(
) -> Result<(), Box<dyn Error>> {
    // Root ADR-0433, the 2026-11-06 cut-over: at 00:24 a sudo password failed, then a hand-written
    // `90-force-full.conf` drop-in made the public auction lane's bake full, and at 00:37 and 03:46
    // `sudo by-pnu-pack-operator.sh parcel-ownership cutover 1` started the cut-over. Both are now
    // approvals of a staff identity with a reason.
    let ledger = Arc::new(RecordingLedger::default());
    let board = Arc::new(RecordingSwitchBoard::default());
    let (status, body) = ask_with(
        Arc::new(StaffJobOperatorAuthorization::default()),
        ledger.clone(),
        board.clone(),
        post(
            "by_pnu_lane_cutover",
            r#"{"action":"approve_cutover","reason":"the energy lane's Gold fits the window first","lanes":"parcel-energy,parcel-ownership","generation":1}"#,
            true,
        )?,
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    assert_eq!(body["lanes"], "parcel-energy,parcel-ownership");
    assert_eq!(body["generation"], 1);
    let (status, body) = ask_with(
        Arc::new(StaffJobOperatorAuthorization::default()),
        ledger.clone(),
        board.clone(),
        post(
            "by_pnu_public_auction_bake",
            r#"{"action":"force_full","reason":"the public auction lane re-bases before the cut-over","lanes":"parcel-public-auction"}"#,
            true,
        )?,
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let (status, body) = ask_with(
        Arc::new(StaffJobOperatorAuthorization::default()),
        ledger.clone(),
        board.clone(),
        post(
            "by_pnu_lane_cutover",
            r#"{"action":"stop","reason":"the generation was baked from the wrong Gold"}"#,
            true,
        )?,
    )
    .await?;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let records = ledger.records.lock().await.clone();
    let hours: Vec<Option<i64>> = records
        .iter()
        .map(|record| {
            record
                .expires_at
                .map(|at| (at - record.requested_at).num_hours())
        })
        .collect();
    assert_eq!(hours, [Some(48), Some(168), None]);
    assert_eq!(
        board.applied.lock().map_err(|_| "poisoned")?.len(),
        3,
        "every recorded approval is switched"
    );
    Ok(())
}

/// Release approvals the route refuses before the ledger (root ADR-0433).
const REFUSED_RELEASE_REQUESTS: [(&str, &str); 12] = [
    // An approval names its lanes and generation.
    (
        "by_pnu_lane_cutover",
        r#"{"action":"approve_cutover","reason":"r","generation":1}"#,
    ),
    (
        "by_pnu_lane_cutover",
        r#"{"action":"approve_cutover","reason":"r","lanes":"lanes"}"#,
    ),
    (
        "by_pnu_lane_cutover",
        r#"{"action":"approve_cutover","reason":"r","lanes":"lanes","generation":0}"#,
    ),
    (
        "by_pnu_lane_cutover",
        r#"{"action":"approve_cutover","reason":"r","lanes":"parcel-energy,parcel-energy","generation":1}"#,
    ),
    // And no reason, no approval: the reason is the audit.
    (
        "by_pnu_lane_cutover",
        r#"{"action":"approve_cutover","reason":" ","lanes":"lanes","generation":1}"#,
    ),
    // The runner takes only an approval and a stop, and an approval is only the runner's.
    (
        "by_pnu_lane_cutover",
        r#"{"action":"run_now","reason":"r"}"#,
    ),
    (
        "shape_ledger_check",
        r#"{"action":"approve_cutover","reason":"r","lanes":"lanes","generation":1}"#,
    ),
    // A full bake is one lane of a by-PNU bake.
    (
        "shape_ledger_check",
        r#"{"action":"force_full","reason":"r","lanes":"parcel"}"#,
    ),
    (
        "by_pnu_serving_bake",
        r#"{"action":"force_full","reason":"r","lanes":"parcel,building"}"#,
    ),
    (
        "by_pnu_serving_bake",
        r#"{"action":"force_full","reason":"r"}"#,
    ),
    (
        "by_pnu_serving_bake",
        r#"{"action":"force_full","reason":"r","lanes":"parcel","generation":2}"#,
    ),
    // Nothing else names a lane.
    (
        "shape_ledger_check",
        r#"{"action":"run_now","reason":"r","lanes":"parcel"}"#,
    ),
];

#[tokio::test]
async fn a_release_approval_that_breaks_a_rule_is_refused_before_the_ledger(
) -> Result<(), Box<dyn Error>> {
    let ledger = Arc::new(RecordingLedger::default());
    for (job, body) in REFUSED_RELEASE_REQUESTS {
        let (status, answer) = ask(
            Arc::new(StaffJobOperatorAuthorization::default()),
            ledger.clone(),
            post(job, body, true)?,
        )
        .await?;
        assert_eq!(
            status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{job} {body}: {answer}"
        );
    }
    assert!(
        ledger.records.lock().await.is_empty(),
        "a refused approval was recorded"
    );
    Ok(())
}
