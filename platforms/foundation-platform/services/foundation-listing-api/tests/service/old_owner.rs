//! The owner the old members' import gives an old listing (`listing.old_listing_gets_its_owner`, one-off: 옛 공짱 회원
//! 이전 완료), run as the import role on the migrated schema: the public reads the same listing before and after, one
//! whose owner or office may not act now is left as it is, and only the import role may ask.

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

use crate::stage::{As, Stage, PNU};

/// A listing the old service's import wrote, as the move left it.
async fn old_listing(pool: &PgPool) -> TestResult<Uuid> {
    let listing = Uuid::now_v7();
    let body = json!({ "visibility": "public", "description": "합성 매물", "parcels": [{ "pnu": PNU }], "spaces": [] });
    for sql in [
        "INSERT INTO listing.listing_version (listing_id, version, publication, revision, published_at, updated_at, contract, \
             body, written_as, action) \
         VALUES ($1, 1, 'published', 'none', '2099-01-01Z', '2099-01-02Z', 'c', $2, 'system', 'import')",
        "INSERT INTO listing.listing (listing_id, version, publication, revision, published_version, visibility, filterable, \
             body, published_at, updated_at) \
         VALUES ($1, 1, 'published', 'none', 1, 'public', '{}', $2, '2099-01-01Z', '2099-01-02Z')",
    ] {
        sqlx::query(sql).bind(listing).bind(&body).execute(pool).await?;
    }
    Ok(listing)
}

/// A member the import made for an old user.
async fn imported(stage: &Stage) -> TestResult<Uuid> {
    let member = Uuid::now_v7();
    for sql in [
        "INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $1::text)",
        "INSERT INTO member.gongzzang_import (gongzzang_user_id, member_id) VALUES (gen_random_uuid(), $1)",
        "INSERT INTO member.member_version (member_id, version, kind) VALUES ($1, 1, 'person')",
    ] {
        sqlx::query(sql).bind(member).execute(&stage.admin).await?;
    }
    stage.verifies(member).await?;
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
    run_in_production_database("old_listing_owner", |admin| async move {
        let stage = Stage::new(admin).await?;
        let importer = login(&stage.admin, "foundation_member_import").await?;
        let (owner, suspended) = (imported(&stage).await?, imported(&stage).await?);
        stage.suspend(suspended, true).await?;
        // An office no one is left to act for.
        let empty = stage.office(&[]).await?;
        let listing = old_listing(&stage.admin).await?;
        let read = || async {
            let shown = stage
                .get(As::Guest, &format!("/v1/listings/{listing}"))
                .await?;
            shown
                .ok()
                .map(|shown| but_its_version(shown["listing"].clone()))
        };
        let before = read().await?;

        for (who, office, answer) in [
            (None, None, "no_member"),
            (Some(Uuid::now_v7()), None, "no_member"),
            (Some(suspended), None, "member_not_acting"),
            (Some(owner), Some(empty), "office_not_acting"),
        ] {
            assert_eq!(give(&importer, listing, who, office).await?, answer);
        }
        assert_eq!(
            stage.version(listing).await?,
            1,
            "a listing left as it is gets no version"
        );

        assert_eq!(give(&importer, listing, Some(owner), None).await?, "linked");
        assert_eq!((read().await?, stage.version(listing).await?), (before, 2));
        let held: Option<Uuid> =
            sqlx::query_scalar("SELECT owner_member_id FROM listing.listing WHERE listing_id = $1")
                .bind(listing)
                .fetch_one(&stage.admin)
                .await?;
        assert_eq!(held, Some(owner));

        assert_eq!(
            give(&importer, listing, Some(owner), None).await?,
            "already_owned"
        );
        assert_eq!(
            give(&importer, Uuid::now_v7(), Some(owner), None).await?,
            "not_held"
        );

        let refused = sqlx::query("SELECT FROM listing.listing_version")
            .execute(&importer)
            .await;
        assert!(refused.is_err(), "the import role reads no listing");
        assert!(
            give(&stage.pool, listing, Some(owner), None).await.is_err(),
            "no other role may ask"
        );
        Ok(())
    })
    .await
}
