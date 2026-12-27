//! Who sees which listings: one by one, in a list and on the map, each by the same rule.

use std::fmt::Write as _;

use axum::http::{header, StatusCode};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_listing_api::{
    photo::shown_photos,
    place::{ended, values, Places},
};
use serde_json::{json, Value};
use uuid::Uuid;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, ResponseTemplate,
};

use crate::stage::{land, land_but, As, Stage, ERASER, OTHER_PNU, PNU};

/// A listing and its photo are out while its office or business is open and someone acts for it, from the next read on
/// and with nothing written.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_is_seen_while_its_organization_is_open_and_someone_acts_for_it() -> TestResult {
    run_in_production_database("listing_hidden", |admin| async move {
        let stage = Stage::new(admin).await?;
        let eraser = login(&stage.admin, ERASER).await?;
        let (owner, broker, colleague) = (
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
        );
        let firm = stage.business(&[owner]).await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let shared = stage
            .office(&[(colleague, "representative"), (broker, "broker")])
            .await?;
        let photo = |at: usize| format!("media/listing-photo/sha256/{at:064}.webp");
        let mut ids = Vec::new();
        for (at, (by, of)) in [(owner, firm), (broker, office), (broker, shared)]
            .into_iter()
            .enumerate()
        {
            ids.push(
                stage
                    .shown(by, of, &land_but(&json!({ "photos": [photo(at)] })))
                    .await?,
            );
        }
        // The list, the one read and the photos answer alike.
        let shown = || async {
            let listed = stage.get(As::Guest, "/v1/listings").await?.listed();
            let photos = shown_photos(&mut *eraser.acquire().await?, None).await?;
            let mut shown = Vec::new();
            for (at, id) in ids.iter().enumerate() {
                let one = stage.sees(As::Guest, *id).await?;
                assert_eq!(
                    (one, photos.contains(&photo(at))),
                    (listed.contains(id), listed.contains(id)),
                    "{at}"
                );
                if one {
                    shown.push(at);
                }
            }
            TestResult::Ok(shown)
        };
        assert_eq!(shown().await?, [0, 1, 2]);
        let versions = "SELECT count(*) FROM listing.listing_version";
        let before: i64 = sqlx::query_scalar(versions).fetch_one(&stage.admin).await?;

        for standing in ["paused", "closed"] {
            stage.stands(firm, standing).await?;
            stage.stands(shared, standing).await?;
            assert_eq!(shown().await?, [1], "{standing}");
            let mine = stage
                .get(
                    As::Member(owner),
                    &format!("/v1/listings/{}?view=mine", ids[0]),
                )
                .await?
                .ok()?;
            assert_eq!(
                mine["state"]["hidden"],
                format!("organization_{standing}"),
                "its lister is told why"
            );
        }
        stage.stands(firm, "open").await?;
        stage.stands(shared, "open").await?;
        assert_eq!(shown().await?, [0, 1, 2]);

        stage.suspend(owner, true).await?;
        stage.suspend(broker, true).await?;
        assert_eq!(
            shown().await?,
            [2],
            "an office with someone else to act for it keeps its listings"
        );
        stage.suspend(owner, false).await?;
        stage.suspend(broker, false).await?;
        assert_eq!(shown().await?, [0, 1, 2]);
        stage.leaves(owner, Some(0)).await?;
        assert_eq!(shown().await?, [1, 2]);
        let after: i64 = sqlx::query_scalar(versions).fetch_one(&stage.admin).await?;
        assert_eq!(after, before);
        Ok(())
    })
    .await
}

