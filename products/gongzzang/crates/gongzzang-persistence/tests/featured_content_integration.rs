//! `PgFeaturedContentRepository` 통합 테스트.

#![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]
#![cfg(feature = "integration")]

mod common;

use chrono::{Duration, Utc};
use featured_content_domain::repository::FeaturedContentRepository;
use featured_content_domain::{
    FeaturedContent, FeaturedContentFeatureKind, FeaturedContentTargetKind,
};
use gongzzang_persistence::featured_content::PgFeaturedContentRepository;
use shared_kernel::mutation::MutationContext;

use common::{setup_test_pool, truncate_all};

fn make_featured(
    target_id: &str,
    feature_kind: FeaturedContentFeatureKind,
    weight: i32,
    starts_offset_secs: i64,
    duration_secs: i64,
) -> FeaturedContent {
    let now = Utc::now();
    let starts_at = now + Duration::seconds(starts_offset_secs);
    FeaturedContent::try_new(
        FeaturedContentTargetKind::Listing,
        target_id,
        feature_kind,
        weight,
        starts_at,
        starts_at + Duration::seconds(duration_secs),
        None,
        now,
    )
    .expect("valid featured content")
}

#[tokio::test]
async fn save_inserts_featured_content_and_audit_in_one_transaction() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let admin = common::member();
    let repo = PgFeaturedContentRepository::new(pool.clone());
    let featured_content = make_featured(
        "00000000-0000-7000-8000-000000000001",
        FeaturedContentFeatureKind::HomepageFeatured,
        10,
        -3600,
        86_400,
    );

    repo.save(
        &featured_content,
        MutationContext::new_user_action(admin, "corr_01HXY8RRPT4F8S1L01", "create"),
    )
    .await
    .unwrap();

    let row_count: i64 = sqlx::query_scalar("select count(*) from featured_content where id = $1")
        .bind(featured_content.id.as_str())
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(row_count, 1);

    let audit_count: i64 = sqlx::query_scalar(
        "select count(*) from audit_log where resource_kind = 'featured_content' and resource_id = $1",
    )
    .bind(featured_content.id.as_str())
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(audit_count, 1);

    let fetched = repo
        .find_by_id(&featured_content.id)
        .await
        .unwrap()
        .expect("present");
    assert_eq!(fetched.target_id, "00000000-0000-7000-8000-000000000001");
    assert_eq!(fetched.weight, 10);
}

#[tokio::test]
async fn find_active_filters_by_time_window_and_feature_kind() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let admin = common::member();
    let repo = PgFeaturedContentRepository::new(pool);

    for featured_content in [
        make_featured(
            "00000000-0000-7000-8000-000000000002",
            FeaturedContentFeatureKind::HomepageFeatured,
            5,
            -3600,
            7200,
        ),
        make_featured(
            "00000000-0000-7000-8000-000000000003",
            FeaturedContentFeatureKind::HomepageFeatured,
            5,
            7200,
            3600,
        ),
        make_featured(
            "00000000-0000-7000-8000-000000000004",
            FeaturedContentFeatureKind::SearchTop,
            99,
            -3600,
            7200,
        ),
    ] {
        repo.save(
            &featured_content,
            MutationContext::new_user_action(admin, "corr_01HXY8RRPT4F8S1L02", "create"),
        )
        .await
        .unwrap();
    }

    let results = repo
        .find_active(FeaturedContentFeatureKind::HomepageFeatured, Utc::now())
        .await
        .unwrap();
    assert_eq!(results.len(), 1);
    assert_eq!(results[0].target_id, "00000000-0000-7000-8000-000000000002");
}

/// 산업단지 대상은 lakehouse complex id(UUIDv5)만 — Catalog id(UUIDv7)는 거부.
#[tokio::test]
async fn industrial_complex_target_accepts_only_lakehouse_complex_id() {
    let pool = setup_test_pool().await;
    truncate_all(&pool).await;
    let admin = common::member();
    let repo = PgFeaturedContentRepository::new(pool);
    let now = Utc::now();
    let complex = |target_id: &str| {
        FeaturedContent::try_new(
            FeaturedContentTargetKind::IndustrialComplex,
            target_id,
            FeaturedContentFeatureKind::HomepageFeatured,
            1,
            now,
            now + Duration::hours(1),
            None,
            now,
        )
        .expect("valid featured content")
    };
    let ctx = || MutationContext::new_user_action(admin, "corr_01HXY8RRPT4F8S1L03", "create");

    repo.save(&complex("00000000-0000-5000-8000-000000000001"), ctx())
        .await
        .expect("UUIDv5 lakehouse complex id is accepted");
    repo.save(&complex("00000000-0000-7000-8000-000000000001"), ctx())
        .await
        .expect_err("UUIDv7 Catalog id must be rejected");
}
