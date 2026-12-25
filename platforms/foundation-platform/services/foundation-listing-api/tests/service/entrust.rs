//! An owner's listing sold by the platform's brokerage while their contract runs, and theirs again after.

use axum::http::StatusCode;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_listing_api::{
    fields::Contract,
    wind_up::{wind_up, WoundUp},
};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::{
    runs::code,
    stage::{approve, land, land_but, As, Stage, HOLDER, OTHER_PNU},
};

const DAYS: u16 = 30;
/// A contract that runs.
const RUNS: (&str, &str) = ("2001-01-01", "2999-01-01");
const PHOTO: &str = "media/listing-photo/sha256/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.jpg";

/// A brokerage that takes requests, a business of two, and a listing the first of them had out.
struct Sale {
    stage: Stage,
    broker: Uuid,
    office: Uuid,
    owner: Uuid,
    partner: Uuid,
    firm: Uuid,
    listing: Uuid,
}

impl Sale {
    async fn new(admin: sqlx::PgPool) -> TestResult<Self> {
        let stage = Stage::new(admin).await?;
        let (broker, owner, partner) = (
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
        );
        let office = stage.office(&[(broker, "representative")]).await?;
        stage.takes_requests(office).await?;
        let firm = stage.business(&[owner, partner]).await?;
        let listing = stage
            .shown(owner, firm, &land_but(&json!({ "photos": [PHOTO] })))
            .await?;
        Ok(Self {
            stage,
            broker,
            office,
            owner,
            partner,
            firm,
            listing,
        })
    }

    /// `listing` as `member` who has or had it reads it.
    async fn mine(&self, member: Uuid, listing: Uuid) -> TestResult<Value> {
        let uri = format!("/v1/listings/{listing}?view=mine");
        self.stage.get(As::Member(member), &uri).await?.ok()
    }

    /// Whose the newest version of `listing` is: the organization and who answers there.
    async fn whose(&self, listing: Uuid) -> TestResult<(Option<Uuid>, Option<Uuid>)> {
        Ok(sqlx::query_as(
            "SELECT organization_id, owner_member_id FROM listing.listing WHERE listing_id = $1",
        )
        .bind(listing)
        .fetch_one(&self.stage.admin)
        .await?)
    }

    /// The first request to sell a listing of the owner's, and the contract of it.
    async fn entrusted(&self, listing: Uuid) -> TestResult<Uuid> {
        let request = self.stage.asks_to_sell(self.owner, listing).await?;
        self.stage.entrust(listing, request, RUNS).await?.ok()?;
        Ok(request)
    }
}

