//! An office's listing sold together with the platform's brokerage, and proposed for a buyer that brokerage told it of.

use axum::http::{Method, StatusCode};
use foundation_disposable_database::{run_in_production_database, TestResult};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::stage::{land, land_but, Answer, As, Stage};

/// The platform's brokerage, a local office of a broker, and a buyer.
struct Market {
    stage: Stage,
    agent: Uuid,
    platform: Uuid,
    broker: Uuid,
    office: Uuid,
    buyer: Uuid,
}

impl Market {
    async fn new(admin: sqlx::PgPool) -> TestResult<Self> {
        let stage = Stage::new(admin).await?;
        let (agent, broker, buyer) = (
            stage.member().await?,
            stage.member().await?,
            stage.member().await?,
        );
        let platform = stage.office(&[(agent, "representative")]).await?;
        stage.takes_requests(platform).await?;
        let office = stage.office(&[(broker, "representative")]).await?;
        Ok(Self {
            stage,
            agent,
            platform,
            broker,
            office,
            buyer,
        })
    }

    async fn agree(&self, member: Uuid, listing: Uuid, agreed: bool) -> TestResult<Answer> {
        let uri = format!("/v1/listings/{listing}/co-brokerage");
        let said = json!({ "agreed": agreed });
        self.stage
            .send(As::Member(member), Method::PUT, &uri, &[], Some(&said))
            .await
    }

    async fn propose(&self, member: Uuid, listing: Uuid, lead: Uuid) -> TestResult<Answer> {
        let uri = format!("/v1/listings/{listing}/proposals");
        self.stage
            .post(As::Member(member), &uri, &json!({ "lead_id": lead }))
            .await
    }

    /// Whether `listing` is shared, as its office reads it.
    async fn shared(&self, listing: Uuid) -> TestResult<Value> {
        let uri = format!("/v1/listings/{listing}?view=mine");
        let mine = self.stage.get(As::Member(self.broker), &uri).await?.ok()?;
        Ok(mine["state"]["co_brokerage"].clone())
    }

    /// Who the platform's brokerage may send `listing` of, if it may.
    async fn offered(&self, listing: Uuid) -> TestResult<Option<String>> {
        Ok(
            sqlx::query_scalar("SELECT handled_by FROM listing.offer WHERE listing_id = $1")
                .bind(listing)
                .fetch_optional(&self.stage.admin)
                .await?,
        )
    }

