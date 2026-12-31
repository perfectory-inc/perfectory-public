//! The steward routes: who may call them, what reaches the store, and
//! what each refusal answers, for parcel and 법정동 items alike.

use super::*;
use chrono::{TimeZone, Utc};
use stewardship_application::{
    DecideCommand, DecideOutcome, DecisionRecord, LineageStewardshipStore, ReviewItemFilter,
    ReviewItemView, Waiting,
};
use stewardship_domain::{
    Claim, ItemKind, LegalDongEvidence, Outcome, ReviewItem, ReviewStatus, StewardshipError,
};

const REVIEWER_TOKEN: &str = "900000000000000001:LineageSteward";
const ADJUDICATOR_TOKEN: &str = "900000000000000002:LineageAdjudicator";
const ITEM: &str = "00000000-0000-5000-8000-000000000001";
const PNU: &str = "9999930100100010000";
// Synthetic 법정동 codes in the repository-reserved 99999 namespace (public-repository-safety).
const OLD_DONG: &str = "9999910100";
const NEW_DONG: &str = "9999930100";

const REVIEWER: &str = "900000000000000001";
const ADJUDICATOR: &str = "900000000000000002";

fn record() -> DecisionRecord {
    DecisionRecord {
        decision_id: uuid::Uuid::from_u128(9),
        item_id: uuid::Uuid::from_u128(1),
        subject_code: PNU.to_owned(),
        outcome: Outcome::NotALink,
        candidate_code: None,
        reason_code: None,
        note: String::new(),
        decided_by: REVIEWER.to_owned(),
        decided_at: Utc
            .with_ymd_and_hms(2099, 9, 30, 12, 0, 0)
            .single()
            .unwrap_or_default(),
        requires_approval: false,
        approval: None,
        approval_note: None,
        approved_by: None,
        approved_at: None,
        in_effect: true,
    }
}

/// Records every call and answers with a configured error, if any.
#[derive(Default)]
struct RecordingStewardStore {
    filters: Mutex<Vec<ReviewItemFilter>>,
    decisions: Mutex<Vec<DecideCommand>>,
    approvals: Mutex<Vec<(uuid::Uuid, String, bool)>>,
    error: Mutex<Option<StewardshipError>>,
}

impl RecordingStewardStore {
    fn failing(error: StewardshipError) -> Self {
        Self {
            error: Mutex::new(Some(error)),
            ..Self::default()
        }
    }

    async fn configured(&self) -> Result<(), StewardshipError> {
        self.error.lock().await.take().map_or(Ok(()), Err)
    }
}

#[async_trait]
impl LineageStewardshipStore for RecordingStewardStore {
    async fn waiting(&self) -> Result<Vec<Waiting>, StewardshipError> {
        self.configured().await?;
        Ok(vec![Waiting {
            queue: "lineage".to_owned(),
            waiting: 2,
            since: None,
        }])
    }

    async fn list_items(
        &self,
        filter: ReviewItemFilter,
        _now: chrono::DateTime<Utc>,
    ) -> Result<Vec<ReviewItemView>, StewardshipError> {
        self.configured().await?;
        let parcel = ReviewItem {
            item_id: uuid::Uuid::from_u128(1),
            kind: ItemKind::Parcel,
            subject_code: PNU.to_owned(),
            status: ReviewStatus::Pending,
            candidates_json: "[]".to_owned(),
            evidence_json: None,
        };
        let dong = ReviewItem {
            item_id: uuid::Uuid::from_u128(2),
            kind: ItemKind::LegalDong,
            subject_code: OLD_DONG.to_owned(),
            status: ReviewStatus::Steward,
            candidates_json: format!(
                r#"[{{"code": "{NEW_DONG}", "name": "합성시 새동", "created_date": "2099-07-01"}}]"#
            ),
            evidence_json: Some(
                serde_json::to_string(&LegalDongEvidence {
                    name: "합성시 옛동".to_owned(),
                    official_history: "read".to_owned(),
                    ..LegalDongEvidence::default()
                })
                .map_err(|error| StewardshipError::InvalidItem(error.to_string()))?,
            ),
        };
        let limit = filter.limit as usize;
        let kind = filter.kind;
        self.filters.lock().await.push(filter);
        Ok([dong, parcel]
            .into_iter()
            .filter(|item| kind.is_none_or(|kind| item.kind == kind))
            .take(limit)
            .map(|item| ReviewItemView {
                item,
                claim: None,
                decisions: Vec::new(),
            })
            .collect())
    }