// One story, read top to bottom: each step stands on the one before.
#[allow(clippy::too_many_lines)]
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_owners_listing_is_the_brokerages_for_its_contract_and_comes_back_as_it_stands(
) -> TestResult {
    run_in_production_database("listing_entrust", |admin| async move {
        let sale = Sale::new(admin).await?;
        let (stage, listing) = (&sale.stage, sale.listing);
        let uri = format!("/v1/listings/{listing}");
        let request = stage.asks_to_sell(sale.owner, listing).await?;
        assert_eq!(
            sale.mine(sale.owner, listing).await?["state"]["contract"],
            Value::Null
        );
        let moved = stage.entrust(listing, request, RUNS).await?.ok()?;
        assert_eq!(
            moved["state"]["contract"],
            json!({ "starts_on": RUNS.0, "ends_on": RUNS.1 })
        );
        assert_eq!(
            sale.whose(listing).await?,
            (Some(sale.office), Some(sale.broker))
        );

        // The same listing is out, the brokerage's now: what a review said of its owner's papers is not said of it.
        let shown = stage.get(As::Guest, &uri).await?.ok()?["listing"].take();
        assert_eq!(
            (
                &shown["transaction_method"],
                &shown["photos"],
                &shown["real_ownership_verified"]
            ),
            (&json!("brokerage"), &json!([PHOTO]), &Value::Null)
        );

        // Who had it reads it and changes nothing; the brokerage does.
        for (who, can_edit) in [
            (sale.owner, false),
            (sale.partner, false),
            (sale.broker, true),
        ] {
            assert_eq!(
                sale.mine(who, listing).await?["state"]["can_edit"],
                can_edit
            );
            let listed = stage.get(As::Member(who), "/v1/listings?view=mine").await?;
            assert_eq!(listed.listed(), [listing]);
        }
        let cheaper = land_but(
            &json!({ "sale_price_krw": 900, "photos": [PHOTO], "real_ownership_verified": true }),
        );
        assert_eq!(
            stage.edit(sale.owner, listing, &cheaper).await?.status,
            StatusCode::NOT_FOUND
        );
        let close = json!({ "reason": "sold" });
        let closed = stage
            .step(sale.owner, listing, "close", Some(&close))
            .await?;
        assert_eq!(closed.status, StatusCode::NOT_FOUND);
        stage.edit(sale.broker, listing, &cheaper).await?.ok()?;

        // Written again, the newest contract holds, and it is no one else's for that.
        let longer = stage
            .entrust(listing, request, ("2001-01-01", "2999-12-31"))
            .await?
            .ok()?;
        assert_eq!(longer["state"]["contract"]["ends_on"], "2999-12-31");
        assert_eq!(
            sale.whose(listing).await?,
            (Some(sale.office), Some(sale.broker))
        );

        // Given back, it says what it said, and what the review of its owner had checked.
        let back = stage.release(listing).await?.ok()?;
        assert_eq!(
            (&back["state"]["contract"], &back["state"]["publication"]),
            (&Value::Null, &json!("published"))
        );
        assert_eq!(
            sale.whose(listing).await?,
            (Some(sale.firm), Some(sale.owner))
        );
        let shown = stage.get(As::Guest, &uri).await?.ok()?["listing"].take();
        assert_eq!(
            (
                &shown["transaction_method"],
                &shown["sale_price_krw"],
                &shown["real_ownership_verified"]
            ),
            (&json!("direct"), &json!(900), &json!(true))
        );
        assert_eq!(
            sale.mine(sale.owner, listing).await?["state"]["can_edit"],
            true
        );
        let brokers = stage
            .get(As::Member(sale.broker), &format!("{uri}?view=mine"))
            .await?;
        assert_eq!(brokers.status, StatusCode::NOT_FOUND);
        assert_eq!(
            stage.release(listing).await?.refused(),
            (409, "no_such_step")
        );

        let actions = stage.audited().await?;
        let of = |action: &str| actions.iter().filter(|one| one.as_str() == action).count();
        assert_eq!((of("listing.entrust"), of("listing.release")), (2, 1));
        Ok(())
    })
    .await
}

/// Of other land than the owner's review checked, it waits for another once it is theirs again.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_of_other_land_by_then_is_reviewed_before_it_is_its_owners_to_show() -> TestResult
{
    run_in_production_database("listing_entrust_land", |admin| async move {
        let sale = Sale::new(admin).await?;
        let (stage, listing) = (&sale.stage, sale.listing);
        sale.entrusted(listing).await?;
        let moved = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        stage.edit(sale.broker, listing, &moved).await?.ok()?;
        assert!(stage.sees(As::Guest, listing).await?);
        stage.release(listing).await?.ok()?;
        let (publication, revision, _) = stage.state(listing).await?;
        assert_eq!(
            (publication.as_str(), revision.as_str()),
            ("unpublished", "in_review")
        );
        assert!(!stage.sees(As::Guest, listing).await?);
        let theirs = sale.mine(sale.owner, listing).await?;
        assert_eq!(
            (
                &theirs["listing"]["parcels"][0]["pnu"],
                &theirs["listing"]["real_ownership_verified"]
            ),
            (&json!(OTHER_PNU), &Value::Null)
        );
        stage.decide(listing, &approve(), None).await?.ok()?;
        assert!(stage.sees(As::Guest, listing).await?);
        Ok(())
    })
    .await
}

