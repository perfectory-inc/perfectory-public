#![allow(clippy::expect_used, clippy::unwrap_used)]

// The Redis these tests need is the CI service container's, named by REDIS_URL: a test reads the
// environment here, in the sibling test file, never in the library (root ADR-0410 R1).

use super::*;
use deadpool_redis::{Config, Runtime};

fn pool() -> Option<Pool> {
    let url = std::env::var("REDIS_URL").ok()?;
    let cfg = Config::from_url(url);
    cfg.create_pool(Some(Runtime::Tokio1)).ok()
}

fn unique_suffix() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    format!("{}-{nanos}", std::process::id())
}

#[tokio::test]
async fn deny_then_is_denied_true() {
    let Some(p) = pool() else {
        // REDIS_URL 미설정 시 skip — CI Redis service container 필요.
        return;
    };
    let dl = RedisJtiDenylist::new(p);
    let jti = format!("test-{}", unique_suffix());
    assert!(!dl.is_denied(&jti).await.expect("query"));
    dl.deny(&jti, 60).await.expect("deny");
    assert!(dl.is_denied(&jti).await.expect("query"));
}

#[tokio::test]
async fn unknown_jti_not_denied() {
    let Some(p) = pool() else {
        // REDIS_URL 미설정 시 skip — CI Redis service container 필요.
        return;
    };
    let dl = RedisJtiDenylist::new(p);
    let jti = format!("nonexistent-{}", unique_suffix());
    assert!(!dl.is_denied(&jti).await.expect("query"));
}
