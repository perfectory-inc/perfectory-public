//! An answer about the listings that are out is made once for those with the same eyes, and is another as soon as what is
//! out is. That it is never an old one every test here sees: what each is answered is made anew beside it (`Stage::get`).

use std::time::Duration;

use axum::http::{header, Method, StatusCode};
use foundation_disposable_database::{run_in_production_database, TestResult};
use serde_json::json;
use sqlx::PgPool;
use tokio::time::{sleep, timeout};

use crate::{
    lists::{apart, holds},
    stage::{land, land_but, Answer, As, Stage, OTHER_PNU, PNU},
};

/// What everyone asks of the listings that are out.
const ASKED: [&str; 4] = [
    "/v1/listings",
    "/v1/listings/count",
    "/v1/listings/complex-counts",
    "/v1/listings/tiles/14/13977/6426",
];

/// Longer than an answer takes, and shorter than a question waits for a row.
const SOON: Duration = Duration::from_secs(2);

fn tag(answer: &Answer) -> TestResult<&str> {
    Ok(answer.headers[header::ETAG].to_str()?)
}

/// The tag of the public's list now.
async fn now(stage: &Stage) -> TestResult<String> {
    Ok(tag(&stage.get(As::Guest, ASKED[0]).await?)?.to_owned())
}

/// Asked again while what is out is the same, no listing is read: the answer is the one made before, and who holds it is
/// told that it stands. A change that no one else is told of leaves it so.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_answer_is_made_once_until_what_is_out_changes() -> TestResult {
    run_in_production_database("listing_edition", |admin| async move {
        let stage = Stage::new(admin).await?;
        let owner = stage.member().await?;
        let firm = stage.business(&[owner]).await?;
        // Where a listing is stays through a write of it when its place does.
        stage.placed(PNU, "p1").await;
        let listing = stage.shown(owner, firm, &land()).await?;
        apart(&stage).await?;
        let mut had = Vec::new();
        for uri in ASKED {
            had.push(stage.get(As::Guest, uri).await?);
        }

        let mut held = stage.admin.begin().await?;
        sqlx::query("LOCK TABLE listing.listing IN ACCESS EXCLUSIVE MODE")
            .execute(&mut *held)
            .await?;
        let ask = async |uri: &str, holding: Option<&str>| {
            let headers = holding.map(|tag| (header::IF_NONE_MATCH, tag));
            let headers: Vec<_> = headers.into_iter().collect();
            timeout(
                SOON,
                stage.send(As::Guest, Method::GET, uri, &headers, None),
            )
            .await
        };
        for (uri, had) in ASKED.into_iter().zip(&had) {
            let again = ask(uri, None).await??;
            assert_eq!(
                (again.status, &again.bytes),
                (StatusCode::OK, &had.bytes),
                "{uri}"
            );
            assert_eq!(tag(&again)?, tag(had)?, "{uri}");
            let stands = ask(uri, Some(tag(had)?)).await??;
            assert_eq!(stands.status, StatusCode::NOT_MODIFIED, "{uri}");
            assert_eq!(tag(&stands)?, tag(had)?, "{uri}");
        }
        assert!(
            ask("/v1/listings?page_size=1", None).await.is_err(),
            "one not asked before reads them"
        );
        held.rollback().await?;

        // What its lister changes and a reviewer has yet to see, a listing that is not out, and its land read again.
        let before = now(&stage).await?;
        let elsewhere = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        stage.edit(owner, listing, &elsewhere).await?.ok()?;
        let draft = stage.draft(owner, firm, &land()).await?;
        stage.edit(owner, draft, &elsewhere).await?.ok()?;
        sqlx::query("UPDATE listing.listing SET place_read_at = now()")
            .execute(&stage.admin)
            .await?;
        assert_eq!(now(&stage).await?, before);
        // And what anyone is told of it.
        stage.step(owner, listing, "withdraw", None).await?.ok()?;
        stage
            .edit(
                owner,
                listing,
                &land_but(&json!({ "sale_price_krw": 2_000_000_000 })),
            )
            .await?
            .ok()?;
        assert_eq!(now(&stage).await?, before, "a change that waits");
        stage
            .step(owner, listing, "close", Some(&json!({ "reason": "sold" })))
            .await?
            .ok()?;
        assert_ne!(now(&stage).await?, before);
        assert!(stage.get(As::Guest, ASKED[0]).await?.listed().is_empty());
        Ok(())
    })
    .await
}