/// From the day after its last no one is shown a contract's listing, and the daily run gives it back however late it is.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_daily_run_gives_back_what_a_contract_no_longer_covers() -> TestResult {
    run_in_production_database("listing_entrust_over", |admin| async move {
        let sale = Sale::new(admin).await?;
        let (stage, listing) = (&sale.stage, sale.listing);
        let pool = login(&stage.admin, HOLDER).await?;
        let contract = Contract::load()?;
        let runs = stage.shown(sale.owner, sale.firm, &land()).await?;
        // One the brokerage listed for an owner who never did.
        let own = stage.shown(sale.broker, sale.office, &land()).await?;
        for one in [listing, runs, own] {
            sale.entrusted(one).await?;
        }
        assert_eq!(
            sale.whose(own).await?,
            (Some(sale.office), Some(sale.broker))
        );
        assert_eq!(wind_up(&pool, &contract, DAYS).await?, WoundUp::default());

        for one in [listing, own] {
            stage.contract_ends(one).await?;
        }
        for (one, seen) in [(listing, false), (own, false), (runs, true)] {
            assert_eq!(stage.sees(As::Guest, one).await?, seen);
        }
        assert_eq!(stage.get(As::Guest, "/v1/listings").await?.listed(), [runs]);
        for who in [sale.owner, sale.broker] {
            let theirs = sale.mine(who, listing).await?;
            assert_eq!(theirs["state"]["hidden"], "contract_over");
        }

        // Who had it sold left the business: its longest-standing representative answers for it.
        stage.resigns(sale.owner, sale.firm).await?;
        let released = WoundUp {
            released: 2,
            closed: 0,
        };
        assert_eq!(wind_up(&pool, &contract, DAYS).await?, released);
        assert_eq!(wind_up(&pool, &contract, DAYS).await?, WoundUp::default());
        assert_eq!(
            sale.whose(listing).await?,
            (Some(sale.firm), Some(sale.partner))
        );
        assert!(stage.sees(As::Guest, listing).await?);
        let ended = stage.state(own).await?;
        assert_eq!(
            (ended.0.as_str(), ended.2.as_deref()),
            ("closed", Some("withdrawn"))
        );

        // The brokerage itself closes: what an owner has it sell goes back, and what is its own ends with it.
        let last = stage.shown(sale.broker, sale.office, &land()).await?;
        stage.stands(sale.office, "closed").await?;
        assert_eq!(
            wind_up(&pool, &contract, DAYS).await?,
            WoundUp {
                released: 1,
                closed: 1
            }
        );
        assert_eq!(
            sale.whose(runs).await?,
            (Some(sale.firm), Some(sale.partner))
        );
        assert_eq!(
            stage.state(last).await?.2.as_deref(),
            Some("organization_closed")
        );
        Ok(())
    })
    .await
}

/// One the brokerage took off the market goes back closed, to be put out again by its owner through a review.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_the_brokerage_took_off_the_market_goes_back_to_its_owner_too() -> TestResult {
    run_in_production_database("listing_entrust_closed", |admin| async move {
        let sale = Sale::new(admin).await?;
        let (stage, listing) = (&sale.stage, sale.listing);
        let sold = stage.shown(sale.owner, sale.firm, &land()).await?;
        for (one, reason) in [(listing, "withdrawn"), (sold, "sold")] {
            sale.entrusted(one).await?;
            let why = json!({ "reason": reason });
            stage
                .step(sale.broker, one, "close", Some(&why))
                .await?
                .ok()?;
            stage.contract_ends(one).await?;
        }
        let pool = login(&stage.admin, HOLDER).await?;
        let contract = Contract::load()?;
        let released = WoundUp {
            released: 1,
            closed: 0,
        };
        assert_eq!(wind_up(&pool, &contract, DAYS).await?, released);
        assert_eq!(wind_up(&pool, &contract, DAYS).await?, WoundUp::default());
        assert_eq!(sale.whose(sold).await?.0, Some(sale.office));
        assert_eq!(
            sale.whose(listing).await?,
            (Some(sale.firm), Some(sale.owner))
        );
        let closed = stage.state(listing).await?;
        assert_eq!(
            (closed.0.as_str(), closed.2.as_deref()),
            ("closed", Some("withdrawn"))
        );
        assert!(!stage.sees(As::Guest, listing).await?);

        stage.edit(sale.owner, listing, &land()).await?.ok()?;
        stage
            .step(sale.owner, listing, "submit", None)
            .await?
            .ok()?;
        assert!(!stage.sees(As::Guest, listing).await?);
        stage.decide(listing, &approve(), None).await?.ok()?;
        assert!(stage.sees(As::Guest, listing).await?);
        Ok(())
    })
    .await
}

