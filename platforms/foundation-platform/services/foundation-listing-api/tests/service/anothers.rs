//! Every route there is, asked by who has no part in what they name: nothing of another's is told or changed.

use std::collections::BTreeSet;

use axum::http::{header::IF_MATCH, Method, StatusCode};
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_listing_api::{
    openapi_document,
    photo::counted,
    place::{values, Places},
};
use serde_json::{json, Value};
use uuid::Uuid;
use wiremock::{
    matchers::{method, path},
    Mock, ResponseTemplate,
};

use crate::{
    lists::in_a_query,
    stage::{approve, land, land_but, Answer, As, Stage, PNU},
};

/// The stage, the routes of the service's document, and which of them were asked.
struct Routes {
    stage: Stage,
    all: BTreeSet<(String, String)>,
    asked: BTreeSet<(String, String)>,
}

impl Routes {
    fn of(stage: Stage) -> TestResult<Self> {
        let mut all = BTreeSet::new();
        for (path, methods) in openapi_document()?["paths"].as_object().ok_or("no paths")? {
            for method in methods
                .as_object()
                .into_iter()
                .flatten()
                .map(|(name, _)| name)
            {
                all.insert((method.to_uppercase(), path.clone()));
            }
        }
        Ok(Self {
            stage,
            all,
            asked: BTreeSet::new(),
        })
    }

    /// `who` asks `uri`; a write names `version`.
    async fn ask(
        &mut self,
        who: As,
        (method, uri, body): (&Method, &str, Option<&Value>),
        version: i32,
    ) -> TestResult<Answer> {
        let words: Vec<&str> = uri.split('?').next().unwrap_or(uri).split('/').collect();
        let route = self
            .all
            .iter()
            .filter(|(of, route)| {
                let named: Vec<&str> = route.split('/').collect();
                of == method.as_str()
                    && named.len() == words.len()
                    && named
                        .iter()
                        .zip(&words)
                        .all(|(name, word)| name.starts_with('{') || name == word)
            })
            // A word of a route is that word before it is anyone's number.
            .min_by_key(|(_, route)| route.matches('{').count())
            .ok_or_else(|| format!("no route is {method} {uri}"))?;
        self.asked.insert(route.clone());
        let version = format!("\"{version}\"");
        let named = [(IF_MATCH, version.as_str())];
        // A read names none.
        let headers = if method == Method::GET {
            &named[1..]
        } else {
            &named[..]
        };
        self.stage
            .send(who, method.clone(), uri, headers, body)
            .await
    }

    async fn get(&mut self, who: As, uri: &str) -> TestResult<Answer> {
        self.ask(who, (&Method::GET, uri, None), 0).await
    }

    /// How many versions, events, reports, proposals and answers there are.
    async fn written(&self) -> TestResult<(i64, i64, i64, i64, i64)> {
        Ok(sqlx::query_as(
            "SELECT (SELECT count(*) FROM listing.listing_version), \
                    (SELECT count(*) FROM audit.event WHERE source = 'listing' AND NOT coalesce(after ? 'route', false)), \
                    (SELECT count(*) FROM listing.listing_report), (SELECT count(*) FROM listing.proposal), \
                    (SELECT count(*) FROM listing.validity_answer)",
        )
        .fetch_one(&self.stage.admin)
        .await?)
    }
}