/// An old listing no one said whose it is: read as its owner's or as anyone's, ended, and never put out anew.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_old_listing_of_no_organization_is_read_and_ended_and_not_put_out_anew() -> TestResult {
    run_in_production_database("listing_old", |admin| async move {
        let stage = Stage::new(admin).await?;
        let owner = stage.member().await?;
        let mut ids = Vec::new();
        for owner in [Some(owner), None] {
            let id = Uuid::now_v7();
            let mut body = land();
            // From before the question was asked.
            body.as_object_mut().ok_or("no object")?.retain(|name, _| name != "scope" && name != "category");
            for sql in [
                "INSERT INTO listing.listing_version (listing_id, version, publication, revision, owner_member_id, contract, \
                     body, published_at, updated_at, written_as, action) \
                 VALUES ($1, 1, 'published', 'none', $2, 'old', $3, now(), now(), 'system', 'import')",
                "INSERT INTO listing.listing (listing_id, version, publication, revision, published_version, owner_member_id, \
                     visibility, pnu, filterable, body, published_at, updated_at) \
                 VALUES ($1, 1, 'published', 'none', 1, $2, 'public', $3->'parcels'->0->>'pnu', '{}', $3, now(), now())",
            ] {
                sqlx::query(sql).bind(id).bind(owner).bind(&body).execute(&stage.admin).await?;
            }
            ids.push(id);
        }
        let (theirs, no_ones) = (ids[0], ids[1]);
        assert!(stage.sees(As::Guest, theirs).await? && stage.sees(As::Guest, no_ones).await?);
        assert_eq!(stage.edit(owner, no_ones, &land()).await?.status, StatusCode::NOT_FOUND);
        assert_eq!(stage.edit(owner, theirs, &land()).await?.refused(), (403, "organization_not_open"));
        stage.suspend(owner, true).await?;
        assert!(!stage.sees(As::Guest, theirs).await?);
        stage.suspend(owner, false).await?;
        stage.step(owner, theirs, "close", Some(&json!({ "reason": "sold" }))).await?.ok()?;
        assert!(!stage.sees(As::Guest, theirs).await?);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_for_businesses_is_seen_by_them_and_by_its_own_alone() -> TestResult {
    run_in_production_database("listing_visibility", |admin| async move {
        let stage = Stage::new(admin).await?;
        let mut members = Vec::new();
        for _ in 0..4 {
            members.push(stage.member().await?);
        }
        let [owner, buyer, rival, nobody] = members[..] else {
            return Err("four members".into());
        };
        let firm = stage.business(&[owner]).await?;
        stage.business(&[buyer]).await?;
        // A broker of another office: that alone is no verified business.
        stage.office(&[(rival, "representative")]).await?;
        let quiet = land_but(&json!({ "visibility": "verified_business" }));
        let hidden = land_but(&json!({ "visibility": "private" }));
        let (quiet, hidden) = (
            stage.shown(owner, firm, &quiet).await?,
            stage.shown(owner, firm, &hidden).await?,
        );
        for (who, sees) in [
            (As::Guest, [false, false]),
            (As::Member(rival), [false, false]),
            (As::Member(nobody), [false, false]),
            (As::Member(buyer), [true, false]),
            (As::Member(owner), [true, true]),
        ] {
            assert_eq!(
                [
                    stage.sees(who, quiet).await?,
                    stage.sees(who, hidden).await?
                ],
                sees,
                "{who:?}"
            );
            let listed = stage.get(who, "/v1/listings").await?.listed();
            assert_eq!(
                [listed.contains(&quiet), listed.contains(&hidden)],
                sees,
                "{who:?}"
            );
            // Who does not see it is told that there is one, and nothing more; of a private one, not even that.
            let told = stage.get(who, "/v1/listings/count").await?.body;
            let locked = i32::from(!sees[0]);
            let seen = sees.iter().filter(|sees| **sees).count();
            assert_eq!(
                told,
                json!({ "count": seen, "more": false, "locked_count": locked }),
                "{who:?}"
            );
        }
        // Said to be no one, a caller whose sign-in ended is told so.
        let expired = [(header::AUTHORIZATION, "Bearer not-a-token")];
        let answer = stage
            .send(
                As::Guest,
                axum::http::Method::GET,
                "/v1/listings",
                &expired,
                None,
            )
            .await?;
        assert_eq!(answer.status, StatusCode::UNAUTHORIZED);
        // The edge keeps what is anyone's, and nothing of one who said who they are.
        let anyones = stage.get(As::Guest, "/v1/listings").await?;
        assert!(anyones.headers.contains_key(header::ETAG));
        let theirs = stage.get(As::Member(buyer), "/v1/listings").await?;
        assert_eq!(theirs.headers[header::CACHE_CONTROL], "private, no-store");
        Ok(())
    })
    .await
}

/// A member's own listings and their organizations', whatever they wait for, the last changed first.
// One story: the same office's listings before and after one of its people leaves.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_lists_what_they_answer_for_and_what_their_organizations_have() -> TestResult {
    run_in_production_database("listing_mine", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (broker, colleague) = (stage.member().await?, stage.member().await?);
        let office = stage
            .office(&[(broker, "broker"), (colleague, "representative")])
            .await?;
        let first = stage.draft(broker, office, &land()).await?;
        let second = stage
            .shown(
                broker,
                office,
                &land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] })),
            )
            .await?;
        let theirs = stage.draft(colleague, office, &land()).await?;
        let listed = |who: Uuid, query: &str| {
            let (stage, uri) = (&stage, format!("/v1/listings?{query}"));
            async move { TestResult::Ok(stage.get(As::Member(who), &uri).await?.listed()) }
        };
        assert_eq!(listed(broker, "view=mine").await?, [second, first]);
        assert_eq!(
            listed(broker, "view=organization").await?,
            [theirs, second, first]
        );
        assert_eq!(
            listed(broker, "view=organization&pnu=9999910100100020000").await?,
            [second]
        );
        stage.edit(broker, first, &land()).await?.ok()?;
        assert_eq!(listed(broker, "view=mine").await?, [first, second]);
        assert_eq!(listed(broker, "").await?, [second]);
        assert_eq!(
            stage
                .get(As::Guest, "/v1/listings?view=mine")
                .await?
                .refused(),
            (403, "not_a_member")
        );

        let page = stage
            .get(As::Member(broker), "/v1/listings?view=mine&page_size=1")
            .await?;
        assert_eq!(page.listed(), [first]);
        let token = page.body["next_page_token"]
            .as_str()
            .ok_or("no next page")?;
        let next = stage
            .get(
                As::Member(broker),
                &format!("/v1/listings?view=mine&page_size=1&page_token={token}"),
            )
            .await?;
        assert_eq!(
            (next.listed(), &next.body["next_page_token"]),
            (vec![second], &Value::Null)
        );

        // The newest is the last put out, whenever its draft was made.
        stage.step(broker, first, "publish", None).await?.ok()?;
        assert_eq!(listed(broker, "").await?, [first, second]);
        assert_eq!(
            stage
                .get(As::Guest, &format!("/v1/listings?page_token={first}"))
                .await?
                .refused(),
            (400, "bad_page_token"),
            "a listing's id says nothing of where it is"
        );
        // A page goes on where the one before ended, though the listing there has gone.
        let page = stage.get(As::Guest, "/v1/listings?page_size=1").await?;
        assert_eq!(page.listed(), [first]);
        let token = page.body["next_page_token"]
            .as_str()
            .ok_or("no next page")?;
        stage
            .step(broker, first, "close", Some(&json!({ "reason": "sold" })))
            .await?
            .ok()?;
        assert_eq!(
            listed(broker, &format!("page_token={token}")).await?,
            [second]
        );

        let counts = format!("/v1/organizations/{office}/listing-counts");
        let counted = |who: Uuid| stage.get(As::Member(who), &counts);
        assert_eq!(
            counted(broker).await?.refused(),
            (403, "not_its_representative")
        );
        let mut each = [(broker, 1), (colleague, 1)];
        each.sort_unstable();
        assert_eq!(
            counted(colleague).await?.ok()?,
            json!(each.map(|(member, count)| json!({ "member_id": member, "count": count }))),
            "one that is over is no one's to answer for"
        );

        // What one who left answered for is the representative's from the next read on.
        stage.resigns(broker, office).await?;
        assert_eq!(
            counted(colleague).await?.ok()?,
            json!([{ "member_id": colleague, "count": 2 }])
        );
        let handed = stage
            .get(As::Member(colleague), "/v1/listings?view=mine")
            .await?;
        assert_eq!(handed.listed().len(), 3);
        assert!(handed.body["items"].as_array().is_some_and(|items| items
            .iter()
            .all(|item| item["state"]["owner_member_id"] == json!(colleague))));
        assert_eq!(listed(broker, "view=mine").await?, Vec::<Uuid>::new());
        assert_eq!(
            listed(broker, "view=organization").await?,
            Vec::<Uuid>::new()
        );
        Ok(())
    })
    .await
}

