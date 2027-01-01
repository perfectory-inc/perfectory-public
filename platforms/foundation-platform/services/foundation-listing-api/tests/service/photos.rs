//! How many photos a member uploads in a day, which a listing names, and how one not everyone sees is seen.

use std::time::{Duration, Instant};

use aws_credential_types::Credentials;
use axum::http::{Method, StatusCode};
use chrono::Utc;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_listing_api::{
    erase::{photos_leaving, photos_left},
    photo::{counted, mark, Photos},
};
use futures_util::future::join_all;
use serde_json::{json, Value};
use sqlx::PgExecutor;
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
        assert_eq!(let_go(&eraser, &[]).await?, 0, "the day's rows stay");
        for yesterday in [
            "UPDATE listing.photo_upload SET asked_at = now() - interval '25 hours' WHERE member_id = $1",
            "UPDATE listing.photo_upload SET photo = 'a photo' \
              WHERE upload_id = (SELECT upload_id FROM listing.photo_upload WHERE member_id = $1 LIMIT 1)",
        ] {
            sqlx::query(yesterday).bind(member).execute(&admin).await?;
        }
        assert!(ask(member).await?, "yesterday's are not counted");
        assert_eq!(let_go(&eraser, &[]).await?, 1, "yesterday's that came to no photo ends");
        assert_eq!(let_go(&eraser, &[other]).await?, 1, "a leaving member's end at once");
        assert_eq!(let_go(&eraser, &[member]).await?, 2, "with those that became a photo");
        Ok(())
    })
    .await
}

/// How many uploads the erasure run lets go: of those who are `leaving`, and anyone's of 30 days ago.
async fn let_go(run: impl PgExecutor<'_>, leaving: &[Uuid]) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT listing.photo_uploads_let_go($1, 30)")
        .bind(leaving)
        .fetch_one(run)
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
                As::Member(buyer),
                "/v1/listings".to_owned(),
                "/items/1/photos",
                &[1],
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

/// A photo that no listing took leaves with who uploaded it, or in time: not one a version names, whichever, nor one
/// uploaded by another too. What a run that stopped halfway left is there for the next.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_photo_leaves_with_the_last_row_that_names_it() -> TestResult {
    run_in_production_database("listing_photos_left", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (leaver, stays) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[leaver]).await?;
        let listing = stage.shown(leaver, firm, &with(&[1, 2])).await?;
        stage.edit(leaver, listing, &with(&[1])).await?.ok()?;
        stage.puts_up(leaver, &with(&[3, 4])).await?;
        stage.puts_up(stays, &with(&[4, 5])).await?;
        let eraser = login(&stage.admin, ERASER).await?;
        assert_eq!(let_go(&eraser, &[]).await?, 0, "a listing may still take them");
        assert_eq!(let_go(&eraser, &[leaver]).await?, 4);
        for _ in 0..2 {
            assert_eq!(photos_leaving(&eraser).await?, [photo(3)]);
        }

        sqlx::query("UPDATE listing.photo_upload SET asked_at = now() - interval '31 days' WHERE photo = $1")
            .bind(photo(5))
            .execute(&stage.admin)
            .await?;
        assert_eq!(let_go(&eraser, &[]).await?, 1, "one left out of every listing for a month");
        assert_eq!(photos_leaving(&eraser).await?, [photo(3), photo(5)]);
        assert_eq!(photos_left(&eraser, &[photo(3), photo(5)]).await?, 2);
        assert_eq!(photos_leaving(&eraser).await?, Vec::<String>::new());
        assert_eq!(let_go(&eraser, &[stays]).await?, 1);
        assert_eq!(photos_leaving(&eraser).await?, [photo(4)]);
        Ok(())
    })
    .await
}

/// A listing is written with an upload, or the erasure run lets the upload go and lists its photo: never both, however
/// the two meet.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_takes_an_upload_or_the_erasure_run_does() -> TestResult {
    run_in_production_database("listing_photos_taken", |admin| async move {
        let stage = Stage::new(admin).await?;
        let eraser = login(&stage.admin, ERASER).await?;
        let owner = stage.member().await?;
        let firm = stage.business(&[owner]).await?;
        let new = format!("/v1/listings?organization_id={firm}");
        for number in 1..=20 {
            let fields = with(&[number]);
            stage.puts_up(owner, &fields).await?;
            let (made, listed) =
                tokio::join!(stage.post(As::Member(owner), &new, &fields), async {
                    tokio::time::sleep(Duration::from_millis(u64::from(number) * 3)).await;
                    let_go(&eraser, &[owner]).await?;
                    photos_leaving(&eraser).await
                });
            let (made, listed) = (made?, listed?.contains(&photo(number)));
            assert_eq!(made.status.is_success(), !listed, "{number}: {made:?}");
        }
        Ok(())
    })
    .await
}