/// Staff bring back what they took down though its contract ended meanwhile: to its owner, and through a review when the
/// brokerage had moved it. Under a contract that runs it is the brokerage's again.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_staff_took_down_comes_back_to_whose_it_is_by_then() -> TestResult {
    run_in_production_database("listing_entrust_restore", |admin| async move {
        let close = json!({ "action": "close", "reason": "다른 매물" });
        let restore = json!({ "action": "restore", "reason": "잘못 내림" });
        let moved = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        let sale = Sale::new(admin).await?;
        let stage = &sale.stage;
        sale.entrusted(sale.listing).await?;
        let another = stage.shown(sale.owner, sale.firm, &land()).await?;
        sale.entrusted(another).await?;
        stage.edit(sale.broker, another, &moved).await?.ok()?;

        stage.decide(sale.listing, &close, None).await?.ok()?;
        stage.decide(sale.listing, &restore, None).await?.ok()?;
        assert_eq!(sale.whose(sale.listing).await?.0, Some(sale.office));
        assert!(stage.sees(As::Guest, sale.listing).await?);
        assert!(!sale.mine(sale.owner, sale.listing).await?["state"]["contract"].is_null());

        for (listing, state) in [
            (sale.listing, ("published", "none")),
            (another, ("unpublished", "in_review")),
        ] {
            stage.decide(listing, &close, None).await?.ok()?;
            stage.release(listing).await?.ok()?;
            stage.decide(listing, &restore, None).await?.ok()?;
            let now = stage.state(listing).await?;
            assert_eq!((now.0.as_str(), now.1.as_str()), state);
            assert_eq!(sale.whose(listing).await?.0, Some(sale.firm));
        }
        Ok(())
    })
    .await
}

/// A listing goes to the brokerage once, for who may have it sold, while it is out and nothing of it is being changed.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_contract_is_of_a_listing_that_is_out_and_of_who_answers_for_it() -> TestResult {
    run_in_production_database("listing_entrust_refused", |admin| async move {
        let sale = Sale::new(admin).await?;
        let (stage, listing) = (&sale.stage, sale.listing);
        let request = stage.asks_to_sell(sale.owner, listing).await?;
        let draft = stage.draft(sale.owner, sale.firm, &land()).await?;
        let of_draft = stage.asks_to_sell(sale.owner, draft).await?;
        let other = stage.shown(sale.partner, sale.firm, &land()).await?;
        let stranger = stage.member().await?;
        let of_stranger = stage.asks_to_sell(stranger, other).await?;

        let uri = format!("/v1/staff/listings/{listing}/entrust");
        let contract = json!({ "request_id": request, "contract_starts_on": RUNS.0, "contract_ends_on": RUNS.1 });
        for who in [As::Reviewer, As::Member(sale.owner), As::Guest] {
            let answer = stage.post(who, &uri, &contract).await?;
            assert!([401, 403].contains(&answer.status.as_u16()), "{who:?}: {}", answer.status);
        }
        assert_eq!(stage.post(As::Agent, &uri, &contract).await?.refused(), (428, "version_unnamed"));
        for (one, asked, runs, refused) in [
            (listing, request, ("2999-01-01", "2999-01-02"), (422, "bad_contract")),
            (listing, request, ("2001-01-01", "2001-01-02"), (422, "bad_contract")),
            (listing, Uuid::now_v7(), RUNS, (409, "request_ended")),
            (listing, of_draft, RUNS, (409, "not_the_sellers")),
            (other, of_stranger, RUNS, (409, "not_the_sellers")),
            (draft, of_draft, RUNS, (409, "not_published")),
            ] {
            assert_eq!(stage.entrust(one, asked, runs).await?.refused(), refused);
        }
        let none = stage.entrust_from((Uuid::now_v7(), 1), request, RUNS).await?;
        assert_eq!(none.refused(), (404, "no_such_listing"));
        // Being changed, its owner finishes that first, and the agent is told what that is.
        let moved = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        stage.edit(sale.owner, listing, &moved).await?.ok()?;
        assert_eq!(stage.entrust(listing, request, RUNS).await?.refused(), (409, "in_review"));
        stage.step(sale.owner, listing, "withdraw", None).await?.ok()?;
        assert_eq!(stage.entrust(listing, request, RUNS).await?.refused(), (409, "being_changed"));
        stage.step(sale.owner, listing, "submit", None).await?.ok()?;
        let back = json!({ "action": "reject", "reason": "다른 땅" });
        stage.decide(listing, &back, None).await?.ok()?;
        assert_eq!(stage.entrust(listing, request, RUNS).await?.refused(), (409, "sent_back"));
        stage.step(sale.owner, listing, "discard", None).await?.ok()?;

        // Two agents press at once: one contract is written.
        let read = (listing, stage.version(listing).await?);
        let (one, two) = tokio::join!(
            stage.entrust_from(read, request, RUNS),
            stage.entrust_from(read, request, ("2001-01-01", "2999-12-31"))
        );
        let mut answers = [one?, two?];
        answers.sort_by_key(|answer| answer.status);
        assert_eq!(answers[0].status, StatusCode::OK, "{}", answers[0].body);
        assert_eq!(answers[1].refused(), (412, "version_changed"));
        let written: i64 = sqlx::query_scalar("SELECT count(*) FROM listing.entrustment WHERE listing_id = $1")
            .bind(listing)
            .fetch_one(&stage.admin)
            .await?;
        assert_eq!(written, 1);

        // The request ended: no other contract of it, and the one written holds.
        sqlx::query("UPDATE member.deal_request SET status = 'ended', end_reason = 'withdrawn', ended_at = now() WHERE request_id = $1")
            .bind(request)
            .execute(&stage.admin)
            .await?;
        assert_eq!(stage.entrust(listing, request, RUNS).await?.refused(), (409, "request_ended"));
        assert_eq!(sale.whose(listing).await?.0, Some(sale.office));
        // Nor one of who never had it sold.
        let of_another = stage.asks_to_sell(stranger, listing).await?;
        assert_eq!(stage.entrust(listing, of_another, RUNS).await?.refused(), (409, "not_the_sellers"));

        // Erased with its member, the request is named no more, and the contract runs on.
        sqlx::query("DELETE FROM member.deal_request WHERE request_id = $1").bind(request).execute(&stage.admin).await?;
        let named: Option<Uuid> = sqlx::query_scalar("SELECT request_id FROM listing.entrustment WHERE listing_id = $1")
            .bind(listing)
            .fetch_one(&stage.admin)
            .await?;
        assert_eq!(named, None);
        assert_eq!(sale.mine(sale.owner, listing).await?["state"]["contract"]["ends_on"].as_str().map(|day| &day[..4]), Some("2999"));
        Ok(())
    })
    .await
}

