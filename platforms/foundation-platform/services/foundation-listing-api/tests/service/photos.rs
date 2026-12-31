//! How many photos a member uploads in a day, which a listing names, and how one not everyone sees is seen.

use std::time::{Duration, Instant};

use aws_credential_types::Credentials;
use axum::http::{Method, StatusCode};
use chrono::Utc;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_listing_api::{
    erase::photos_of_no_listing,
    photo::{counted, mark, Photos},
};
use futures_util::future::join_all;
use serde_json::{json, Value};
use uuid::Uuid;
use wiremock::{
    matchers::{method, path},
    Mock, MockServer, ResponseTemplate,
};

use crate::stage::{land_but, As, Stage, ERASER, LISTING};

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
        for yesterday in [
            "UPDATE listing.photo_upload SET asked_at = now() - interval '25 hours' WHERE member_id = $1",
            "UPDATE listing.photo_upload SET photo = 'a photo' \
              WHERE upload_id = (SELECT upload_id FROM listing.photo_upload WHERE member_id = $1 LIMIT 1)",
        ] {
            sqlx::query(yesterday).bind(member).execute(&admin).await?;
        }
        assert!(ask(member).await?, "yesterday's are not counted");
        assert_eq!(ended(vec![]).await?, 1, "yesterday's that came to no photo ends");
        assert_eq!(ended(vec![other]).await?, 1, "a leaving member's end at once");
        assert_eq!(ended(vec![member]).await?, 2, "with those that became a photo");
        Ok(())
    })
    .await
}

fn photo(at: u32) -> String {
    format!("media/listing-photo/sha256/{at:064}.webp")
}

/// A listing's fields with these photos.
fn with(photos: &[u32]) -> Value {
    let keys: Vec<String> = photos.iter().map(|at| photo(*at)).collect();
    land_but(&json!({ "photos": keys }))
}

/// A listing names its writer's own uploads and what it had, whoever of its people put it there.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_names_its_writers_photos_and_those_it_had() -> TestResult {
    run_in_production_database("listing_photos", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (owner, partner, other) = (
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
        );
        let firm = stage.business(&[owner, partner]).await?;
        let elsewhere = stage.business(&[other]).await?;
        let refused = (422, "photo_not_ready");
        let listing = stage.shown(owner, firm, &with(&[1])).await?;

        let new = format!("/v1/listings?organization_id={elsewhere}");
        stage.puts_up(other, &with(&[2])).await?;
        let answer = stage
            .post(As::Member(other), &new, &with(&[2, 1, 3]))
            .await?;
        assert_eq!(answer.refused(), refused);
        assert_eq!(
            answer.body["detail"],
            "2, 3번째 사진을 쓸 수 없습니다. 지우고 다시 올려 주세요."
        );
        stage
            .post(As::Member(other), &new, &with(&[2]))
            .await?
            .ok()?;

        // A colleague adds their own, and may put back what an earlier version had.
        assert_eq!(
            stage
                .edit(partner, listing, &with(&[1, 4]))
                .await?
                .refused(),
            refused
        );
        assert_eq!(
            stage.edit(partner, listing, &with(&[2])).await?.refused(),
            refused
        );
        stage.puts_up(partner, &with(&[4])).await?;
        for photos in [&[1, 4][..], &[4], &[4, 1]] {
            stage.edit(partner, listing, &with(photos)).await?.ok()?;
        }

        // Only who asked for an upload confirms it; this service was given no photo store to confirm it with.
        let upload = Uuid::now_v7();
        assert!(counted(&stage.pool, owner, upload, 9).await?);
        let confirm = format!("/v1/listings/photos/{upload}");
        for (who, status) in [
            (partner, StatusCode::NOT_FOUND),
            (owner, StatusCode::SERVICE_UNAVAILABLE),
        ] {
            assert_eq!(
                stage
                    .post(As::Member(who), &confirm, &json!({}))
                    .await?
                    .status,
                status
            );
        }
        Ok(())
    })
    .await
}

/// Where the store is asked for `key`.
fn at(key: &str) -> String {
    format!("/photos/media/listing-photo/{key}")
}

/// The marker of a photo everyone sees.
fn marker(photo: u32) -> String {
    at(&format!("public/{photo:064}.webp"))
}

/// A photo store in which another task made the pass key first.
async fn keyed_store() -> MockServer {
    let store = MockServer::start().await;
    let key = ResponseTemplate::new(200).set_body_string("a1".repeat(32));
    for (verb, answer) in [("PUT", ResponseTemplate::new(412)), ("GET", key)] {
        Mock::given(method(verb))
            .and(path(at("pass-key")))
            .respond_with(answer)
            .expect(1)
            .mount(&store)
            .await;
    }
    store
}

