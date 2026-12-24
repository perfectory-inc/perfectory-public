//! How many photos a member uploads in a day.

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_listing_api::photo::counted;
use uuid::Uuid;

use crate::stage::{ERASER, LISTING};

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_asks_for_so_many_photo_uploads_a_day() -> TestResult<()> {
    run_in_production_database("photo_uploads", |admin| async move {
        let (pool, eraser) = (login(&admin, LISTING).await?, login(&admin, ERASER).await?);
        let (member, other) = (Uuid::now_v7(), Uuid::now_v7());
        let ask = |who| counted(&pool, who, Uuid::now_v7(), 2);
        // Sent together, they are counted one after another.
        let taken = tokio::try_join!(ask(member), ask(member), ask(member))?;
        assert_eq!(u8::from(taken.0) + u8::from(taken.1) + u8::from(taken.2), 2);
        assert!(ask(other).await?, "another member's count is their own");
        let ended = |leaving: Vec<Uuid>| {
            sqlx::query_scalar::<_, i64>("SELECT listing.photo_uploads_ended($1)").bind(leaving).fetch_one(&eraser)
        };
        assert_eq!(ended(vec![]).await?, 0, "the day's rows stay");
        sqlx::query("UPDATE listing.photo_upload SET asked_at = now() - interval '25 hours' WHERE member_id = $1")
            .bind(member)
            .execute(&admin)
            .await?;
        assert!(ask(member).await?, "yesterday's are not counted");
        assert_eq!(ended(vec![]).await?, 2, "yesterday's rows end");
        assert_eq!(ended(vec![other]).await?, 1, "a leaving member's end at once");
        Ok(())
    })
    .await
}