    async fn get_item(
        &self,
        _item_id: uuid::Uuid,
        _now: chrono::DateTime<Utc>,
    ) -> Result<ReviewItemView, StewardshipError> {
        self.configured().await?;
        Err(StewardshipError::ItemNotFound)
    }

    async fn claim(
        &self,
        _item_id: uuid::Uuid,
        steward: &str,
        now: chrono::DateTime<Utc>,
    ) -> Result<Claim, StewardshipError> {
        self.configured().await?;
        Ok(Claim {
            claimed_by: steward.to_owned(),
            expires_at: now,
        })
    }

    async fn release(&self, _item_id: uuid::Uuid, _steward: &str) -> Result<(), StewardshipError> {
        self.configured().await
    }

    async fn decide(&self, command: DecideCommand) -> Result<DecideOutcome, StewardshipError> {
        self.decisions.lock().await.push(command);
        self.configured().await?;
        Ok(DecideOutcome::Recorded(record()))
    }

    async fn approve(
        &self,
        decision_id: uuid::Uuid,
        approver: &str,
        accept: bool,
        _note: String,
    ) -> Result<DecisionRecord, StewardshipError> {
        self.approvals
            .lock()
            .await
            .push((decision_id, approver.to_owned(), accept));
        self.configured().await?;
        Ok(record())
    }
}

fn app(store: Arc<RecordingStewardStore>) -> anyhow::Result<Router> {
    super::app(&AppState::for_test()?.with_lineage_stewardship_store(store))
}

fn decision_body() -> String {
    serde_json::json!({
        "outcome": "not_a_link",
        "reason_code": "site_survey",
        "note": "",
        "evidence_etag": "0".repeat(64),
    })
    .to_string()
}

fn request(
    method: Method,
    uri: &str,
    token: Option<&str>,
    key: Option<&str>,
    body: String,
) -> Result<Request<Body>, axum::http::Error> {
    let mut builder = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::CONTENT_TYPE, "application/json");
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = key {
        builder = builder.header("idempotency-key", key);
    }
    builder.body(Body::from(body))
}

fn decide_uri(query: &str) -> String {
    format!("/catalog/v1/lineage-review/items/{ITEM}/decisions{query}")
}

#[tokio::test]
async fn the_menu_reads_how_many_wait() -> Result<(), Box<dyn Error>> {
    let response = app(Arc::default())?
        .oneshot(request(
            Method::GET,
            "/catalog/v1/lineage-review/waiting",
            Some(REVIEWER_TOKEN),
            None,
            String::new(),
        )?)
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
    assert_eq!(
        body,
        serde_json::json!({ "queues": [{ "queue": "lineage", "waiting": 2, "since": null }] })
    );
    Ok(())
}