fn photos_in(store: &MockServer) -> TestResult<Photos> {
    let keys = Credentials::new("synthetic", "synthetic", None, None, "test");
    Ok(Photos::new("photos", &store.uri(), keys)?)
}

/// Who sees a listing not everyone sees opens its photos' display sizes with passes, and staff who check it their files too.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_photo_not_everyone_sees_opens_to_a_pass() -> TestResult {
    run_in_production_database("listing_photo_passes", |admin| async move {
        let store = keyed_store().await;
        Mock::given(method("PUT"))
            .and(path(marker(3)))
            .respond_with(ResponseTemplate::new(200))
            .expect(1)
            .mount(&store)
            .await;
        let stage = Stage::storing(admin, Some(photos_in(&store)?)).await?;
        let (owner, buyer) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        stage.business(&[buyer]).await?;
        let mut quiet = with(&[1, 2]);
        quiet["visibility"] = json!("verified_business");
        let quiet = stage.shown(owner, firm, &quiet).await?;
        let open = stage.shown(owner, firm, &with(&[3])).await?;
        for (who, uri, at, named) in [
            (
                As::Member(buyer),
                format!("/v1/listings/{quiet}"),
                "/photos",
                &[1, 2][..],
            ),
            (
                As::Member(owner),
                format!("/v1/listings/{quiet}?view=mine"),
                "/photos",
                &[1, 2],
            ),
            (
                As::Member(owner),
                "/v1/listings?view=mine".to_owned(),
                "/items/0/photos",
                &[3],
            ),
            (
                As::Reviewer,
                format!("/v1/staff/cases/listing/{quiet}"),
                "/listing/photos",
                &[1, 2],
            ),
        ] {
            let answer = stage.get(who, &uri).await?.ok()?;
            let shown = answer.pointer(at).ok_or(uri)?;
            let items = shown["items"].as_array().ok_or("no items")?;
            assert_eq!(items.len(), named.len(), "{who:?}");
            for (item, number) in items.iter().zip(named) {
                let key = photo(*number);
                assert_eq!(item["key"], json!(key));
                let (ends, signature) = item["pass"]
                    .as_str()
                    .and_then(|pass| pass.split_once('.'))
                    .ok_or("no pass")?;
                assert!((590..=1200).contains(&(ends.parse::<i64>()? - Utc::now().timestamp())));
                assert_eq!(signature.len(), 64);
                let file = item["url"].as_str().map(|url| url.split('?').next());
                let staffs = Some(format!("{}/photos/{key}", store.uri()));
                let theirs = matches!(who, As::Reviewer).then_some(staffs.as_deref());
                assert_eq!(file, theirs, "{who:?}");
            }
        }
        let everyones = stage
            .get(As::Guest, &format!("/v1/listings/{open}"))
            .await?
            .ok()?;
        assert_eq!(everyones.get("photos"), None, "the edge serves it");
        Ok(())
    })
    .await
}