/// The land's own values and point are read from the public documents, and the list and the map find a listing by them.
// One story: the same two listings are found by every way there is.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_is_found_by_its_fields_and_its_lands_values_in_the_list_and_on_the_map(
) -> TestResult {
    run_in_production_database("listing_found", |admin| async move {
        let stage = Stage::new(admin).await?;
        for (pnu, place, lon, complex) in [
            (PNU, "p1", 127.1231, None),
            (OTHER_PNU, "p2", 127.1239, Some("99999-1")),
        ] {
            stage.placed(pnu, place).await;
            Mock::given(method("GET"))
                .and(path(format!("/v1/places/{place}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "place_id": place, "status": "current", "current_code": pnu, "document": "there",
                    "lon": lon, "lat": 36.123, "enclosing_complex_id": complex })))
                .mount(&stage.others)
                .await;
        }
        let dong = json!({ "found": [{ "asked": &PNU[..10], "region": { "name": "가동", "full_name": "가상시 가동" } }] });
        Mock::given(method("GET"))
            .and(path("/v1/regions:lookup"))
            .and(query_param("codes", &PNU[..10]))
            .respond_with(ResponseTemplate::new(200).set_body_json(dong))
            .mount(&stage.others)
            .await;
        // The second's land alone has an area.
        Mock::given(method("GET"))
            .and(path(format!("/v1/parcels/by-pnu/{OTHER_PNU}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "characteristics": { "land_category": "대", "area_m2": 500.0 },
                "zonings": [
                    { "zone_code": "UQA001", "zone_name": "도시지역", "inclusion_code": "1" },
                    { "zone_code": "UQA330", "zone_name": "준공업지역", "inclusion_code": "1" },
                    { "zone_code": "UQA320", "zone_name": "일반공업지역", "inclusion_code": "1" },
                    { "zone_code": "UQA100", "zone_name": "닿기만 한 곳", "inclusion_code": "2" }] })))
            .mount(&stage.others)
            .await;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let cheap = stage.shown(broker, office, &land_but(&json!({ "sale_price_krw": 100 }))).await?;
        let dear = stage.shown(broker, office, &land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }))).await?;
        let places = Places::new(&stage.others.uri(), Some(&stage.others.uri()))?;
        for listing in [cheap, dear] {
            values::read(&places, &stage.pool, listing).await?;
        }
        let find = |filter: Value| {
            let stage = &stage;
            async move {
                let uri = format!("/v1/listings?filter={}", in_a_query(&filter));
                TestResult::Ok(stage.get(As::Guest, &uri).await?.listed())
            }
        };
        let compare = |op: &str, property: &str, value: Value| json!({ "op": op, "args": [{ "property": property }, value] });
        assert_eq!(find(compare("<=", "sale_price_krw", json!(100))).await?, [cheap]);
        assert_eq!(find(compare(">=", "area_m2", json!(100))).await?, [dear], "one whose area is not known is not found by it");
        let there = json!({ "op": "in", "args": [{ "property": "enclosing_complex_id" }, ["99999-1", "99999-2"]] });
        assert_eq!(find(there).await?, [dear]);
        for (asked, counted) in [
            (String::new(), json!([{ "enclosing_complex_id": "99999-1", "count": 1 }])),
            (format!("?filter={}", in_a_query(&compare("<=", "sale_price_krw", json!(100)))), json!([])),
        ] {
            let counts = stage.get(As::Guest, &format!("/v1/listings/complex-counts{asked}")).await?;
            assert_eq!(counts.body, counted, "{asked}");
        }
        assert_eq!(find(compare("like", "admin_code", json!("99999%"))).await?, [dear, cheap]);
        let refused = stage.get(As::Guest, "/v1/listings?filter=%7B%7D").await?;
        assert_eq!(refused.refused(), (400, "bad_filter"));
        let at = stage.get(As::Guest, &format!("/v1/listings?pnu={PNU}")).await?;
        let said = &at.body["items"][0];
        assert_eq!((at.listed(), &said["point"]), (vec![cheap], &json!([127.1231, 36.123])));
        assert_eq!(said["address"], json!("가상시 가동 1"), "a parcel with no document has its address");

        // In every order; one that does not say what it goes by is last, and a page goes on where the one before ended.
        for (sort, order) in [
            ("newest", [dear, cheap]),
            ("price_asc", [cheap, dear]),
            ("price_desc", [dear, cheap]),
            ("area_desc", [dear, cheap]),
            ("unit_price_asc", [dear, cheap]),
        ] {
            let page = stage.get(As::Guest, &format!("/v1/listings?sort={sort}&page_size=1")).await?;
            assert_eq!(page.listed(), [order[0]], "{sort}");
            let after = page.body["next_page_token"].as_str().ok_or("no next page")?;
            let next = stage.get(As::Guest, &format!("/v1/listings?sort={sort}&page_size=1&page_token={after}")).await?;
            assert_eq!((next.listed(), &next.body["next_page_token"]), (vec![order[1]], &Value::Null), "{sort}");
        }
        let within = stage.get(As::Guest, "/v1/listings?bbox=127.1235,36,128,37").await?;
        assert_eq!(within.listed(), [dear]);
        let said = &within.body["items"][0];
        assert_eq!(said["organization_id"], json!(office), "whoever asks a broker knows whom");
        let price = said["listing"]["sale_price_krw"].as_f64().ok_or("no price")?;
        assert_eq!(
            (&said["address"], &said["area"], &said["unit_price"]),
            (
                &json!("가상시 가동 2"),
                &json!({ "land_m2": 500.0, "floor_m2": null, "main": "land" }),
                &json!({ "krw_per_m2": price / 500.0, "by": "land" }),
            )
        );
        assert_eq!(
            (&said["enclosing_complex_id"], &said["zone_name"], &said["building"]),
            (
                &json!("99999-1"),
                &json!("일반공업지역"),
                &json!({ "built_year": null, "name": null, "floor": null }),
            )
        );
        // A draft's land is read too: whoever writes it, and whoever reviews it, sees where it is.
        let draft = stage.draft(broker, office, &land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }))).await?;
        values::read(&places, &stage.pool, draft).await?;
        let mine = stage.get(As::Member(broker), &format!("/v1/listings/{draft}?view=mine")).await?;
        assert_eq!((&mine.body["address"], &mine.body["area"]["land_m2"]), (&json!("가상시 가동 2"), &json!(500.0)));
        // One moving to another land under review says no address: the one it stands at is not what the reviewer reads.
        let owner = stage.member().await?;
        let firm = stage.business(&[owner]).await?;
        let moving = stage.shown(owner, firm, &land()).await?;
        values::read(&places, &stage.pool, moving).await?;
        let case = format!("/v1/listings/{moving}?view=mine");
        let point = json!([127.1231, 36.123]);
        assert_eq!(stage.get(As::Member(owner), &case).await?.body["point"], point);
        let direct = stage.get(As::Guest, &format!("/v1/listings/{moving}")).await?.body;
        assert_eq!(direct.get("organization_id"), Some(&Value::Null), "nor is it told whose a direct one is");
        stage.edit(owner, moving, &land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }))).await?.ok()?;
        assert_eq!(stage.get(As::Member(owner), &case).await?.body["point"], Value::Null);
        stage.step(owner, moving, "withdraw", None).await?.ok()?;
        stage.step(owner, moving, "discard", None).await?.ok()?;
        assert_eq!(stage.get(As::Member(owner), &case).await?.body["point"], point);
        stage.step(owner, moving, "close", Some(&json!({ "reason": "sold" }))).await?.ok()?;
        for wrong in ["bbox=1,2,3", "view=mine&sort=newest"] {
            let answer = stage.get(As::Member(broker), &format!("/v1/listings?{wrong}")).await?;
            assert_eq!(answer.refused(), (400, "bad_filter"), "{wrong}");
        }

        // The count goes by the box and the filter; that of the locked ones by neither a filter nor where in its square of
        // 0.05 degrees the box is.
        let quiet = stage
            .shown(broker, office, &land_but(&json!({ "visibility": "verified_business", "sale_price_krw": 777 })))
            .await?;
        values::read(&places, &stage.pool, quiet).await?;
        let cheapest = format!("&filter={}", in_a_query(&compare("<=", "sale_price_krw", json!(100))));
        for (asked, count, locked) in [
            (String::new(), 2, 1),
            (cheapest.clone(), 1, 1),
            ("&bbox=127.1230,36.12,127.1232,36.13".to_owned(), 1, 1),
            (format!("&bbox=127.1238,36.12,127.12395,36.13{cheapest}"), 0, 1),
            ("&bbox=127.1230,36.1401,127.1231,36.1402".to_owned(), 0, 1),
            ("&bbox=127.1230,36.1501,127.1231,36.1502".to_owned(), 0, 0),
        ] {
            let told = stage.get(As::Guest, &format!("/v1/listings/count?{}", asked.trim_start_matches('&'))).await?;
            assert_eq!(told.body, json!({ "count": count, "more": false, "locked_count": locked }), "{asked}");
        }
        assert_eq!(stage.get(As::Guest, "/v1/listings/count?bbox=1,2,3").await?.refused(), (400, "bad_filter"));

        // Far out the two are one point that names neither; the filter leaves one, named.
        let named = |tile: &[u8], listing: Uuid| {
            let id = listing.to_string();
            tile.windows(id.len()).any(|bytes| bytes == id.as_bytes())
        };
        let far = stage.get(As::Guest, "/v1/listings/tiles/5/27/12").await?;
        assert_eq!((far.status, far.bytes.is_empty()), (StatusCode::OK, false));
        assert!(!named(&far.bytes, cheap) && !named(&far.bytes, dear));
        // A tile names its every column; what a listing is, `land`, is a value.
        let says = |tile: &[u8], value: &[u8]| tile.windows(value.len()).any(|bytes| bytes == value);
        assert!(!says(&far.bytes, b"land"), "it is no one listing's");
        // Close by, a parcel's point tells the price of the newest there.
        let near = stage.get(As::Guest, "/v1/listings/tiles/14/13977/6426").await?;
        assert!(says(&near.bytes, b"land") && says(&near.bytes, &100_f64.to_le_bytes()));
        // One for businesses is on the map of a business and of who listed it, its point and its price; on no one else's.
        let its_price = json!({ "op": "and", "args": [
            compare(">=", "sale_price_krw", json!(777)), compare("<=", "sale_price_krw", json!(777))] });
        let locked = 777_f64.to_le_bytes();
        for (who, sees) in [(As::Guest, false), (As::Member(owner), true), (As::Member(broker), true)] {
            let all = stage.get(who, "/v1/listings/tiles/14/13977/6426").await?;
            assert_eq!((all.status, says(&all.bytes, &locked)), (StatusCode::OK, sees), "{who:?}");
            for tile in ["14/13977/6426", "5/27/12"] {
                let alone = stage.get(who, &format!("/v1/listings/tiles/{tile}?filter={}", in_a_query(&its_price))).await?;
                assert_eq!((alone.status, named(&alone.bytes, quiet)), (StatusCode::OK, sees), "{who:?} {tile}");
                assert_eq!(alone.bytes.is_empty(), !sees, "{who:?} {tile}");
            }
        }
        // That offices share one with the platform's brokerage is told to no one who asks by it, nor by the map.
        assert!(!says(&near.bytes, b"co_brokerage"));
        let shared = in_a_query(&compare("=", "co_brokerage", json!(true)));
        let refused = stage.get(As::Guest, &format!("/v1/listings?filter={shared}")).await?;
        assert_eq!(refused.refused(), (400, "bad_filter"));
        let filter = in_a_query(&compare("<=", "sale_price_krw", json!(100)));
        let one = stage.get(As::Guest, &format!("/v1/listings/tiles/5/27/12?filter={filter}")).await?;
        assert!(named(&one.bytes, cheap) && !named(&one.bytes, dear));
        assert_eq!(stage.get(As::Guest, "/v1/listings/tiles/5/32/12").await?.refused(), (404, "no_such_tile"));
        stage.suspend(broker, true).await?;
        let none = stage.get(As::Guest, "/v1/listings/tiles/5/27/12").await?;
        assert_eq!((none.status, none.bytes.is_empty()), (StatusCode::OK, true), "the map shows no more than the list");
        Ok(())
    })
    .await
}