#[tokio::test]
async fn a_decision_without_a_token_is_refused_before_the_store() -> Result<(), Box<dyn Error>> {
    let store = Arc::new(RecordingStewardStore::default());
    let response = app(store.clone())?
        .oneshot(request(
            Method::POST,
            &decide_uri(""),
            None,
            Some("decide-key-0001"),
            decision_body(),
        )?)
        .await?;
    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    assert!(store.decisions.lock().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn a_decision_reaches_the_store_as_the_authorized_steward() -> Result<(), Box<dyn Error>> {
    let store = Arc::new(RecordingStewardStore::default());
    let response = app(store.clone())?
        .oneshot(request(
            Method::POST,
            &decide_uri(""),
            Some(REVIEWER_TOKEN),
            Some("decide-key-0001"),
            decision_body(),
        )?)
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
    assert_eq!(body["disposition"], "recorded");
    let decisions = store.decisions.lock().await;
    assert_eq!(decisions.len(), 1);
    assert_eq!(
        decisions[0].decider, REVIEWER,
        "the decider is who signed in, not who the body names"
    );
    assert_eq!(decisions[0].idempotency_key, "decide-key-0001");
    assert!(!decisions[0].dry_run);
    drop(decisions);
    Ok(())
}

#[tokio::test]
async fn a_decision_needs_an_idempotency_key_unless_it_is_a_dry_run() -> Result<(), Box<dyn Error>>
{
    let store = Arc::new(RecordingStewardStore::default());
    let router = app(store.clone())?;
    let missing = router
        .clone()
        .oneshot(request(
            Method::POST,
            &decide_uri(""),
            Some(REVIEWER_TOKEN),
            None,
            decision_body(),
        )?)
        .await?;
    assert_eq!(missing.status(), StatusCode::BAD_REQUEST);
    assert!(store.decisions.lock().await.is_empty());

    let dry = router
        .oneshot(request(
            Method::POST,
            &decide_uri("?dry_run=true"),
            Some(REVIEWER_TOKEN),
            None,
            decision_body(),
        )?)
        .await?;
    assert_eq!(dry.status(), StatusCode::OK);
    assert!(store.decisions.lock().await[0].dry_run);
    Ok(())
}

#[tokio::test]
async fn a_body_cannot_smuggle_fields_the_contract_does_not_name() -> Result<(), Box<dyn Error>> {
    let store = Arc::new(RecordingStewardStore::default());
    let mut body: serde_json::Value = serde_json::from_str(&decision_body())?;
    body["decided_by"] = serde_json::json!(ADJUDICATOR);
    let response = app(store.clone())?
        .oneshot(request(
            Method::POST,
            &decide_uri(""),
            Some(REVIEWER_TOKEN),
            Some("decide-key-0001"),
            body.to_string(),
        )?)
        .await?;
    assert!(response.status().is_client_error(), "{}", response.status());
    assert!(store.decisions.lock().await.is_empty());
    Ok(())
}

#[tokio::test]
async fn store_refusals_answer_with_their_own_status() -> Result<(), Box<dyn Error>> {
    for (error, status) in [
        (
            StewardshipError::StaleEvidence {
                current: "x".to_owned(),
            },
            StatusCode::CONFLICT,
        ),
        (StewardshipError::IdempotencyConflict, StatusCode::CONFLICT),
        (
            StewardshipError::ClaimedByAnother { until: Utc::now() },
            StatusCode::CONFLICT,
        ),
        (
            StewardshipError::NotACandidate(PNU.to_owned()),
            StatusCode::BAD_REQUEST,
        ),
        (
            StewardshipError::DataDecides {
                subject: OLD_DONG.to_owned(),
                status: ReviewStatus::Split,
            },
            StatusCode::CONFLICT,
        ),
        (StewardshipError::ItemNotFound, StatusCode::NOT_FOUND),
        (
            StewardshipError::Persistence("db down".to_owned()),
            StatusCode::INTERNAL_SERVER_ERROR,
        ),
    ] {
        let store = Arc::new(RecordingStewardStore::failing(error.clone()));
        let response = app(store)?
            .oneshot(request(
                Method::POST,
                &decide_uri(""),
                Some(REVIEWER_TOKEN),
                Some("decide-key-0001"),
                decision_body(),
            )?)
            .await?;
        assert_eq!(response.status(), status, "{error:?}");
    }
    Ok(())
}

#[tokio::test]
async fn only_an_adjudicator_rules_and_never_on_their_own_decision() -> Result<(), Box<dyn Error>> {
    let uri = format!("/catalog/v1/lineage-review/decisions/{ITEM}/approval");
    let body = serde_json::json!({"verdict": "approved"}).to_string();

    let store = Arc::new(RecordingStewardStore::default());
    let reviewer_only = app(store.clone())?
        .oneshot(request(
            Method::POST,
            &uri,
            Some(REVIEWER_TOKEN),
            None,
            body.clone(),
        )?)
        .await?;
    assert_eq!(reviewer_only.status(), StatusCode::FORBIDDEN);
    assert!(store.approvals.lock().await.is_empty());

    let ruled = app(store.clone())?
        .oneshot(request(
            Method::POST,
            &uri,
            Some(ADJUDICATOR_TOKEN),
            None,
            body.clone(),
        )?)
        .await?;
    assert_eq!(ruled.status(), StatusCode::OK);
    assert_eq!(
        store.approvals.lock().await.as_slice(),
        [(uuid::Uuid::parse_str(ITEM)?, ADJUDICATOR.to_owned(), true)]
    );

    let own = Arc::new(RecordingStewardStore::failing(
        StewardshipError::SelfApproval,
    ));
    let refused = app(own)?
        .oneshot(request(
            Method::POST,
            &uri,
            Some(ADJUDICATOR_TOKEN),
            None,
            body,
        )?)
        .await?;
    assert_eq!(refused.status(), StatusCode::FORBIDDEN);
    Ok(())
}

#[tokio::test]
async fn a_list_with_a_malformed_filter_is_refused() -> Result<(), Box<dyn Error>> {
    let router = app(Arc::default())?;
    for query in [
        "?limit=0",
        "?limit=201",
        "?prefix=28a",
        "?after=123",
        "?kind=building",
    ] {
        let response = router
            .clone()
            .oneshot(request(
                Method::GET,
                &format!("/catalog/v1/lineage-review/items{query}"),
                Some(REVIEWER_TOKEN),
                None,
                String::new(),
            )?)
            .await?;
        assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{query}");
    }
    let ok = router
        .oneshot(request(
            Method::GET,
            "/catalog/v1/lineage-review/items?kind=parcel&prefix=99999&limit=1",
            Some(REVIEWER_TOKEN),
            None,
            String::new(),
        )?)
        .await?;
    assert_eq!(ok.status(), StatusCode::OK);
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(ok.into_body(), usize::MAX).await?)?;
    assert_eq!(body["items"][0]["subject_code"], PNU);
    assert_eq!(body["items"][0]["kind"], "parcel");
    assert_eq!(
        body["next_after"], PNU,
        "a full page names where the next one starts"
    );
    assert_eq!(body["items"][0]["candidates"], 0);
    assert_eq!(body["items"][0]["claimed"], false);
    Ok(())
}

#[tokio::test]
async fn legal_dong_items_list_on_the_same_route_with_their_name_and_how_many_codes_they_offer(
) -> Result<(), Box<dyn Error>> {
    let store = Arc::new(RecordingStewardStore::default());
    let response = app(store.clone())?
        .oneshot(request(
            Method::GET,
            "/catalog/v1/lineage-review/items?kind=legal_dong",
            Some(REVIEWER_TOKEN),
            None,
            String::new(),
        )?)
        .await?;
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        store.filters.lock().await[0].kind,
        Some(ItemKind::LegalDong),
        "the kind filter reaches the store"
    );
    let body: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), usize::MAX).await?)?;
    let item = &body["items"][0];
    assert_eq!(
        (&item["kind"], &item["subject_code"], &item["status"]),
        (
            &serde_json::json!("legal_dong"),
            &serde_json::json!(OLD_DONG),
            &serde_json::json!("steward")
        )
    );
    assert_eq!(item["name"], "합성시 옛동");
    assert_eq!(item["candidates"], 1);
    assert!(item.get("legal_dong").is_none());
    Ok(())
}