    async fn proposals(&self) -> TestResult<i64> {
        Ok(sqlx::query_scalar("SELECT count(*) FROM listing.proposal")
            .fetch_one(&self.stage.admin)
            .await?)
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_office_shares_a_listing_until_it_says_otherwise_or_makes_it_private() -> TestResult {
    run_in_production_database("listing_shared", |admin| async move {
        let market = Market::new(admin).await?;
        let (stage, broker) = (&market.stage, market.broker);
        let listing = stage.shown(broker, market.office, &land()).await?;
        let uri = format!("/v1/listings/{listing}");
        let before = stage.get(As::Guest, &uri).await?.ok()?["listing"].take();
        assert_eq!(market.offered(listing).await?, None);

        for _ in 0..2 {
            let agreed = market.agree(broker, listing, true).await?.ok()?;
            assert_eq!(agreed["state"]["co_brokerage"], true);
        }
        assert_eq!(market.offered(listing).await?.as_deref(), Some("co_broker"));
        assert_eq!(
            stage.version(listing).await?,
            3,
            "said twice is one version"
        );
        // Nothing else of it changed, and no one else is told.
        let after = stage.get(As::Guest, &uri).await?.ok()?;
        assert!(!after.to_string().contains("co_brokerage"), "{after}");
        assert_eq!(after["listing"]["updated_at"], before["updated_at"]);

        // An edit keeps it; one that makes the listing private ends it, and it does not come back by itself.
        let cheaper = land_but(&json!({ "sale_price_krw": 900 }));
        stage.edit(broker, listing, &cheaper).await?.ok()?;
        assert_eq!(market.shared(listing).await?, true);
        let private = land_but(&json!({ "visibility": "private" }));
        stage.edit(broker, listing, &private).await?.ok()?;
        assert_eq!(market.shared(listing).await?, false);
        assert_eq!(
            market.agree(broker, listing, true).await?.refused(),
            (409, "kept_private")
        );
        stage.edit(broker, listing, &land()).await?.ok()?;
        assert_eq!(market.shared(listing).await?, false);

        // What it agreed to while its office was open it may end once it is not.
        market.agree(broker, listing, true).await?.ok()?;
        stage.stands(market.office, "paused").await?;
        market.agree(broker, listing, false).await?.ok()?;
        assert_eq!(
            market.agree(broker, listing, true).await?.refused(),
            (403, "organization_not_open")
        );
        let said = stage.audited().await?;
        let times = said
            .iter()
            .filter(|one| *one == "listing.co_broker")
            .count();
        assert_eq!(times, 3);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn only_what_an_office_has_out_for_others_is_shared() -> TestResult {
    run_in_production_database("listing_not_shared", |admin| async move {
        let market = Market::new(admin).await?;
        let stage = &market.stage;
        let owner = stage.member().await?;
        let firm = stage.business(&[owner]).await?;
        let direct = stage.shown(owner, firm, &land()).await?;
        let platforms = stage.shown(market.agent, market.platform, &land()).await?;
        let draft = stage.draft(market.broker, market.office, &land()).await?;
        let sold = stage.shown(market.broker, market.office, &land()).await?;
        let close = json!({ "reason": "sold" });
        stage
            .step(market.broker, sold, "close", Some(&close))
            .await?
            .ok()?;
        for (who, listing, why) in [
            (owner, direct, "not_an_offices"),
            (market.agent, platforms, "the_brokerages"),
            (market.broker, draft, "not_published"),
            (market.broker, sold, "not_published"),
        ] {
            let refused = market.agree(who, listing, true).await?;
            assert_eq!(refused.refused(), (409, why));
        }
        let anothers = market.agree(owner, draft, true).await?;
        assert_eq!(anothers.status, StatusCode::NOT_FOUND);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_office_proposes_its_own_listing_for_a_buyer_it_was_told_of_and_learns_no_more(
) -> TestResult {
    run_in_production_database("listing_proposed", |admin| async move {
        let market = Market::new(admin).await?;
        let (stage, broker) = (&market.stage, market.broker);
        let other = stage.member().await?;
        let elsewhere = stage.office(&[(other, "representative")]).await?;
        let (request, leads) = stage
            .told_of(market.buyer, &[market.office, elsewhere])
            .await?;
        let (lead, others) = (leads[0], leads[1]);
        let listing = stage.shown(broker, market.office, &land()).await?;

        // Another office's lead is none, and nothing of a proposal that is refused stays.
        for not_theirs in [others, request, Uuid::now_v7()] {
            assert_eq!(
                market.propose(broker, listing, not_theirs).await?.refused(),
                (404, "no_such_lead")
            );
        }
        assert_eq!(market.shared(listing).await?, false);
        let mut rent =
            land_but(&json!({ "deal_type": "lease", "deposit_krw": 1, "monthly_rent_krw": 1 }));
        rent.as_object_mut()
            .ok_or("no fields")?
            .remove("sale_price_krw");
        let to_let = stage.shown(broker, market.office, &rent).await?;
        assert_eq!(
            market.propose(broker, to_let, lead).await?.refused(),
            (409, "not_for_sale")
        );

        let proposed = market.propose(broker, listing, lead).await?.ok()?;
        assert_eq!(proposed["state"]["co_brokerage"], true);
        market.propose(broker, listing, lead).await?.ok()?;
        assert_eq!(market.proposals().await?, 1);
        assert_eq!(market.offered(listing).await?.as_deref(), Some("co_broker"));
        // Nor does its answer, or what is on record of it, name the buyer or the request.
        let record: String = sqlx::query_scalar(
            "SELECT string_agg(row_to_json(e)::text, '') FROM listing.audit_event e WHERE action = 'listing.co_broker'",
        )
        .fetch_one(&stage.admin)
        .await?;
        for id in [request, market.buyer] {
            assert!(!format!("{proposed}{record}").contains(&id.to_string()));
        }

        // The request is over: no more is proposed for it. Once it is erased, what was proposed goes with it.
        let end = "UPDATE member.deal_request SET status = 'ended', end_reason = 'withdrawn', ended_at = now() WHERE request_id = $1";
        sqlx::query(end).bind(request).execute(&stage.admin).await?;
        let second = stage.shown(broker, market.office, &land()).await?;
        assert_eq!(
            market.propose(broker, second, lead).await?.refused(),
            (409, "request_ended")
        );
        sqlx::query("DELETE FROM member.deal_request WHERE request_id = $1")
            .bind(request)
            .execute(&stage.admin)
            .await?;
        assert_eq!(market.proposals().await?, 0);
        assert_eq!(market.shared(listing).await?, true, "the listing is as it was");
        Ok(())
    })
    .await
}
