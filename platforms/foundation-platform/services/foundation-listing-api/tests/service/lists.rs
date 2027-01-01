//! Who sees which listings: one by one, in a list and on the map, each by the same rule.

use std::{fmt::Write as _, time::Duration};

use axum::http::{header, StatusCode};
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_listing_api::{
    photo::shown_photos,
    place::{values, Places},
};
use serde_json::{json, Value};
use uuid::Uuid;
use wiremock::{
    matchers::{method, path, query_param},
    Mock, MockServer, ResponseTemplate,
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
        apart(&stage).await?;
        // The list, the one read, the photos, the map and the complexes answer alike.
        let shown = || async {
            let listed = stage.get(As::Guest, "/v1/listings").await?.listed();
            let photos = shown_photos(&mut *eraser.acquire().await?, None).await?;
            let map = stage
                .get(As::Guest, "/v1/listings/tiles/14/13977/6426")
                .await?;
            let complexes = stage
                .get(As::Guest, "/v1/listings/complex-counts")
                .await?
                .body
                .to_string();
            let mut shown = Vec::new();
            for (at, id) in ids.iter().enumerate() {
                let one = stage.sees(As::Guest, *id).await?;
                let said = id.to_string();
                assert_eq!(
                    [
                        one,
                        photos.contains(&photo(at)),
                        holds(&map.bytes, &said),
                        complexes.contains(&said)
                    ],
                    [listed.contains(id); 4],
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

/// Puts each listing on a land and in a complex of its own: the map's point and the complex's count are of it alone.
async fn apart(stage: &Stage) -> TestResult {
    sqlx::query(
        "UPDATE listing.listing SET now_at = ARRAY[listing_id::text], enclosing_complex_id = listing_id::text, \
             point = public.ST_SetSRID(public.ST_MakePoint(127.1231, 36.123), 4326)",
    )
    .execute(&stage.admin)
    .await?;
    Ok(())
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
        let photo = format!("media/listing-photo/sha256/{:064}.webp", 1);
        let quiet = land_but(&json!({ "visibility": "verified_business", "photos": [photo] }));
        let hidden = land_but(&json!({ "visibility": "private" }));
        let (quiet, hidden) = (
            stage.shown(owner, firm, &quiet).await?,
            stage.shown(owner, firm, &hidden).await?,
        );
        let open = shown_photos(&mut *stage.admin.acquire().await?, None).await?;
        assert!(
            !open.contains(&photo),
            "its photo is open to no one at the edge"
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
        stage.placed(OTHER_PNU, "p2").await;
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
        let in_complex = "9999910100100030000";
        for (pnu, place, lon, complex) in [
            (PNU, "p1", 127.1231, None),
            (OTHER_PNU, "p2", 127.1239, Some("99999-1")),
            (in_complex, "p3", 127.1231, Some("99999-1")),
        ] {
            stage.placed(pnu, place).await;
            Mock::given(method("GET"))
                .and(path(format!("/v1/places/{place}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                    "place_id": place, "status": "current", "current_code": pnu,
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
        assert_eq!(at.body["count"], Value::Null, "that there is a locked one at a parcel is told to no one");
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
            assert_eq!((page.listed(), &page.body["count"]["count"]), (vec![order[0]], &json!(2)), "{sort}");
            let after = page.body["next_page_token"].as_str().ok_or("no next page")?;
            let next = stage.get(As::Guest, &format!("/v1/listings?sort={sort}&page_size=1&page_token={after}")).await?;
            assert_eq!((next.listed(), &next.body["next_page_token"]), (vec![order[1]], &Value::Null), "{sort}");
            assert_eq!(next.body["count"], Value::Null, "{sort}");
        }
        let within = stage.get(As::Guest, "/v1/listings?bbox=127.1235,36,128,37").await?;
        assert_eq!(within.listed(), [dear]);
        let said = &within.body["items"][0];
        let whole = stage.get(As::Guest, &format!("/v1/listings/{dear}")).await?.body;
        for (name, value) in said.as_object().ok_or("no row")? {
            assert_eq!(value, &whole[name], "a row says what the listing's own answer does: {name}");
        }
        assert_eq!(whole["organization_id"], json!(office), "whoever asks a broker knows whom");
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
        let quiet =
            json!({ "visibility": "verified_business", "sale_price_krw": 777, "parcels": [{ "pnu": in_complex }] });
        let quiet = stage.shown(broker, office, &land_but(&quiet)).await?;
        values::read(&places, &stage.pool, quiet).await?;
        for (who, count) in [(As::Guest, 1), (As::Member(broker), 2)] {
            let counts = stage.get(who, "/v1/listings/complex-counts").await?;
            assert_eq!(counts.body, json!([{ "enclosing_complex_id": "99999-1", "count": count }]), "{who:?}");
        }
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
            let first = stage.get(As::Guest, &format!("/v1/listings?{}", asked.trim_start_matches('&'))).await?;
            assert_eq!(first.body["count"], told.body, "{asked}");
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
pub fn in_a_query(filter: &Value) -> String {
    let text = filter.to_string();
    text.bytes().fold(String::new(), |mut said, byte| {
        // Writing to a `String` does not fail.
        let _ = write!(said, "%{byte:02X}");
        said
    })
}

/// A listing is where it was with what was known of its land, when the registry does not answer and when it has no land
/// standing today for the place nor on its spot.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn what_was_known_of_the_land_stays_when_the_registry_tells_none() -> TestResult {
    run_in_production_database("listing_land_untold", |admin| async move {
        let stage = Stage::new(admin).await?;
        let others = &stage.others;
        stage.placed(PNU, "p1").await;
        Mock::given(method("GET"))
            .and(path(format!("/v1/parcels/by-pnu/{PNU}")))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(json!({
                    "characteristics": { "area_m2": 500.0 },
                    "zonings": [{ "zone_code": "UQA320", "zone_name": "일반공업지역", "inclusion_code": "1" }] })),
            )
            .mount(others)
            .await;
        let places = Places::new(&others.uri(), Some(&others.uri()))?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let shown = stage.shown(broker, office, &land()).await?;
        // By an area and a region.
        let known = in_a_query(&json!({ "op": "and", "args": [
            { "op": ">=", "args": [{ "property": "area_m2" }, 100] },
            { "op": "like", "args": [{ "property": "admin_code" }, "99999%"] }] }));
        let stands = json!({ "status": "current", "current_code": PNU, "now_at": "p1",
            "lon": 127.1231, "lat": 36.123 });
        for (answer, read) in [
            (ResponseTemplate::new(200).set_body_json(stands), true),
            (ResponseTemplate::new(503), false),
            (
                ResponseTemplate::new(200).set_body_json(json!({ "status": "historic" })),
                true,
            ),
            (ResponseTemplate::new(404), true),
        ] {
            let _said = says(&stage, "p1", answer).await;
            let done = values::read(&places, &stage.pool, shown).await;
            assert_eq!(done.is_ok(), read);
            let found = stage
                .get(As::Guest, &format!("/v1/listings?filter={known}"))
                .await?;
            assert_eq!(found.listed(), [shown]);
            let there = stage
                .get(As::Guest, &format!("/v1/listings?pnu={PNU}"))
                .await?;
            if read {
                assert_eq!(there.listed(), [shown]);
            } else {
                assert_eq!(there.refused(), (503, "land_untold"), "none is not said");
            }
            let map = stage
                .get(As::Guest, "/v1/listings/tiles/14/13977/6426")
                .await?;
            assert!(holds(&map.bytes, &shown.to_string()));
            let opened = stage
                .get(As::Guest, &format!("/v1/listings/{shown}"))
                .await?;
            assert_eq!(
                (&opened.body["area"]["land_m2"], &opened.body["zone_name"]),
                (&json!(500.0), &json!("일반공업지역"))
            );
        }
        Ok(())
    })
    .await
}

/// Whether the map tile `tile` tells `value`.
fn holds(tile: &[u8], value: &str) -> bool {
    tile.windows(value.len())
        .any(|bytes| bytes == value.as_bytes())
}

/// A listing is found by every number its land has or had, at each of its parcels. Once the land is divided or merged it
/// is at the parcel standing on its spot, one point with the others there, and says the number it was written with still.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_is_found_by_every_number_of_its_land_and_where_that_is_now() -> TestResult {
    run_in_production_database("listing_now_at", |admin| async move {
        let stage = Stage::new(admin).await?;
        let number = |at: u32| format!("999991010010{at:03}0000");
        // 7 is what 8 was called before; no place has 9.
        let place = |at: u32| format!("p{}", if at == 7 { 8 } else { at });
        for at in 1..=8 {
            stage.placed(&number(at), &place(at)).await;
        }
        let stands = |at: u32| {
            json!({ "status": "current", "current_code": number(at), "now_at": place(at),
                "lon": 127.123 + f64::from(at) / 10_000.0, "lat": 36.123 })
        };
        let ended = |there: u32| json!({ "status": "historic", "now_at": place(there) });
        let places = Places::new(&stage.others.uri(), Some(&stage.others.uri()))?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let mut listed = Vec::new();
        // Then 1 and 2 are merged into 3, and 4 is divided into 5, which its spot is in, and 6.
        for (priority, registry, offered) in [
            (
                2,
                Vec::from([1, 2, 4, 8].map(|at| (at, stands(at)))),
                vec![vec![1], vec![2], vec![4], vec![7, 2]],
            ),
            (
                1,
                vec![
                    (1, ended(3)),
                    (2, ended(3)),
                    (3, stands(3)),
                    (4, ended(5)),
                    (5, stands(5)),
                    (6, stands(6)),
                    (8, stands(8)),
                ],
                vec![vec![3]],
            ),
        ] {
            for (at, answer) in registry {
                Mock::given(method("GET"))
                    .and(path(format!("/v1/places/{}", place(at))))
                    .respond_with(ResponseTemplate::new(200).set_body_json(answer))
                    .with_priority(priority)
                    .mount(&stage.others)
                    .await;
            }
            for parcels in offered {
                let parcels: Value = parcels
                    .into_iter()
                    .map(|at| json!({ "pnu": number(at) }))
                    .collect();
                let fields = land_but(&json!({ "parcels": parcels }));
                listed.push(stage.shown(broker, office, &fields).await?);
            }
            // Before its land is read again too, by the number it was written with.
            let first = stage
                .get(As::Guest, &format!("/v1/listings?pnu={}", number(1)))
                .await?;
            assert!(first.listed().contains(&listed[0]));
            for listing in &listed {
                values::read(&places, &stage.pool, *listing).await?;
            }
        }
        let [one, two, four, both, three] = listed[..] else {
            return Err("not every listing is out".into());
        };
        for (at, found) in [
            (1, vec![three, both, two, one]),
            (2, vec![three, both, two, one]),
            (3, vec![three, both, two, one]),
            (4, vec![four]),
            (5, vec![four]),
            (6, vec![]),
            (7, vec![both]),
            (8, vec![both]),
            (9, vec![]),
        ] {
            let there = stage
                .get(As::Guest, &format!("/v1/listings?pnu={}", number(at)))
                .await?;
            assert_eq!(there.listed(), found, "{at}");
        }
        let map = stage
            .get(As::Guest, "/v1/listings/tiles/14/13977/6426")
            .await?;
        let told: Vec<u32> = (1..=8)
            .filter(|at| holds(&map.bytes, &number(*at)))
            .collect();
        assert_eq!(told, [3, 5, 8], "a point is of the land there now");
        let alone: Vec<bool> = listed
            .iter()
            .map(|one| holds(&map.bytes, &one.to_string()))
            .collect();
        assert_eq!(alone, [false, false, true, true, false]);
        let opened = stage.get(As::Guest, &format!("/v1/listings/{one}")).await?;
        assert_eq!(
            opened.body["listing"]["parcels"][0]["pnu"],
            json!(number(1))
        );
        Ok(())
    })
    .await
}

/// Once every door answers from another edition of the parcels a listing is read in it, and while one still answers from
/// the edition before, nothing is written.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_is_read_again_in_the_edition_that_came_out_and_in_one_alone() -> TestResult {
    run_in_production_database("listing_edition", |admin| async move {
        let stage = Stage::new(admin).await?;
        let merged = "9999910100100030000";
        for (pnu, place) in [(PNU, "p1"), (OTHER_PNU, "p2"), (merged, "p3")] {
            stage.placed(pnu, place).await;
        }
        let places = Places::new(&stage.others.uri(), Some(&stage.others.uri()))?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let both = json!({ "parcels": [{ "pnu": PNU }, { "pnu": OTHER_PNU }] });
        let shown = stage.shown(broker, office, &land_but(&both)).await?;
        let stands = |pnu: &str, place: &str| {
            json!({ "status": "current", "current_code": pnu, "now_at": place })
        };
        // In the second edition the first parcel is merged into another; the documents come to it last.
        for (priority, edition, documents, read_in) in
            [(3, "1", "1", "1"), (2, "2", "1", "1"), (1, "2", "2", "2")]
        {
            let first = if edition == "1" {
                stands(PNU, "p1")
            } else {
                json!({ "status": "historic", "now_at": "p3" })
            };
            for (at, named, body) in [
                ("/v1/parcels/edition", edition, json!({ "edition": edition })),
                ("/v1/places/p1", edition, first),
                ("/v1/places/p2", edition, stands(OTHER_PNU, "p2")),
                ("/v1/places/p3", edition, stands(merged, "p3")),
                (&format!("/v1/parcels/by-pnu/{OTHER_PNU}"), documents, json!({})),
            ] {
                let answer = ResponseTemplate::new(200)
                    .insert_header("Foundation-Parcel-Edition", named)
                    .set_body_json(body);
                Mock::given(method("GET"))
                    .and(path(at))
                    .respond_with(answer)
                    .with_priority(priority)
                    .mount(&stage.others)
                    .await;
            }
            // The reading before this one failed, or is over.
            sqlx::query("UPDATE listing.listing SET place_taken_at = NULL")
                .execute(&stage.admin)
                .await?;
            values::read_again(&places, &stage.pool).await;
            let read: Option<String> = sqlx::query_scalar(
                "SELECT place_edition FROM listing.listing WHERE listing_id = $1",
            )
            .bind(shown)
            .fetch_one(&stage.admin)
            .await?;
            assert_eq!(read.as_deref(), Some(read_in));
            let there = stage
                .get(As::Guest, &format!("/v1/listings?pnu={merged}"))
                .await?;
            assert_eq!(there.listed().len(), usize::from(read_in == "2"));
        }
        Ok(())
    })
    .await
}

/// Two servers that read what is due at once read each listing's land once, and one a server took is its alone for a while.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn of_two_servers_one_reads_a_listings_land() -> TestResult {
    run_in_production_database("listing_land_taken", |admin| async move {
        let stage = Stage::new(admin).await?;
        let doors = MockServer::start().await;
        let edition = json!({ "edition": "2" });
        let mut answers = vec![("/v1/parcels/edition".to_owned(), edition)];
        for (pnu, place) in [(PNU, "p1"), (OTHER_PNU, "p2")] {
            stage.placed(pnu, place).await;
            let stands = json!({ "status": "current", "current_code": pnu });
            // Read as they are written too, and these tell that apart from what is asked below.
            Mock::given(method("GET"))
                .and(path(format!("/v1/places/{place}")))
                .respond_with(ResponseTemplate::new(200).set_body_json(&stands))
                .mount(&stage.others)
                .await;
            answers.push((format!("/v1/places/{place}"), stands));
            answers.push((format!("/v1/parcels/by-pnu/{pnu}"), json!({})));
        }
        for (at, body) in answers {
            let answer = ResponseTemplate::new(200)
                .insert_header("Foundation-Parcel-Edition", "2")
                .set_body_json(body)
                .set_delay(Duration::from_millis(100));
            Mock::given(method("GET"))
                .and(path(at))
                .respond_with(answer)
                .mount(&doors)
                .await;
        }
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        for pnu in [PNU, OTHER_PNU] {
            let there = json!({ "parcels": [{ "pnu": pnu }] });
            stage.shown(broker, office, &land_but(&there)).await?;
        }
        let read_in = |edition: Option<&'static str>| {
            sqlx::query_scalar::<_, i64>(
                "SELECT count(*) FROM listing.listing \
                 WHERE place_read_at IS NOT NULL AND place_edition IS NOT DISTINCT FROM $1",
            )
            .bind(edition)
            .fetch_one(&stage.admin)
        };
        let written = async {
            while read_in(None).await? < 2 {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            sqlx::Result::<()>::Ok(())
        };
        tokio::time::timeout(Duration::from_secs(10), written).await??;

        let servers = [(); 2].map(|()| Places::new(&doors.uri(), Some(&doors.uri())));
        let [one, other] = servers;
        let (one, other) = (one?, other?);
        tokio::join!(
            values::read_again(&one, &stage.pool),
            values::read_again(&other, &stage.pool)
        );
        assert_eq!(read_in(Some("2")).await?, 2);
        let asked = doors.received_requests().await.ok_or("no requests kept")?;
        for pnu in [PNU, OTHER_PNU] {
            let at = format!("/v1/parcels/by-pnu/{pnu}");
            let times = asked.iter().filter(|asked| asked.url.path() == at).count();
            assert_eq!(times, 1, "{at}");
        }

        for (ago, read) in [("1 minute", 0), ("3 minutes", 2)] {
            sqlx::query(
                "UPDATE listing.listing SET place_edition = '1', place_taken_at = now() - $1::text::interval",
            )
            .bind(ago)
            .execute(&stage.admin)
            .await?;
            values::read_again(&one, &stage.pool).await;
            assert_eq!(read_in(Some("2")).await?, read, "taken {ago} ago");
        }
        Ok(())
    })
    .await
}

/// What the registry says of the place `place`, while the guard is held.
async fn says(stage: &Stage, place: &str, answer: ResponseTemplate) -> wiremock::MockGuard {
    Mock::given(method("GET"))
        .and(path(format!("/v1/places/{place}")))
        .respond_with(answer)
        .mount_as_scoped(&stage.others)
        .await
}

/// Land that ended keeps its values when its lister changes what of it is offered, or names it by its other number; other
/// land has its own, and none until they are read.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_edit_keeps_what_was_known_of_the_same_parcels_alone() -> TestResult {
    run_in_production_database("listing_land_edited", |admin| async move {
        let stage = Stage::new(admin).await?;
        for (pnu, place, area, zone) in [
            (PNU, "p1", 500.0, "UQA110"),
            (OTHER_PNU, "p2", 300.0, "UQA220"),
        ] {
            stage.placed(pnu, place).await;
            for (at, document) in [
                (
                    format!("/v1/parcels/by-pnu/{pnu}"),
                    json!({ "characteristics": { "area_m2": area },
                        "zonings": [{ "zone_code": zone, "inclusion_code": "1" }] }),
                ),
                (
                    format!("/v1/places/{place}/building-sites"),
                    json!({ "sites": [] }),
                ),
            ] {
                Mock::given(method("GET"))
                    .and(path(at))
                    .respond_with(ResponseTemplate::new(200).set_body_json(document))
                    .mount(&stage.others)
                    .await;
            }
        }
        let places = Places::new(&stage.others.uri(), Some(&stage.others.uri()))?;
        let stands = |pnu: &str| {
            ResponseTemplate::new(200)
                .set_body_json(json!({ "status": "current", "current_code": pnu }))
        };
        let factory = |pnu: &str, scope: &str, space: Value| {
            let mut space = space;
            space["pnu"] = json!(pnu);
            land_but(&json!({ "category": "factory", "scope": scope,
                "parcels": [{ "pnu": pnu }], "spaces": [space] }))
        };
        let known = |listing: Uuid| {
            sqlx::query_as::<_, (Option<f64>, Option<Vec<String>>)>(
                "SELECT area_m2, zone_codes FROM listing.listing WHERE listing_id = $1",
            )
            .bind(listing)
            .fetch_one(&stage.admin)
        };
        let of = |area: Option<f64>, zone: &str| (area, Some(vec![zone.to_owned()]));

        let here = says(&stage, "p1", stands(PNU)).await;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let whole = factory(PNU, "all", json!({ "building_register_key": "9" }));
        let listing = stage.draft(broker, office, &whole).await?;
        values::read(&places, &stage.pool, listing).await?;
        assert_eq!(known(listing).await?, of(Some(500.0), "UQA110"));

        drop(here);
        let ended = ResponseTemplate::new(200).set_body_json(json!({ "status": "historic" }));
        let _ended = says(&stage, "p1", ended).await;
        let renumbered = "9999910100100030000";
        stage.placed(renumbered, "p1").await;
        let floor = json!({ "building_register_key": "8",
            "floors": [{ "floor_kind": "above_ground", "floor_number": 2 }] });
        for (fields, area) in [
            (
                factory(PNU, "all", json!({ "building_register_key": "8" })),
                Some(500.0),
            ),
            (
                factory(renumbered, "all", json!({ "building_register_key": "8" })),
                Some(500.0),
            ),
            // A part of a building offers no land, so its listing has no land's area.
            (factory(PNU, "part", floor), None),
        ] {
            stage.edit(broker, listing, &fields).await?.ok()?;
            values::read(&places, &stage.pool, listing).await?;
            assert_eq!(known(listing).await?, of(area, "UQA110"));
        }

        let silent = says(&stage, "p2", ResponseTemplate::new(503)).await;
        let moved = factory(OTHER_PNU, "all", json!({ "building_register_key": "7" }));
        stage.edit(broker, listing, &moved).await?.ok()?;
        assert!(values::read(&places, &stage.pool, listing).await.is_err());
        assert_eq!(known(listing).await?, (None, None));
        drop(silent);
        let _there = says(&stage, "p2", stands(OTHER_PNU)).await;
        values::read(&places, &stage.pool, listing).await?;
        assert_eq!(known(listing).await?, of(Some(300.0), "UQA220"));
        Ok(())
    })
    .await
}

/// A listing's floor is what the register says of the buildings it offers: an annex is in its main building's, and the
/// whole site's total is of a listing that offers all of it, with no lot left out.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listings_floor_counts_an_annex_once_and_is_the_sites_when_it_offers_it_all() -> TestResult
{
    run_in_production_database("listing_floor", |admin| async move {
        let stage = Stage::new(admin).await?;
        stage.placed(PNU, "p1").await;
        for (at, document) in [
            (
                "/v1/places/p1".to_owned(),
                json!({ "status": "current", "current_code": PNU }),
            ),
            (
                "/v1/places/p1/building-sites".to_owned(),
                json!({ "sites": [{ "lots": [
                    { "pnu": PNU, "place_id": "p1", "state": "live" },
                    { "pnu": OTHER_PNU, "place_id": "p2", "state": "live" }] }] }),
            ),
            (
                format!("/v1/buildings/by-pnu/{PNU}"),
                json!({ "site": { "floor_area_m2": 1250.0 }, "buildings": [
                    { "register_pk": "9", "floor_area_m2": 1000.0 },
                    { "register_pk": "8", "floor_area_m2": 200.0 },
                    { "register_pk": "7", "floor_area_m2": 150.0, "is_annex": true }] }),
            ),
        ] {
            Mock::given(method("GET"))
                .and(path(at))
                .respond_with(ResponseTemplate::new(200).set_body_json(document))
                .mount(&stage.others)
                .await;
        }
        let places = Places::new(&stage.others.uri(), Some(&stage.others.uri()))?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        for (keys, left_out, floor) in [
            (vec!["9", "8", "7"], None, 1250.0),
            (vec!["9", "8", "7"], Some("p2"), 1200.0),
            (vec!["9", "7"], None, 1000.0),
            (vec!["7"], None, 150.0),
        ] {
            let spaces: Vec<Value> = keys
                .iter()
                .map(|key| json!({ "pnu": PNU, "building_register_key": key }))
                .collect();
            let mut fields =
                land_but(&json!({ "category": "factory", "scope": "all", "spaces": spaces }));
            if let Some(place) = left_out {
                fields["excluded_place_ids"] = json!([place]);
            }
            let listing = stage.draft(broker, office, &fields).await?;
            values::read(&places, &stage.pool, listing).await?;
            let mine = stage
                .get(
                    As::Member(broker),
                    &format!("/v1/listings/{listing}?view=mine"),
                )
                .await?;
            assert_eq!(mine.body["area"]["floor_m2"], json!(floor), "{keys:?}");
        }
        Ok(())
    })
    .await
}

/// Land the registry keeps under another place now is read as that one: its values go on, and a lot left out stays out.
/// A text among those left out that is no place's id is asked of nobody.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_follows_its_land_to_the_place_it_became() -> TestResult {
    run_in_production_database("listing_land_became", |admin| async move {
        let stage = Stage::new(admin).await?;
        stage.placed(PNU, "p1").await;
        let left_out = "00000000-0000-5000-8000-000000000002";
        let became = |place: &str| {
            json!({ "status": "redirected", "redirect_to": place, "now_at": place })
        };
        let stands = |pnu: &str, place: &str| {
            json!({ "status": "current", "current_code": pnu, "now_at": place,
                "lon": 127.1231, "lat": 36.123 })
        };
        let of = |area: f64| json!({ "characteristics": { "area_m2": area } });
        for (at, document) in [
            ("/v1/places/p1", became("p3")),
            (&format!("/v1/places/{left_out}"), became("p4")),
            ("/v1/places/p3", stands(PNU, "p3")),
            ("/v1/places/p4", stands(OTHER_PNU, "p4")),
            (
                "/v1/places/p3/building-sites",
                json!({ "sites": [{ "lots": [
                    { "pnu": PNU, "place_id": "p3", "state": "live" },
                    { "pnu": OTHER_PNU, "place_id": "p4", "state": "live" }] }] }),
            ),
            (&format!("/v1/parcels/by-pnu/{PNU}"), of(500.0)),
            (&format!("/v1/parcels/by-pnu/{OTHER_PNU}"), of(300.0)),
        ] {
            Mock::given(method("GET"))
                .and(path(at))
                .respond_with(ResponseTemplate::new(200).set_body_json(document))
                .mount(&stage.others)
                .await;
        }
        let places = Places::new(&stage.others.uri(), Some(&stage.others.uri()))?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let whole = land_but(&json!({ "category": "factory", "scope": "all",
            "spaces": [{ "pnu": PNU, "building_register_key": "9" }] }));
        let mut without = whole.clone();
        without["excluded_place_ids"] = json!([left_out, "p3/building-sites"]);
        for (fields, area) in [(whole, 800.0), (without, 500.0)] {
            let listing = stage.draft(broker, office, &fields).await?;
            values::read(&places, &stage.pool, listing).await?;
            let read: (Option<f64>, Option<f64>, Vec<String>) = sqlx::query_as(
                "SELECT area_m2, public.ST_X(point), now_at FROM listing.listing WHERE listing_id = $1",
            )
            .bind(listing)
            .fetch_one(&stage.admin)
            .await?;
            assert_eq!(read, (Some(area), Some(127.1231), vec!["p3".to_owned()]));
        }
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