#[tokio::test]
async fn a_legal_dong_approval_reaches_the_store_with_only_its_code_and_a_malformed_code_does_not(
) -> Result<(), Box<dyn Error>> {
    let store = Arc::new(RecordingStewardStore::default());
    let router = app(store.clone())?;
    let approve = |code: &str| {
        serde_json::json!({
            // One click: neither a reason nor a note.
            "outcome": "link", "candidate_code": code, "evidence_etag": "0".repeat(64),
        })
        .to_string()
    };
    let malformed = router
        .clone()
        .oneshot(request(
            Method::POST,
            &decide_uri(""),
            Some(REVIEWER_TOKEN),
            Some("dong-key-0001"),
            approve("99999"),
        )?)
        .await?;
    assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
    assert!(store.decisions.lock().await.is_empty());

    let accepted = router
        .oneshot(request(
            Method::POST,
            &decide_uri(""),
            Some(REVIEWER_TOKEN),
            Some("dong-key-0002"),
            approve(NEW_DONG),
        )?)
        .await?;
    assert_eq!(accepted.status(), StatusCode::OK);
    assert_eq!(
        store.decisions.lock().await[0]
            .draft
            .candidate_code
            .as_deref(),
        Some(NEW_DONG)
    );
    Ok(())
}

#[test]
fn the_openapi_document_names_every_route_and_who_opens_it() -> Result<(), Box<dyn Error>> {
    let document = serde_json::to_value(super::super::lineage_review_openapi_document())?;
    let paths = document["paths"]
        .as_object()
        .ok_or("paths must be an object")?;
    for path in [
        "/catalog/v1/lineage-review/items",
        "/catalog/v1/lineage-review/items/{id}",
        "/catalog/v1/lineage-review/items/{id}/claim",
        "/catalog/v1/lineage-review/items/{id}/release",
        "/catalog/v1/lineage-review/items/{id}/decisions",
        "/catalog/v1/lineage-review/decisions/{id}/approval",
    ] {
        let operations = paths
            .get(path)
            .and_then(serde_json::Value::as_object)
            .ok_or(path)?;
        for operation in operations.values() {
            let mut roles = vec!["Admin", "LineageAdjudicator"];
            if !path.ends_with("/approval") {
                roles.push("LineageSteward");
            }
            let opens = operation["security"][0]["staffToken"].as_array();
            let mut opens: Vec<&str> = opens
                .into_iter()
                .flatten()
                .filter_map(serde_json::Value::as_str)
                .collect();
            opens.sort_unstable();
            assert_eq!(opens, roles, "{path}");
        }
    }
    assert!(document["components"]["schemas"]["LineageDecisionRequest"].is_object());
    Ok(())
}