/// What one may see is in no answer another is given, whoever asked before.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn no_one_is_given_what_was_made_for_other_eyes() -> TestResult {
    run_in_production_database("listing_eyes", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (owner, buyer, broker, nobody) = (
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
        );
        let firm = stage.business(&[owner]).await?;
        stage.business(&[buyer]).await?;
        let office = stage.office(&[(broker, "representative")]).await?;
        let seen_by = |whom: &str| land_but(&json!({ "visibility": whom }));
        let listings = [
            stage.shown(broker, office, &land()).await?,
            stage
                .shown(owner, firm, &seen_by("verified_business"))
                .await?,
            stage.shown(owner, firm, &seen_by("private")).await?,
            stage.shown(broker, office, &seen_by("private")).await?,
        ];
        apart(&stage).await?;
        let everyone = [
            (As::Member(buyer), [true, true, false, false]),
            (As::Member(owner), [true, true, true, false]),
            (As::Member(broker), [true, false, false, true]),
            (As::Member(nobody), [true, false, false, false]),
            (As::Guest, [true, false, false, false]),
        ];
        for (who, sees) in everyone.into_iter().chain(everyone.into_iter().rev()) {
            let [list, count, complexes, map] = {
                let mut told = Vec::new();
                for uri in ASKED {
                    told.push(stage.get(who, uri).await?);
                }
                <[Answer; 4]>::try_from(told).map_err(|_| "four answers")?
            };
            let (listed, complexes) = (list.listed(), complexes.body.to_string());
            for (listing, sees) in listings.iter().zip(sees) {
                let said = listing.to_string();
                assert_eq!(
                    [
                        listed.contains(listing),
                        complexes.contains(&said),
                        holds(&map.bytes, &said)
                    ],
                    [sees; 3],
                    "{who:?} {listing}"
                );
            }
            let (seen, locked) = (
                sees.iter().filter(|sees| **sees).count(),
                i32::from(!sees[1]),
            );
            assert_eq!(
                count.body,
                json!({ "count": seen, "more": false, "locked_count": locked }),
                "{who:?}"
            );
            assert_eq!(list.body["count"], count.body, "{who:?}");
        }
        Ok(())
    })
    .await
}

/// No one writes that a day or a suspension is over, and the next answer is another all the same.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_answer_is_over_when_what_it_says_is_by_the_clock() -> TestResult {
    run_in_production_database("listing_clock", |admin| async move {
        let stage = Stage::new(admin).await?;
        let (owner, broker) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        let office = stage.office(&[(broker, "representative")]).await?;
        let (theirs, taken) = (
            stage.shown(owner, firm, &land()).await?,
            stage.shown(broker, office, &land()).await?,
        );
        let listed = async || -> TestResult<[bool; 2]> {
            let listed = stage.get(As::Guest, ASKED[0]).await?.listed();
            Ok([listed.contains(&theirs), listed.contains(&taken)])
        };
        assert_eq!(listed().await?, [true, true]);

        stage.suspend(owner, true).await?;
        sqlx::query(
            "UPDATE member.member SET suspended_until = now() + interval '3 seconds' WHERE member_id = $1",
        )
        .bind(owner)
        .execute(&stage.admin)
        .await?;
        assert_eq!(listed().await?, [false, true]);
        sleep(Duration::from_secs(3)).await;
        assert_eq!(listed().await?, [true, true], "the suspension is over");

        sqlx::query("UPDATE listing.listing SET contract_ends_on = listing.today() WHERE listing_id = $1")
            .bind(taken)
            .execute(&stage.admin)
            .await?;
        assert_eq!(listed().await?, [true, true], "to the end of its last day");
        sqlx::query(
            "CREATE OR REPLACE FUNCTION listing.today() RETURNS date LANGUAGE sql STABLE PARALLEL SAFE \
             RETURN (now() AT TIME ZONE 'Asia/Seoul')::date + 1",
        )
        .execute(&stage.admin)
        .await?;
        assert_eq!(listed().await?, [true, false]);
        Ok(())
    })
    .await
}

/// Who changes one listing does not wait for who is changing another, and each change is seen once it is done.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn two_who_change_what_is_out_at_once_do_not_wait_for_each_other() -> TestResult {
    run_in_production_database("listing_two_at_once", |admin| async move {
        let stage = Stage::new(admin).await?;
        let broker = stage.member().await?;
        let office = stage.office(&[(broker, "representative")]).await?;
        let (one, other) = (
            stage.shown(broker, office, &land()).await?,
            stage.shown(broker, office, &land()).await?,
        );
        let addresses = async || -> TestResult<Vec<String>> {
            let body = stage.get(As::Guest, ASKED[0]).await?.ok()?;
            let items = body["items"].as_array().into_iter().flatten();
            let mut said: Vec<String> = items
                .filter_map(|item| item["address"].as_str().map(str::to_owned))
                .collect();
            said.sort();
            Ok(said)
        };
        let moves = "UPDATE listing.listing SET address = $2 WHERE listing_id = $1";
        let mut first = stage.admin.begin().await?;
        sqlx::query(moves)
            .bind(one)
            .bind("one")
            .execute(&mut *first)
            .await?;
        assert_eq!(addresses().await?, [""; 0]);
        let second = sqlx::query(moves)
            .bind(other)
            .bind("other")
            .execute(&stage.admin);
        timeout(SOON, second).await??;
        assert_eq!(addresses().await?, ["other"]);
        first.commit().await?;
        assert_eq!(addresses().await?, ["one", "other"]);
        assert_eq!(
            editions(&stage.admin).await?,
            2,
            "neither took the other's away"
        );
        sqlx::query(moves)
            .bind(one)
            .bind("again")
            .execute(&stage.admin)
            .await?;
        assert_eq!(addresses().await?, ["again", "other"]);
        assert_eq!(editions(&stage.admin).await?, 1);
        Ok(())
    })
    .await
}

async fn editions(admin: &PgPool) -> sqlx::Result<i64> {
    sqlx::query_scalar("SELECT count(*) FROM listing.out_edition")
        .fetch_one(admin)
        .await
}