/// A price is told by the area it is for, and by neither when that was not said.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_price_is_told_by_the_area_it_is_for() -> TestResult {
    run_in_production_database("listing_priced", |admin| async move {
        for (filterable, scope, by) in [
            (
                json!({ "deal_type": "sale", "category": "land" }),
                json!("all"),
                Some("land"),
            ),
            (
                json!({ "deal_type": "lease", "category": "land" }),
                json!("all"),
                Some("land"),
            ),
            (
                json!({ "deal_type": "sale", "category": "factory" }),
                Value::Null,
                Some("land"),
            ),
            (
                json!({ "deal_type": "lease", "category": "factory" }),
                Value::Null,
                None,
            ),
            (
                json!({ "deal_type": "sale", "form": "whole_building" }),
                json!("all"),
                Some("land"),
            ),
            (
                json!({ "deal_type": "sale", "form": "whole_building" }),
                Value::Null,
                None,
            ),
            (
                json!({ "deal_type": "sale", "form": "whole_building" }),
                json!("building_only"),
                Some("floor"),
            ),
            (
                json!({ "deal_type": "sale", "form": "unit_or_part" }),
                json!("part"),
                Some("floor"),
            ),
            (
                json!({ "deal_type": "lease", "form": "whole_building" }),
                Value::Null,
                Some("floor"),
            ),
        ] {
            let told: Option<String> = sqlx::query_scalar("SELECT listing.priced_by($1, $2)::text")
                .bind(&filterable)
                .bind(json!({ "scope": scope }))
                .fetch_one(&admin)
                .await?;
            assert_eq!(told.as_deref(), by, "{filterable} {scope}");
        }
        Ok(())
    })
    .await
}

