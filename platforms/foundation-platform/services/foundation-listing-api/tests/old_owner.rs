//! The owner the old members' import gives an old listing (`listing.old_listing_gets_its_owner`, one-off: 옛 공짱 회원
//! 이전 완료), run as the import role on the migrated schema: the public reads the same listing before and after, one
//! whose owner or office may not act now is left as it is, and only the import role may ask.

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_listing_api::published;
use serde_json::Value;
use sqlx::PgPool;
use uuid::Uuid;

async fn old_listing(pool: &PgPool) -> TestResult<Uuid> {
    let listing = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO listing.listing_version (listing_id, version, status, published_at, updated_at, primary_pnu, \
             contract, attributes, written_as, action) \
         VALUES ($1, 1, 'published', '2099-01-01Z', '2099-01-02Z', '9999910100100010000', 'c', \
             '{\"visibility\": \"public\", \"description\": \"합성 매물\"}', 'system', 'import')",
    )
    .bind(listing)
    .execute(pool)
    .await?;
    Ok(listing)
}

/// A member the import made for an old user.
async fn imported(pool: &PgPool) -> TestResult<Uuid> {
    let member = Uuid::now_v7();
    for sql in [
        "INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $1::text)",
        "INSERT INTO member.gongzzang_import (gongzzang_user_id, member_id) VALUES (gen_random_uuid(), $1)",
        "INSERT INTO member.member_version (member_id, version, kind) VALUES ($1, 1, 'person')",
    ] {
        sqlx::query(sql).bind(member).execute(pool).await?;
    }
    Ok(member)
}

async fn give(
    importer: &PgPool,
    listing: Uuid,
    owner: Option<Uuid>,
    office: Option<Uuid>,
) -> sqlx::Result<String> {
    sqlx::query_scalar("SELECT listing.old_listing_gets_its_owner($1, $2, $3, NULL)")
        .bind(listing)
        .bind(owner)
        .bind(office)
        .fetch_one(importer)
        .await
}

fn but_its_version(mut listing: Value) -> Value {
    listing["version"].take();
    listing
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_listing_gets_its_owner_and_the_public_reads_it_as_before() -> TestResult {
    run_in_production_database("old_listing_owner", |pool| async move {
        let importer = login(&pool, "foundation_member_import").await?;
        let (owner, suspended) = (imported(&pool).await?, imported(&pool).await?);
        sqlx::query(
            "INSERT INTO member.member_suspension (member_id, version, suspended, staff_subject, reason) \
             VALUES ($1, 1, true, 'staff-sub', 'a test')",
        )
        .bind(suspended)
        .execute(&pool)
        .await?;
        // An office no one is left to act for.
        let empty = Uuid::now_v7();
        sqlx::query(
            "INSERT INTO member.organization (organization_id, kind, sigungu_code, registration_number) \
             VALUES ($1, 'brokerage', '99999', '1')",
        )
        .bind(empty)
        .execute(&pool)
        .await?;
        let listing = old_listing(&pool).await?;
        let before = published(&pool, listing).await?.map(but_its_version);
        assert!(before.is_some());

        for (who, office, answer) in [
            (None, None, "no_member"),
            (Some(Uuid::now_v7()), None, "no_member"),
            (Some(suspended), None, "member_not_acting"),
            (Some(owner), Some(empty), "office_not_acting"),
        ] {
            assert_eq!(give(&importer, listing, who, office).await?, answer);
        }
        let versions = "SELECT count(*) FROM listing.listing_version";
        let one: i64 = sqlx::query_scalar(versions).fetch_one(&pool).await?;
        assert_eq!(one, 1, "a listing left as it is gets no version");

        assert_eq!(give(&importer, listing, Some(owner), None).await?, "linked");
        assert_eq!(published(&pool, listing).await?.map(but_its_version), before);
        let (held, event): (Option<Uuid>, Option<String>) = sqlx::query_as(
            "SELECT c.owner_member_id, (SELECT e.payload->>'owner_member_id' FROM listing.outbox_event e \
             WHERE e.payload->>'listing_id' = c.listing_id::text AND e.payload->>'version' = c.version::text) \
             FROM listing.listing_current c WHERE c.listing_id = $1",
        )
        .bind(listing)
        .fetch_one(&pool)
        .await?;
        assert_eq!((held, event), (Some(owner), Some(owner.to_string())));

        assert_eq!(give(&importer, listing, Some(owner), None).await?, "already_owned");
        assert_eq!(give(&importer, Uuid::now_v7(), Some(owner), None).await?, "not_held");

        let refused = sqlx::query("SELECT FROM listing.listing_version").execute(&importer).await;
        assert!(refused.is_err(), "the import role reads no listing");
        let service = login(&pool, "foundation_listing").await?;
        assert!(give(&service, listing, Some(owner), None).await.is_err(), "no other role may ask");
        Ok(())
    })
    .await
}