/// A listing is not held while the photo store is asked for its markers: it closes meanwhile, and its photo ends hidden.
/// What a failure left may still land, so its photos are marked anew when that turn is over. Who asked may go away.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_closes_while_its_photos_are_marked() -> TestResult {
    run_in_production_database("listing_photo_markers", |admin| async move {
        let store = keyed_store().await;
        let slow = ResponseTemplate::new(200).set_delay(Duration::from_secs(1));
        for (verb, at, answer, times) in [
            ("PUT", 1, ResponseTemplate::new(403), 1),
            ("PUT", 1, slow.clone(), u64::MAX),
            ("DELETE", 1, ResponseTemplate::new(204), u64::MAX),
            ("PUT", 2, slow, u64::MAX),
        ] {
            Mock::given(method(verb))
                .and(path(marker(at)))
                .respond_with(answer)
                .up_to_n_times(times)
                .mount(&store)
                .await;
        }
        let stage = Stage::storing(admin, Some(photos_in(&store)?)).await?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let listing = stage.draft(broker, office, &with(&[1])).await?;
        let marked = |listing: Uuid| {
            sqlx::query_scalar::<_, Option<i32>>(
                "SELECT photos_marked_version FROM listing.listing WHERE listing_id = $1",
            )
            .bind(listing)
            .fetch_one(&stage.admin)
        };
        let asked = |at: u32| {
            let store = &store;
            async move {
                let mut asked = store.received_requests().await.unwrap_or_default();
                asked.retain(|one| one.url.path() == marker(at));
                asked
            }
        };
        stage.step(broker, listing, "publish", None).await?.ok()?;
        assert_eq!(
            marked(listing).await?,
            Some(0),
            "the store refused the marker"
        );
        let (photos, close) = (photos_in(&store)?, json!({ "reason": "sold" }));
        mark(&photos, &stage.pool, listing).await?;
        assert_eq!(asked(1).await.len(), 1, "that turn is not over");
        sqlx::query("UPDATE listing.listing SET photos_marking_until = now()")
            .execute(&stage.admin)
            .await?;

        // One connection is left for both.
        let others = stage.all_but_one().await?;
        let (marks, closes) = tokio::join!(
            async { (mark(&photos, &stage.pool, listing).await, Instant::now()) },
            async {
                while asked(1).await.len() < 2 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                let closed = stage.step(broker, listing, "close", Some(&close)).await;
                (closed, Instant::now())
            }
        );
        marks.0?;
        closes.0?.ok()?;
        assert!(closes.1 < marks.1, "it waited for the photo store");
        assert_eq!(marked(listing).await?, None);
        let last = asked(1).await.pop().ok_or("the store was not asked")?;
        assert_eq!(last.method, Method::DELETE);
        drop(others);

        let left = stage.draft(broker, office, &with(&[2])).await?;
        tokio::select! {
            answer = stage.step(broker, left, "publish", None) => {
                return Err(format!("it answered before the photo store: {answer:?}").into());
            }
            () = async {
                while asked(2).await.is_empty() {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            } => {}
        }
        let ends = Instant::now() + Duration::from_secs(10);
        while marked(left).await? == Some(0) {
            assert!(Instant::now() < ends, "it stopped with who asked");
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    })
    .await
}

/// Ten listings of twenty photos are put out together while the photo store takes 300 ms for each marker, with one
/// connection left for them all: who reads another listing meanwhile waits for none of them.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_is_read_while_ten_others_wait_for_the_photo_store() -> TestResult {
    run_in_production_database("listing_photo_crowd", |admin| async move {
        let slow = Duration::from_millis(300);
        let store = keyed_store().await;
        Mock::given(method("PUT"))
            .respond_with(ResponseTemplate::new(200).set_delay(slow))
            .mount(&store)
            .await;
        let stage = Stage::storing(admin, Some(photos_in(&store)?)).await?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let another = stage.shown(broker, office, &with(&[])).await?;
        let photos = |listing: u32| Vec::from_iter(listing * 20 + 1..=listing * 20 + 20);
        let mut crowd = Vec::new();
        for listing in 0..10 {
            crowd.push(stage.draft(broker, office, &with(&photos(listing))).await?);
        }
        let others = stage.all_but_one().await?;
        let (published, longest) = tokio::join!(
            join_all(
                crowd
                    .iter()
                    .map(|listing| stage.step(broker, *listing, "publish", None))
            ),
            async {
                loop {
                    let asked = store.received_requests().await.unwrap_or_default();
                    let asked_for = |photo: u32| {
                        let marker = marker(photo);
                        asked.iter().any(|one| one.url.path() == marker)
                    };
                    if (0..10).all(|listing| photos(listing).into_iter().any(asked_for)) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                let mut longest = Duration::ZERO;
                for _ in 0..5 {
                    let began = Instant::now();
                    assert!(stage.sees(As::Guest, another).await?);
                    longest = longest.max(began.elapsed());
                }
                TestResult::Ok(longest)
            }
        );
        let longest = longest?;
        assert!(longest < slow, "it waited for the photo store: {longest:?}");
        for answer in published {
            answer?.ok()?;
        }
        drop(others);
        let marked: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM listing.listing WHERE photos_marked_version = published_version",
        )
        .fetch_one(&stage.admin)
        .await?;
        assert_eq!(marked, 11, "every one's photos are marked");
        Ok(())
    })
    .await
}

/// A photo in no listing leaves with who uploaded it, unless another uploaded the same file.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_photo_in_no_listing_leaves_with_who_uploaded_it() -> TestResult {
    run_in_production_database("listing_photos_left", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (leaver, stays) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[leaver]).await?;
        let listing = stage.shown(leaver, firm, &with(&[1, 2])).await?;
        stage.edit(leaver, listing, &with(&[1])).await?.ok()?;
        stage.puts_up(leaver, &with(&[3, 4])).await?;
        stage.puts_up(stays, &with(&[4, 5])).await?;
        assert!(
            counted(&stage.pool, leaver, Uuid::now_v7(), 9).await?,
            "one that came to no photo"
        );
        let eraser = login(&stage.admin, ERASER).await?;
        assert_eq!(
            photos_of_no_listing(&eraser, &[]).await?,
            Vec::<String>::new()
        );
        assert_eq!(
            photos_of_no_listing(&eraser, &[leaver]).await?,
            [photo(3)],
            "an earlier version's stays too"
        );
        assert_eq!(
            photos_of_no_listing(&eraser, &[leaver, stays]).await?,
            [photo(3), photo(4), photo(5)]
        );
        Ok(())
    })
    .await
}