/// `store` answers `verb` of `key` with `answer`, so many `times`.
async fn answers(store: &MockServer, verb: &str, key: &str, answer: ResponseTemplate, times: u64) {
    Mock::given(method(verb))
        .and(path(at(key)))
        .respond_with(answer)
        .up_to_n_times(times)
        .mount(store)
        .await;
}

/// `member` asks to upload photo `number` and puts its file in `store`: where they confirm it.
async fn uploads(
    stage: &Stage,
    store: &MockServer,
    member: Uuid,
    number: u32,
) -> TestResult<String> {
    let hash = format!("{number:064}");
    let new = json!({ "sha256": hash, "media_type": "image/webp", "size_bytes": 4 });
    let asked = stage
        .post(As::Member(member), "/v1/listings/photos", &new)
        .await?
        .ok()?;
    let upload = asked["upload_id"].as_str().ok_or("no upload_id")?;
    let file = ResponseTemplate::new(200)
        .insert_header("x-amz-meta-sha256", hash.as_str())
        .set_body_raw("file", "image/webp");
    answers(store, "HEAD", &format!("pending/{upload}"), file, u64::MAX).await;
    Ok(format!("/v1/listings/photos/{upload}"))
}

/// An upload says which photo it is before the photo is there: one whose copy fails is asked for again, or leaves with it.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_upload_names_its_photo_before_the_photo_is_there() -> TestResult {
    run_in_production_database("listing_photo_confirmed", |admin| async move {
        let store = MockServer::start().await;
        let stage = Stage::storing(admin, Some(photos_in(&store)?)).await?;
        let member = stage.member().await?;
        let (who, none) = (As::Member(member), json!({}));
        let confirm = uploads(&stage, &store, member, 1).await?;
        let file = format!("sha256/{:064}.webp", 1);
        for (verb, status, times) in [("HEAD", 404, u64::MAX), ("PUT", 403, 1), ("PUT", 200, 1)] {
            answers(&store, verb, &file, ResponseTemplate::new(status), times).await;
        }
        let refused = stage.post(who, &confirm, &none).await?;
        assert_eq!(refused.status, StatusCode::SERVICE_UNAVAILABLE);
        let named: Option<String> = sqlx::query_scalar("SELECT photo FROM listing.photo_upload")
            .fetch_one(&stage.admin)
            .await?;
        assert_eq!(named, Some(photo(1)));
        let made = stage.post(who, &confirm, &none).await?.ok()?;
        assert_eq!(made["key"], json!(photo(1)));
        Ok(())
    })
    .await
}

/// Once the erasure run has its list, no listing comes to name a photo on it: an upload of the same file waits until the
/// run has deleted it, and is then put there anew. One that another still has is confirmed at once.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_upload_waits_while_the_same_photo_is_deleted() -> TestResult {
    run_in_production_database("listing_photo_again", |admin| async move {
        let store = keyed_store().await;
        let stage = Stage::storing(admin, Some(photos_in(&store)?)).await?;
        let eraser = login(&stage.admin, ERASER).await?;
        let (leaver, stays) = (stage.member().await?, stage.member().await?);
        let member = stage.member().await?;
        let firm = stage.business(&[member]).await?;
        stage.puts_up(leaver, &with(&[1, 2])).await?;
        stage.puts_up(stays, &with(&[2])).await?;
        let_go(&eraser, &[leaver]).await?;
        let listed = photos_leaving(&eraser).await?;
        assert_eq!(listed, [photo(1)]);

        let (first, second) = (
            uploads(&stage, &store, member, 1).await?,
            uploads(&stage, &store, member, 2).await?,
        );
        let new = format!("/v1/listings?organization_id={firm}");
        let (who, none) = (As::Member(member), json!({}));
        let refused = stage.post(who, &first, &none).await?;
        assert_eq!(refused.refused(), (409, "photo_leaving"));
        let refused = stage.post(who, &new, &with(&[1])).await?;
        assert_eq!(refused.refused(), (422, "photo_not_ready"));
        let kept = format!("sha256/{:064}.webp", 2);
        answers(&store, "HEAD", &kept, ResponseTemplate::new(200), 1).await;
        stage.post(who, &second, &none).await?.ok()?;

        // The run deletes the file, and says so.
        assert_eq!(photos_left(&eraser, &listed).await?, 1);
        let gone = format!("sha256/{:064}.webp", 1);
        for (verb, status) in [("HEAD", 404), ("PUT", 200)] {
            answers(&store, verb, &gone, ResponseTemplate::new(status), 1).await;
        }
        stage.post(who, &first, &none).await?.ok()?;
        stage.post(who, &new, &with(&[1, 2])).await?.ok()?;
        assert_eq!(photos_leaving(&eraser).await?, Vec::<String>::new());
        Ok(())
    })
    .await
}