/// What is another's is answered as what is no one's, whatever its standing, so a number does not say that it is one. A
/// route no line here asks fails the test.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn no_route_tells_or_changes_what_is_anothers() -> TestResult {
    run_in_production_database("listing_anothers", |admin| async move {
        let stage = Stage::new(admin).await?;
        stage.placed(PNU, "p1").await;
        Mock::given(method("GET"))
            .and(path("/v1/places/p1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "status": "current", "current_code": PNU, "now_at": "p1",
                "lon": 127.1231, "lat": 36.123, "enclosing_complex_id": "99999-1" })))
            .mount(&stage.others)
            .await;
        let places = Places::new(&stage.others.uri(), Some(&stage.others.uri()))?;
        let mut members = Vec::new();
        for _ in 0..5 {
            members.push(stage.member().await?);
        }
        let [owner, broker, buyer, rival, other] = members[..] else {
            return Err("five members".into());
        };
        let firm = stage.business(&[owner]).await?;
        let office = stage.office(&[(broker, "representative")]).await?;
        // Who asks has a business, or an office and a buyer's request, of their own: it is not for want of one.
        stage.business(&[rival]).await?;
        let elsewhere = stage.office(&[(other, "representative")]).await?;
        stage.takes_requests(office).await?;
        let (request, leads) = stage.told_of(buyer, &[elsewhere]).await?;

        let mut listings = Vec::new();
        for (price, by, of, visibility, standing) in [
            (101, owner, firm, "public", "out"),
            (102, broker, office, "public", "out"),
            (103, owner, firm, "private", "out"),
            (104, owner, firm, "public", "draft"),
            (105, broker, office, "public", "draft"),
            (106, owner, firm, "public", "in review"),
        ] {
            let fields = land_but(&json!({ "sale_price_krw": price, "visibility": visibility }));
            let listing = if standing == "out" {
                stage.shown(by, of, &fields).await?
            } else {
                stage.draft(by, of, &fields).await?
            };
            if standing == "in review" {
                stage.step(by, listing, "submit", None).await?.ok()?;
            }
            values::read(&places, &stage.pool, listing).await?;
            listings.push((listing, price, (standing, visibility) == ("out", "public")));
        }
        let upload = Uuid::now_v7();
        assert!(counted(&stage.pool, owner, upload, 9).await?);
        let mut routes = Routes::of(stage)?;
        let before = routes.written().await?;

        for who in [As::Guest, As::Member(rival), As::Member(other)] {
            for (listing, price, seen) in &listings {
                let of_it = |op: &str| json!({ "op": op, "args": [{ "property": "sale_price_krw" }, price] });
                let alone = in_a_query(&json!({ "op": "and", "args": [of_it(">="), of_it("<=")] }));
                let said = format!("{who:?} {price}");
                let found = routes.get(who, &format!("/v1/listings?filter={alone}")).await?;
                assert_eq!(found.listed().contains(listing), *seen, "{said}");
                let count = routes.get(who, &format!("/v1/listings/count?filter={alone}")).await?;
                assert_eq!(count.body["count"], u8::from(*seen), "{said}");
                let there = routes.get(who, &format!("/v1/listings/complex-counts?filter={alone}")).await?;
                assert_eq!(there.body.as_array().map(Vec::len), Some(usize::from(*seen)), "{said}");
                let map = routes.get(who, &format!("/v1/listings/tiles/14/13977/6426?filter={alone}")).await?;
                assert_eq!((map.status, map.bytes.is_empty()), (StatusCode::OK, !seen), "{said}");
                let uri = format!("/v1/listings/{listing}");
                assert_eq!(routes.get(who, &uri).await?.status == StatusCode::OK, *seen, "{said}");
                let not_theirs = match who {
                    As::Guest => (403, "not_a_member"),
                    _ => (404, "no_such_listing"),
                };
                assert_eq!(routes.get(who, &format!("{uri}?view=mine")).await?.refused(), not_theirs, "{said}");
            }
        }

        let nobodys = Uuid::now_v7();
        let (get, post, put) = (Method::GET, Method::POST, Method::PUT);
        let empty = json!({});
        // Each ask, and how it is refused to a member.
        let mut asks = Vec::new();
        for (listing, seen) in listings.iter().map(|(listing, _, seen)| (*listing, *seen)).chain([(nobodys, false)]) {
            for (how, step, body) in [
                (&put, "", Some(land())),
                (&post, "/submit", None),
                (&post, "/publish", None),
                (&post, "/withdraw", None),
                (&post, "/discard", None),
                (&post, "/close", Some(json!({ "reason": "sold" }))),
                (&put, "/co-brokerage", Some(json!({ "agreed": true }))),
                (&post, "/proposals", Some(json!({ "lead_id": leads[0] }))),
                (&post, "/still-offered", Some(empty.clone())),
                (&post, "/reports", Some(json!({ "reason": "other" }))),
            ] {
                // Anyone reports a listing they see.
                if seen && step == "/reports" {
                    continue;
                }
                asks.push((how, format!("/v1/listings/{listing}{step}"), body, listing, (404, "no_such_listing")));
            }
        }
        for organization in [firm, office, nobodys] {
            let at = format!("/v1/organizations/{organization}");
            for (how, uri, body) in [
                (&post, format!("/v1/listings?organization_id={organization}"), Some(land())),
                (&get, format!("{at}/listing-counts"), None),
                (&post, format!("{at}/listing-hand-overs"), Some(json!({ "from": owner, "to": owner }))),
                (&get, format!("{at}/posting-restriction"), None),
                (&post, format!("{at}/still-offered"), Some(empty.clone())),
            ] {
                asks.push((how, uri, body, nobodys, (403, "not_their_organization")));
            }
        }
        for one in [upload, nobodys] {
            asks.push((&post, format!("/v1/listings/photos/{one}"), None, nobodys, (404, "no_such_upload")));
        }
        // It names nothing; this service was given no photo store.
        let file = json!({ "sha256": "a".repeat(64), "media_type": "image/jpeg", "size_bytes": 1 });
        asks.push((&post, "/v1/listings/photos".to_owned(), Some(file), nobodys, (503, "unavailable")));
        for (how, uri, body, listing, refused) in &asks {
            let version = if *listing == nobodys { 1 } else { routes.stage.version(*listing).await? };
            let ask = (*how, uri.as_str(), body.as_ref());
            assert_eq!(routes.ask(As::Guest, ask, version).await?.status, StatusCode::UNAUTHORIZED, "{how} {uri}");
            for who in [rival, other] {
                assert_eq!(routes.ask(As::Member(who), ask, version).await?.refused(), *refused, "{how} {uri}");
            }
        }

        // What staff do is no member's, not the owner's either, and one kind of staff does not do the other's.
        let (waiting, _, _) = listings[5];
        let case = format!("/v1/staff/cases/listing/{waiting}");
        let decision = json!({ "fingerprint": "", "decision": approve() });
        let contract = json!({ "request_id": request, "contract_starts_on": "2001-01-01", "contract_ends_on": "2999-01-01" });
        let sale = format!("/v1/staff/listings/{waiting}");
        for (how, uri, body, others) in [
            (&get, "/v1/staff/listings", None, As::Agent),
            (&get, "/v1/staff/reports", None, As::Agent),
            (&get, &case, None, As::Agent),
            (&post, &case, Some(&decision), As::Agent),
            (&post, &format!("{sale}/entrust"), Some(&contract), As::Reviewer),
            (&post, &format!("{sale}/release"), None, As::Reviewer),
        ] {
            for who in [As::Guest, As::Member(owner), As::Member(other)] {
                let answer = routes.ask(who, (how, uri, body), 1).await?;
                assert_eq!(answer.status, StatusCode::UNAUTHORIZED, "{who:?} {how} {uri}");
            }
            assert_eq!(routes.ask(others, (how, uri, body), 1).await?.refused(), (403, "role_missing"), "{how} {uri}");
        }
        // How much waits is told to any staff, of the lists they may open (`staff_waiting`), and to no member.
        for who in [As::Guest, As::Member(owner), As::Member(other)] {
            assert_eq!(routes.get(who, "/v1/staff/waiting/listings").await?.status, StatusCode::UNAUTHORIZED, "{who:?}");
        }

        assert_eq!(routes.written().await?, before, "nothing was written");
        assert_eq!(routes.asked, routes.all, "a route no one asked");
        Ok(())
    })
    .await
}