/// `filter` as a query's value.
fn in_a_query(filter: &Value) -> String {
    let text = filter.to_string();
    text.bytes().fold(String::new(), |mut said, byte| {
        // Writing to a `String` does not fail.
        let _ = write!(said, "%{byte:02X}");
        said
    })
}

/// The registry's answer of the parcel `place`, while the answer's guard is held.
async fn says(stage: &Stage, place: &str, answer: ResponseTemplate) -> wiremock::MockGuard {
    Mock::given(method("GET"))
        .and(path(format!("/v1/places/{place}")))
        .respond_with(answer)
        .mount_as_scoped(&stage.others)
        .await
}

/// The registry's answer of a parcel `place` that stands under `pnu`.
fn stands(place: &str, pnu: &str) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "place_id": place, "status": "current", "current_code": pnu, "document": "there" }))
}

/// Of one whose land was divided or merged away.
fn ended() -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({ "status": "historic" }))
}

/// The parcels [`PNU`], the place `p1`, and [`OTHER_PNU`], `p2`, each of 500 square metres by its document.
async fn two_parcels(stage: &Stage) -> TestResult<Places> {
    for (pnu, place) in [(PNU, "p1"), (OTHER_PNU, "p2")] {
        stage.placed(pnu, place).await;
        let document = json!({ "characteristics": { "area_m2": 500.0 } });
        Mock::given(method("GET"))
            .and(path(format!("/v1/parcels/by-pnu/{pnu}")))
            .respond_with(ResponseTemplate::new(200).set_body_json(document))
            .mount(&stage.others)
            .await;
    }
    Ok(Places::new(&stage.others.uri(), Some(&stage.others.uri()))?)
}

