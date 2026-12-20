//! `map_sqlx_err` unique violation 분기 검증 — 진짜 `PG` `INSERT` 중복으로 검증.

#![allow(clippy::expect_used, clippy::unwrap_used)]
#![cfg(feature = "integration")]

mod common;

use analysis_report_domain::repository::RepoError;
use gongzzang_persistence::error_map::map_sqlx_err;

use common::setup_test_pool;

#[tokio::test]
async fn unique_violation_maps_to_conflict() {
    let pool = setup_test_pool().await;
    let mut tx = pool.begin().await.unwrap();
    sqlx::query("create temp table unique_probe (k int primary key) on commit drop")
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("insert into unique_probe values (1)")
        .execute(&mut *tx)
        .await
        .expect("first insert");
    let err = sqlx::query("insert into unique_probe values (1)")
        .execute(&mut *tx)
        .await
        .unwrap_err();
    assert!(matches!(
        map_sqlx_err::<RepoError>(err),
        RepoError::Conflict
    ));
}