/// The daily run's login gives a listing back only once its contract is over, only to whom it was, and as it stands.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_daily_runs_login_gives_back_nothing_else() -> TestResult {
    run_in_production_database("listing_entrust_login", |admin| async move {
        let sale = Sale::new(admin).await?;
        let (stage, listing) = (&sale.stage, sale.listing);
        sale.entrusted(listing).await?;
        let pool = login(&stage.admin, HOLDER).await?;
        let next = |to: Uuid, owner: Uuid, price: i64| {
            sqlx::query(
                "INSERT INTO listing.listing_version (listing_id, version, publication, revision, organization_id, \
                     organization_kind, owner_member_id, contract, body, published_at, updated_at, written_as, action) \
                 SELECT listing_id, version + 1, 'published', 'none', $2, 'business', $3, contract, \
                        body || jsonb_build_object('transaction_method', 'direct', 'sale_price_krw', $4::bigint), \
                        published_at, now(), 'system', 'release' \
                   FROM listing.listing_version WHERE listing_id = $1 ORDER BY version DESC LIMIT 1",
            )
            .bind(listing)
            .bind(to)
            .bind(owner)
            .bind(price)
        };
        let price = 1_000_000_000;
        let early = next(sale.firm, sale.owner, price).execute(&pool).await.map(drop);
        assert_eq!(code(&early).as_deref(), Some("42501"), "its contract runs");
        stage.contract_ends(listing).await?;
        let other = stage.member().await?;
        let elsewhere = stage.business(&[other]).await?;
        for (to, owner, price) in [
            (elsewhere, other, price),
            (sale.firm, sale.partner, price),
            (sale.firm, sale.owner, 1),
        ] {
            let refused = next(to, owner, price).execute(&pool).await.map(drop);
            assert_eq!(code(&refused).as_deref(), Some("42501"));
        }
        next(sale.firm, sale.owner, price).execute(&pool).await?;
        Ok(())
    })
    .await
}