/// Which parcels of `listing` ended, and its land's area, as its lister `member` reads it.
async fn land_told(stage: &Stage, member: Uuid, listing: Uuid) -> TestResult<(Value, Value)> {
    let uri = format!("/v1/listings/{listing}?view=mine");
    let said = stage.get(As::Member(member), &uri).await?.ok()?;
    Ok((
        said["land_ended"]["pnus"].clone(),
        said["area"]["land_m2"].clone(),
    ))
}

/// Staff's list of the listings whose land ended.
const STAFF_ENDED: &str = "/v1/staff/listings?view=land_ended";

/// The two listings of [`STAFF_ENDED`], read a page each, by their ids.
async fn staff_see_ended(stage: &Stage) -> TestResult<Vec<Uuid>> {
    let first = stage
        .get(As::Reviewer, &format!("{STAFF_ENDED}&page_size=1"))
        .await?;
    let after = first.body["next_page_token"]
        .as_str()
        .ok_or("no next page")?;
    let uri = format!("{STAFF_ENDED}&page_token={after}");
    let second = stage.get(As::Reviewer, &uri).await?;
    let mut both = [first.listed(), second.listed()].concat();
    both.sort();
    Ok(both)
}

/// A listing whose land ended keeps what was known of it and is found by it still; it says so, to staff too, until its
/// lister names other land. A registry that does not answer ends nothing.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_whose_land_ended_says_so_and_is_found_as_before() -> TestResult {
    run_in_production_database("listing_land_ended", |admin| async move {
        let stage = Stage::new(admin).await?;
        let places = two_parcels(&stage).await?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let shown = stage.shown(broker, office, &land()).await?;
        let draft = stage
            .draft(
                broker,
                office,
                &land_but(&json!({ "visibility": "private" })),
            )
            .await?;
        let elsewhere = stage
            .shown(
                broker,
                office,
                &land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] })),
            )
            .await?;
        let over = stage.shown(broker, office, &land()).await?;
        stage
            .step(broker, over, "close", Some(&json!({ "reason": "sold" })))
            .await?
            .ok()?;
        let _there = says(&stage, "p2", stands("p2", OTHER_PNU)).await;
        let here = says(&stage, "p1", stands("p1", PNU)).await;
        for listing in [shown, draft, elsewhere] {
            values::read(&places, &stage.pool, listing).await?;
        }
        assert!(ended::mark(&places, &stage.pool).await?);
        let told = |listing| land_told(&stage, broker, listing);
        let (none, known) = (Value::Null, json!(500.0));
        assert_eq!(told(shown).await?, (none.clone(), known.clone()));

        drop(here);
        let silent = says(&stage, "p1", ResponseTemplate::new(503)).await;
        assert!(
            !ended::mark(&places, &stage.pool).await?,
            "asked again soon"
        );
        assert_eq!(told(shown).await?.0, none);
        drop(silent);
        let gone = says(&stage, "p1", ended()).await;
        assert!(ended::mark(&places, &stage.pool).await?);
        for listing in [shown, draft] {
            values::read(&places, &stage.pool, listing).await?;
            assert_eq!(told(listing).await?, (json!([PNU]), known.clone()));
        }
        assert_eq!(told(elsewhere).await?, (none.clone(), known.clone()));
        let large = in_a_query(&json!({ "op": ">=", "args": [{ "property": "area_m2" }, 100] }));
        let found = stage
            .get(As::Guest, &format!("/v1/listings?filter={large}"))
            .await?;
        assert_eq!(found.listed(), [elsewhere, shown]);
        assert_eq!(
            found.body["items"][1]["land_ended"]["pnus"],
            json!([PNU]),
            "whose values those are"
        );
        let mut marked = [shown, draft];
        marked.sort();
        assert_eq!(staff_see_ended(&stage).await?, marked, "none that is over");
        let as_member = stage.get(As::Member(broker), STAFF_ENDED).await?;
        assert_eq!(as_member.status, StatusCode::UNAUTHORIZED);

        // Silent again, it is marked still; another price moves nothing, other land does.
        drop(gone);
        let _silent = says(&stage, "p1", ResponseTemplate::new(503)).await;
        assert!(!ended::mark(&places, &stage.pool).await?);
        let cheaper = land_but(&json!({ "visibility": "private", "sale_price_krw": 100 }));
        stage.edit(broker, draft, &cheaper).await?.ok()?;
        assert_eq!(told(draft).await?, (json!([PNU]), known.clone()));
        let moved =
            land_but(&json!({ "visibility": "private", "parcels": [{ "pnu": OTHER_PNU }] }));
        stage.edit(broker, draft, &moved).await?.ok()?;
        assert_eq!(told(draft).await?.0, none);
        Ok(())
    })
    .await
}

