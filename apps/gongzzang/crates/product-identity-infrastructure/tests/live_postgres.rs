//! What this crate reads and writes in the gongzzang database (`cargo xtask integration gongzzang postgres`).

#![allow(clippy::expect_used, clippy::unwrap_used)]

use product_identity_infrastructure::audit::{self, AuthEvent};
use product_identity_infrastructure::jti_denylist::{JtiDenylist, PgJtiDenylist};
use sqlx::PgPool;

async fn pool() -> PgPool {
    let url =
        std::env::var("DATABASE_URL").expect("DATABASE_URL names the database these tests use");
    PgPool::connect(&url).await.expect("postgres pool")
}

fn unique_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{}-{nanos}", std::process::id())
}

#[tokio::test]
#[ignore = "live:postgres: requires a migrated gongzzang database (DATABASE_URL)"]
async fn deny_then_is_denied_true() {
    let dl = PgJtiDenylist::new(pool().await);
    let jti = format!("test-{}", unique_suffix());
    assert!(!dl.is_denied(&jti).await.expect("query"));
    dl.deny(&jti, 60).await.expect("deny");
    assert!(dl.is_denied(&jti).await.expect("query"));
}

#[tokio::test]
#[ignore = "live:postgres: requires a migrated gongzzang database (DATABASE_URL)"]
async fn unknown_jti_not_denied() {
    let dl = PgJtiDenylist::new(pool().await);
    let jti = format!("nonexistent-{}", unique_suffix());
    assert!(!dl.is_denied(&jti).await.expect("query"));
}

#[tokio::test]
#[ignore = "live:postgres: requires a migrated gongzzang database (DATABASE_URL)"]
async fn an_expired_denial_no_longer_denies() {
    let pool = pool().await;
    let jti = format!("expired-{}", unique_suffix());
    sqlx::query(
        "INSERT INTO denied_token (jti, expires_at) VALUES ($1, now() - interval '1 second')",
    )
    .bind(&jti)
    .execute(&pool)
    .await
    .expect("insert");
    assert!(!PgJtiDenylist::new(pool)
        .is_denied(&jti)
        .await
        .expect("query"));
}

#[tokio::test]
#[ignore = "live:postgres: requires a migrated gongzzang database (DATABASE_URL)"]
async fn an_auth_event_is_one_audit_row() {
    let pool = pool().await;
    let correlation_id = format!("test-{}", unique_suffix());
    let event = AuthEvent::Logout {
        user_sub: "sub".into(),
        jti: "jti".into(),
    };
    audit::write(&pool, &event, &correlation_id)
        .await
        .expect("audit write");
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT action::text, resource_id::text FROM audit_log WHERE correlation_id = $1",
    )
    .bind(&correlation_id)
    .fetch_all(&pool)
    .await
    .expect("query");
    assert_eq!(rows, [("auth.logout".to_owned(), "sub".to_owned())]);
}
