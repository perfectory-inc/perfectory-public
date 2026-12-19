//! Root ADR-0258: business verification lives only in `business_verification_queue`, every
//! status it passes through is kept in `business_verification_status_history`.

use business_verification_domain::entity::BusinessVerification;
use business_verification_domain::repository::BusinessVerificationRepository;
use chrono::{Duration, Utc};
use gongzzang_persistence::business_verification::PgBusinessVerificationRepository;

use super::common::{setup_test_pool, test_ctx, truncate_all};
use super::make_business_verification;

/// Saves a transition. `save` compares against the version read before it (see
/// `update_bumps_version_in_db`), so it is handed that version and the DB bumps it.
async fn save_transition(repo: &PgBusinessVerificationRepository, bv: &mut BusinessVerification) {
    bv.version -= 1;
    repo.save(bv, test_ctx()).await.unwrap();
    bv.version += 1;
}

#[tokio::test]
async fn every_status_is_kept_and_the_verified_business_is_the_approved_row() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let user_id = super::common::member();
    let repo = PgBusinessVerificationRepository::new(pool.clone());
    let reviewer = super::common::member();
    let now = Utc::now();

    let mut bv = make_business_verification(user_id);
    repo.save(&bv, test_ctx()).await.unwrap();
    assert!(repo
        .find_verified_business(&user_id)
        .await
        .unwrap()
        .is_none());

    bv.approve(reviewer, None, now + Duration::minutes(1))
        .unwrap();
    save_transition(&repo, &mut bv).await;
    let verified = repo.find_verified_business(&user_id).await.unwrap();
    assert_eq!(verified.map(|v| v.id), Some(bv.id.clone()));

    bv.revoke(reviewer, "폐업".to_owned(), now + Duration::minutes(2))
        .unwrap();
    save_transition(&repo, &mut bv).await;
    assert!(repo
        .find_verified_business(&user_id)
        .await
        .unwrap()
        .is_none());

    let statuses: Vec<String> = sqlx::query_scalar(
        "select status from business_verification_status_history \
         where verification_id = $1 order by history_id",
    )
    .bind(bv.id.as_str())
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(statuses, ["pending", "approved", "revoked"]);

    let err = sqlx::query("update business_verification_status_history set status = 'approved'")
        .execute(&pool)
        .await
        .expect_err("history is append-only");
    assert!(err.to_string().contains("append-only"), "{err}");
}

/// Root ADR-0264: a resubmission overwrites the queue row's documents; the history keeps the
/// documents of every submission and refuses DELETE as well as UPDATE.
#[tokio::test]
async fn a_resubmission_keeps_the_documents_it_replaced() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let user_id = super::common::member();
    let reviewer = super::common::member();
    let repo = PgBusinessVerificationRepository::new(pool.clone());
    let now = Utc::now();

    let mut bv = make_business_verification(user_id);
    let first_documents = bv.submitted_documents.clone();
    repo.save(&bv, test_ctx()).await.unwrap();
    bv.request_more_info(reviewer, "사업자등록증 재제출".to_owned(), now)
        .unwrap();
    save_transition(&repo, &mut bv).await;
    let second_documents =
        serde_json::json!({"document_keys": ["business_verification/abc/v2.pdf"]});
    bv.resubmit(second_documents.clone(), now + Duration::minutes(1))
        .unwrap();
    save_transition(&repo, &mut bv).await;

    let history: Vec<(String, Option<serde_json::Value>)> = sqlx::query_as(
        "select status, submitted_documents from business_verification_status_history \
         where verification_id = $1 order by history_id",
    )
    .bind(bv.id.as_str())
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(
        history,
        vec![
            ("pending".to_owned(), Some(first_documents.clone())),
            ("needs_more_info".to_owned(), Some(first_documents)),
            ("pending".to_owned(), Some(second_documents)),
        ]
    );

    let err = sqlx::query("delete from business_verification_status_history")
        .execute(&pool)
        .await
        .expect_err("history is append-only");
    assert!(err.to_string().contains("append-only"), "{err}");
}