/// Staff joined an ended land to what it became: the listing is of that one, and no longer of ended land.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_follows_the_land_staff_joined_its_own_to() -> TestResult {
    run_in_production_database("listing_land_joined", |admin| async move {
        let stage = Stage::new(admin).await?;
        let places = two_parcels(&stage).await?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let shown = stage.shown(broker, office, &land()).await?;
        let gone = says(&stage, "p1", ended()).await;
        assert!(ended::mark(&places, &stage.pool).await?);
        assert_eq!(land_told(&stage, broker, shown).await?.0, json!([PNU]));
        drop(gone);
        let joined = json!({ "status": "redirected", "redirect_to": "p2" });
        let _joined = says(
            &stage,
            "p1",
            ResponseTemplate::new(200).set_body_json(joined),
        )
        .await;
        let _there = says(&stage, "p2", stands("p2", OTHER_PNU)).await;
        values::read(&places, &stage.pool, shown).await?;
        assert!(ended::mark(&places, &stage.pool).await?);
        assert_eq!(
            land_told(&stage, broker, shown).await?,
            (Value::Null, json!(500.0))
        );
        let at = stage
            .get(As::Guest, &format!("/v1/listings?pnu={OTHER_PNU}"))
            .await?;
        assert_eq!(at.listed(), [shown]);
        Ok(())
    })
    .await
}

/// A registry that says at once that the land of very many listings ended is not believed.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn no_listing_is_marked_when_too_many_would_be_at_once() -> TestResult {
    run_in_production_database("listing_many_ended", |admin| async move {
        let stage = Stage::new(admin).await?;
        stage.placed(PNU, "p1").await;
        let _gone = says(&stage, "p1", ended()).await;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let places = Places::new(&stage.others.uri(), Some(&stage.others.uri()))?;
        let mut last = Uuid::nil();
        for _ in 0..6 {
            last = stage.draft(broker, office, &land()).await?;
        }
        let marked = || {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM listing.listing WHERE land_ended_at IS NOT NULL",
            )
            .fetch_one(&stage.admin)
        };
        ended::mark(&places, &stage.pool).await?;
        assert_eq!(marked().await?, 0);
        stage.step(broker, last, "discard", None).await?.ok()?;
        ended::mark(&places, &stage.pool).await?;
        assert_eq!(marked().await?, 5, "a few may");
        Ok(())
    })
    .await
}

