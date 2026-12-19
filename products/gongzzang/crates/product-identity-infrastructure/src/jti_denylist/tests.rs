#![allow(clippy::expect_used, clippy::unwrap_used)]

// These tests need a migrated gongzzang database named by DATABASE_URL: they are ignored by default and fail
// loudly without it (`cargo test -- --ignored` against one). A test reads the environment here, in the sibling
// test file, never in the library (root ADR-0410 R1).

use super::*;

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
#[ignore = "requires a migrated database (DATABASE_URL)"]
async fn deny_then_is_denied_true() {
    let dl = PgJtiDenylist::new(pool().await);
    let jti = format!("test-{}", unique_suffix());
    assert!(!dl.is_denied(&jti).await.expect("query"));
    dl.deny(&jti, 60).await.expect("deny");
    assert!(dl.is_denied(&jti).await.expect("query"));
}

#[tokio::test]
#[ignore = "requires a migrated database (DATABASE_URL)"]
async fn unknown_jti_not_denied() {
    let dl = PgJtiDenylist::new(pool().await);
    let jti = format!("nonexistent-{}", unique_suffix());
    assert!(!dl.is_denied(&jti).await.expect("query"));
}

#[tokio::test]
#[ignore = "requires a migrated database (DATABASE_URL)"]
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
