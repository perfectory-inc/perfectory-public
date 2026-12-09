#![allow(clippy::expect_used, clippy::unwrap_used)]

// These tests need a live Redis named by REDIS_URL: they are ignored by default and fail loudly
// without it (`cargo test -- --ignored` against a Redis). A test reads the environment here, in the
// sibling test file, never in the library (root ADR-0410 R1).

use super::*;
use deadpool_redis::{Config, Runtime};

fn pool() -> Pool {
    let url = std::env::var("REDIS_URL").expect("REDIS_URL names the Redis these tests use");
    Config::from_url(url)
        .create_pool(Some(Runtime::Tokio1))
        .expect("redis pool")
}

fn unique_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{}-{nanos}", std::process::id())
}

#[tokio::test]
#[ignore = "requires a live Redis (REDIS_URL)"]
async fn deny_then_is_denied_true() {
    let dl = RedisJtiDenylist::new(pool());
    let jti = format!("test-{}", unique_suffix());
    assert!(!dl.is_denied(&jti).await.expect("query"));
    dl.deny(&jti, 60).await.expect("deny");
    assert!(dl.is_denied(&jti).await.expect("query"));
}

#[tokio::test]
#[ignore = "requires a live Redis (REDIS_URL)"]
async fn unknown_jti_not_denied() {
    let dl = RedisJtiDenylist::new(pool());
    let jti = format!("nonexistent-{}", unique_suffix());
    assert!(!dl.is_denied(&jti).await.expect("query"));
}