/// What the brokerage's agent sends a member for their request opens to them alone, one by one and in no list, while it
/// is out and the request open; and the listings that may be sent are out by this service's own rule.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_hidden_listing_sent_to_a_member_opens_to_them_while_it_is_sent_and_out() -> TestResult {
    run_in_production_database("listing_sent", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (broker, colleague, owner, buyer, other) = (
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
        );
        let brokerage = stage.office(&[(broker, "representative"), (colleague, "broker")]).await?;
        let firm = stage.business(&[owner]).await?;
        let rival = stage.office(&[(other, "representative")]).await?;
        let seen_by = |visibility: &str| land_but(&json!({ "visibility": visibility }));
        let hidden = stage.shown(broker, brokerage, &seen_by("private")).await?;
        let quiet = stage.shown(owner, firm, &seen_by("verified_business")).await?;
        let secret = stage.shown(owner, firm, &seen_by("private")).await?;
        let rivals = stage.shown(other, rival, &seen_by("public")).await?;
        let draft = stage.draft(broker, brokerage, &land()).await?;
        let request = Uuid::now_v7();
        sqlx::raw_sql(&format!(
            "INSERT INTO member.consent_terms_draft (draft_id, revision, terms_id, kind, effective_from, body, written_by)
             VALUES ('{request}', 1, '{0}'::jsonb->>'terms_id', 'third_party', '2001-01-01', '{0}', 'synthetic-writer');
             INSERT INTO member.consent_terms_decision (draft_id, revision, decision, decided_by)
             VALUES ('{request}', 1, 'approved', 'synthetic-approver');
             INSERT INTO member.consent_terms (terms_id, kind, effective_from, body)
             VALUES ('{0}'::jsonb->>'terms_id', 'third_party', '2001-01-01', '{0}');
             INSERT INTO member.deal_notice (version, organization_id, recipient_id, fee_percent)
             VALUES (1, '{brokerage}', 'recipient-a', 0.5);
             INSERT INTO member.deal_request (request_id, member_id, version, purpose, conditions, status, notice_version, terms_id, idempotency_key)
             VALUES ('{request}', '{buyer}', 1, 'own_use', '{{}}', 'received', 1, 'third-party-1', '{request}');",
            json!({ "terms_id": "third-party-1", "kind": "third_party", "title": "합성 제3자 제공", "effective_from": "2001-01-01",
                "major": true, "body": "합성 전문", "refusal_right": "", "refusal_consequence": "", "recipients": [
                    { "recipient_id": "recipient-a", "name": "", "purpose": "", "items": ["연락처"], "retention": "" }] }),
        ))
        .execute(&stage.admin)
        .await?;
        let offered = || async {
            let ids: Vec<Uuid> = sqlx::query_scalar("SELECT listing_id FROM listing.offer ORDER BY listing_id")
                .fetch_all(&stage.admin)
                .await?;
            TestResult::Ok(ids)
        };
        let mut may_be_sent = [hidden, quiet];
        may_be_sent.sort_unstable();
        assert_eq!(offered().await?, may_be_sent, "no owner's private one, no rival's, no draft");

        assert!(!stage.sees(As::Member(buyer), hidden).await?);
        // Even one written as sent that may not be opens to nobody.
        for listing in [hidden, quiet, secret, rivals, draft] {
            sqlx::query("INSERT INTO member.deal_offer (request_id, listing_id, sent, sent_at) VALUES ($1, $2, true, now())")
                .bind(request)
                .bind(listing)
                .execute(&stage.admin)
                .await?;
        }
        for (who, sees) in [
            (As::Guest, [false, false, false, false]),
            (As::Member(other), [false, false, false, false]),
            (As::Member(buyer), [true, true, false, false]),
            (As::Member(colleague), [true, true, false, false]),
        ] {
            let mut now = Vec::new();
            for listing in [hidden, quiet, secret, draft] {
                now.push(stage.sees(who, listing).await?);
            }
            assert_eq!(now, sees, "{who:?}");
        }
        let listed = stage.get(As::Member(buyer), "/v1/listings").await?.listed();
        assert_eq!(listed, [rivals], "in no list");
        // The member service lets a member write about those they may open here, and about no other.
        for who in [broker, colleague, owner, buyer, other] {
            for listing in [hidden, quiet, secret, rivals, draft] {
                let contactable: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT FROM listing.contactable WHERE member_id = $1 AND listing_id = $2)",
                )
                .bind(who)
                .bind(listing)
                .fetch_one(&stage.admin)
                .await?;
                assert_eq!(contactable, stage.sees(As::Member(who), listing).await?, "{who} {listing}");
            }
        }

        // Whose organization paused is out for nobody.
        stage.stands(firm, "paused").await?;
        assert!(!stage.sees(As::Member(buyer), quiet).await?);
        assert_eq!(offered().await?, [hidden]);
        stage.stands(firm, "open").await?;
        for closes in [
            "UPDATE member.deal_offer SET sent = false",
            "UPDATE member.deal_offer SET sent = true",
            "UPDATE member.deal_request SET status = 'ended', end_reason = 'withdrawn', ended_at = now()",
        ] {
            sqlx::query(closes).execute(&stage.admin).await?;
            let open = closes.ends_with("true");
            assert_eq!(stage.sees(As::Member(buyer), hidden).await?, open, "{closes}");
        }
        Ok(())
    })
    .await
}
