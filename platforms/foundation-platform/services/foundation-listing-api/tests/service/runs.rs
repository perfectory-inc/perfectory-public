//! The daily runs, each as its own login, and what no login of the listing side may do.

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_listing_api::{
    erase::{erase_owners, photos_leaving, photos_left, Erased, EXPIRES, REPORTS_EXPIRE},
    fields::Contract,
    visible,
    wind_up::{preview, wind_up, WoundUp},
};
use serde_json::{json, Value};
use uuid::Uuid;

use crate::stage::{land, land_but, As, Stage, ERASER, HOLDER, LISTING, OTHER_PNU};

/// The days one who left may come back.
const DAYS: u16 = 30;

/// The erasure run's `--keep`: the retention contract's days.
fn keep() -> Vec<(String, u16)> {
    vec![(EXPIRES.to_owned(), 183), (REPORTS_EXPIRE.to_owned(), 1095)]
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_closed_or_left_half_written_past_its_period_leaves_whole() -> TestResult {
    run_in_production_database("listing_past_retention", |admin| async move {
        let stage = Stage::new(admin).await?;
        let pool = login(&stage.admin, ERASER).await?;
        let contract = Contract::load()?;
        let (owner, broker) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        let office = stage.office(&[(broker, "broker")]).await?;
        let photo = |hex: char| {
            format!(
                "media/listing-photo/sha256/{}.jpg",
                hex.to_string().repeat(64)
            )
        };
        let sold = json!({ "reason": "sold" });

        // Long ago one was closed, one closed and begun to be put out again, and one never put out: they leave. One that
        // is out stays, and so does one that waits for staff.
        let closed = stage
            .shown(
                broker,
                office,
                &land_but(&json!({ "photos": [photo('a'), photo('b')] })),
            )
            .await?;
        let again = stage.shown(broker, office, &land()).await?;
        for listing in [closed, again] {
            stage
                .step(broker, listing, "close", Some(&sold))
                .await?
                .ok()?;
        }
        stage.edit(broker, again, &land()).await?.ok()?;
        stage.draft(broker, office, &land()).await?;
        let out = stage.shown(broker, office, &land()).await?;
        let waits = stage.draft(owner, firm, &land()).await?;
        stage.step(owner, waits, "submit", None).await?.ok()?;
        sqlx::query("UPDATE listing.listing_version SET recorded_at = now() - interval '200 days'")
            .execute(&stage.admin)
            .await?;
        // Today one more was closed, which keeps the photo it shares with the first, and one more begun.
        let shares = stage
            .shown(
                broker,
                office,
                &land_but(&json!({ "photos": [photo('b')] })),
            )
            .await?;
        stage
            .step(broker, shares, "close", Some(&sold))
            .await?
            .ok()?;
        let begun = stage.draft(broker, office, &land()).await?;
        sqlx::query("UPDATE listing.photo_upload SET asked_at = now() - interval '31 days'")
            .execute(&stage.admin)
            .await?;
        let ended = Erased {
            listings_expired: 3,
            ..Erased::default()
        };
        assert_eq!(erase_owners(&pool, &contract, &[], &keep()).await?, ended);
        assert_eq!(
            erase_owners(&pool, &contract, &[], &keep()).await?,
            Erased::default()
        );
        let leaving = photos_leaving(&pool).await?;
        assert_eq!(leaving, [photo('a')], "the shared photo stays");
        assert_eq!(photos_left(&pool, &leaving).await?, 1);
        assert_eq!(photos_leaving(&pool).await?, Vec::<String>::new());
        for table in ["listing", "listing_version"] {
            let left: Vec<Uuid> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "SELECT DISTINCT listing_id FROM listing.{table} ORDER BY listing_id"
            )))
            .fetch_all(&stage.admin)
            .await?;
            assert_eq!(left, [out, waits, shares, begun], "{table}");
        }
        Ok(())
    })
    .await
}

/// What an office or business closed for good had ends with it, once; one that only paused is left as it is.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_listings_of_a_closed_organization_end_with_it() -> TestResult {
    run_in_production_database("listing_wind_up", |admin| async move {
        let stage = Stage::new(admin).await?;
        let pool = login(&stage.admin, HOLDER).await?;
        let contract = Contract::load()?;
        let (owner, broker) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[owner]).await?;
        let (office, resting) = (
            stage.office(&[(broker, "broker")]).await?,
            stage.office(&[(broker, "broker")]).await?,
        );
        let shown = stage.shown(owner, firm, &land()).await?;
        let moving = stage.shown(owner, firm, &land()).await?;
        let moved = land_but(&json!({ "parcels": [{ "pnu": OTHER_PNU }] }));
        stage.edit(owner, moving, &moved).await?.ok()?;
        let draft = stage.draft(broker, office, &land()).await?;
        let sold = stage.shown(broker, office, &land()).await?;
        stage.step(broker, sold, "close", Some(&json!({ "reason": "sold" }))).await?.ok()?;
        let rests = stage.shown(broker, resting, &land()).await?;
        assert_eq!(wind_up(&pool, &contract, DAYS).await?, WoundUp::default());

        // The member service's preview would close the firm and stop the other: its listings end and are seen no more, and
        // nothing of it is kept.
        let kept = "SELECT string_agg(l::text, ',' ORDER BY listing_id) || (SELECT count(*) FROM listing.listing_version) \
                        || '/' || (SELECT count(*) FROM audit.event) || '/' || (SELECT count(*) FROM listing.validity_notice) \
                    FROM listing.listing l";
        let before: String = sqlx::query_scalar(kept).fetch_one(&stage.admin).await?;
        let would = preview(&pool, &contract, DAYS, (&[firm], &[resting])).await?;
        assert_eq!(would.organizations, [(firm, 2), (resting, 1)].into());
        assert_eq!(serde_json::to_value(&would)?["closed"], 2);
        let after: String = sqlx::query_scalar(kept).fetch_one(&stage.admin).await?;
        assert_eq!(after, before);

        stage.stands(resting, "paused").await?;
        for closed in [firm, office] {
            stage.stands(closed, "closed").await?;
        }
        assert_eq!(wind_up(&pool, &contract, DAYS).await?, WoundUp { released: 0, closed: 3 });
        assert_eq!(wind_up(&pool, &contract, DAYS).await?, WoundUp::default());
        for ended in [shown, moving, draft] {
            let (publication, revision, reason) = stage.state(ended).await?;
            assert_eq!((publication.as_str(), revision.as_str()), ("closed", "none"));
            assert_eq!(reason.as_deref(), Some("organization_closed"));
        }
        assert_eq!(stage.state(sold).await?.2.as_deref(), Some("sold"), "it ended before");
        assert_eq!(stage.state(rests).await?.0, "published");
        // What the move under review said was never out, and ends as the version that was.
        let last: Value = sqlx::query_scalar("SELECT body FROM listing.listing_version WHERE listing_id = $1 ORDER BY version DESC LIMIT 1")
            .bind(moving)
            .fetch_one(&stage.admin)
            .await?;
        assert_ne!(last["parcels"][0]["pnu"], OTHER_PNU);
        let actions = stage.audited().await?;
        assert_eq!(actions[actions.len() - 3..], ["listing.wind_up"; 3]);
        Ok(())
    })
    .await
}

/// A listing is its organization's: seen while someone is in it, whoever wrote it, and over once no one has been for as
/// long as one who left may come back.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_business_no_one_is_left_in_keeps_its_listings_until_they_can_not_come_back() -> TestResult
{
    run_in_production_database("listing_empty_business", |admin| async move {
        let stage = Stage::new(admin).await?;
        let pool = login(&stage.admin, HOLDER).await?;
        let contract = Contract::load()?;
        let (leaving, staying, alone, resigning) =
            (stage.member().await?, stage.member().await?, stage.member().await?, stage.member().await?);
        let firm = stage.business(&[leaving, staying]).await?;
        let own = stage.business(&[alone]).await?;
        let left = stage.business(&[resigning]).await?;
        let shared = stage.shown(leaving, firm, &land()).await?;
        let only = stage.shown(alone, own, &land()).await?;
        let resigned = stage.shown(resigning, left, &land()).await?;
        // An organization is no younger than those who were in it.
        sqlx::query("UPDATE member.organization SET recorded_at = now() - interval '1 year'").execute(&stage.admin).await?;

        for member in [leaving, alone] {
            stage.leaves(member, Some(29)).await?;
        }
        stage.resigns(resigning, left).await?;
        assert_eq!(wind_up(&pool, &contract, DAYS).await?, WoundUp::default());
        for (listing, seen) in [(shared, true), (only, false), (resigned, false)] {
            assert_eq!(stage.sees(As::Guest, listing).await?, seen);
            assert_eq!(stage.state(listing).await?.0, "published");
        }
        assert!(stage.sees(As::Member(staying), shared).await?);

        stage.leaves(alone, None).await?;
        assert!(stage.sees(As::Guest, only).await?, "it is as it was");

        stage.leaves(alone, Some(31)).await?;
        sqlx::query("UPDATE member.membership_version SET recorded_at = now() - interval '31 days' WHERE NOT active")
            .execute(&stage.admin)
            .await?;
        assert_eq!(wind_up(&pool, &contract, DAYS).await?, WoundUp { released: 0, closed: 2 });
        for listing in [only, resigned] {
            assert_eq!(stage.state(listing).await?.2.as_deref(), Some("organization_closed"));
        }
        assert!(stage.sees(As::Guest, shared).await?);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn erasure_lets_an_organization_have_a_members_listings_and_ends_those_of_none() -> TestResult
{
    run_in_production_database("listing_erase_owner", |admin| async move {
        let stage = Stage::new(admin).await?;
        let pool = login(&stage.admin, ERASER).await?;
        let contract = Contract::load()?;
        let (leaving, staying) = (stage.member().await?, stage.member().await?);
        let (agent, chief) = (stage.member().await?, stage.member().await?);
        let firm = stage.business(&[leaving, staying]).await?;
        let office = stage.office(&[(agent, "broker"), (chief, "representative")]).await?;
        let draft = stage.draft(leaving, firm, &land()).await?;
        let shown = stage.shown(leaving, firm, &land()).await?;
        let sold = stage.shown(leaving, firm, &land()).await?;
        stage.step(leaving, sold, "close", Some(&json!({ "reason": "sold" }))).await?.ok()?;
        let others = stage.draft(staying, firm, &land()).await?;
        let offices = stage.shown(agent, office, &land()).await?;
        // One from before anyone said whose it is.
        let old = stage.shown(leaving, firm, &land()).await?;
        for table in ["listing", "listing_version"] {
            sqlx::query(sqlx::AssertSqlSafe(format!("UPDATE listing.{table} SET organization_id = NULL, organization_kind = NULL WHERE listing_id = $1")))
                .bind(old)
                .execute(&stage.admin)
                .await?;
        }
        // Written under an older contract: the program's version keeps it.
        let older = format!("{}#older", contract.id);
        sqlx::query("UPDATE listing.listing_version SET contract = $1").bind(&older).execute(&stage.admin).await?;

        let first = Erased { owners: 2, listings_closed: 1, listings_handed_over: 4, ..Erased::default() };
        assert_eq!(erase_owners(&pool, &contract, &[leaving, agent, leaving], &keep()).await?, first);
        let again = Erased { owners: 1, already_closed: 1, ..Erased::default() };
        assert_eq!(erase_owners(&pool, &contract, &[leaving], &keep()).await?, again);
        for (listing, publication, reason) in [
            (draft, "unpublished", None),
            (shown, "published", None),
            (sold, "closed", Some("sold")),
            (others, "unpublished", None),
            (offices, "published", None),
            (old, "closed", Some("member_left")),
        ] {
            let now = stage.state(listing).await?;
            assert_eq!((now.0.as_str(), now.2.as_deref()), (publication, reason));
        }
        // What is written of them names no one, and what was seen is seen.
        let named: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM listing.listing_version v JOIN listing.listing l USING (listing_id, version) \
              WHERE listing_id = ANY ($1) AND (l.owner_member_id, v.owner_member_id, v.written_by) IS DISTINCT FROM (NULL, NULL, NULL)",
        )
        .bind(vec![draft, shown, sold, offices])
        .fetch_one(&stage.admin)
        .await?;
        assert_eq!(named, 0);
        for listing in [shown, offices] {
            assert!(stage.sees(As::Guest, listing).await?);
        }
        let kept: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM listing.listing_version WHERE action IN ('erase', 'hand_over') AND contract = $1",
        )
        .bind(&older)
        .fetch_one(&stage.admin)
        .await?;
        assert_eq!(kept, 5);

        // On record by ids and words of ours alone, and by no member.
        let events: Vec<(String, String, Value)> = sqlx::query_as(
            "SELECT action, actor_kind, after FROM audit.event WHERE source = 'erasure' ORDER BY event_id",
        )
        .fetch_all(&stage.admin)
        .await?;
        assert_eq!(events.len(), 5);
        for (action, kind, after) in events {
            assert!(["listing.erase", "listing.hand_over"].contains(&action.as_str()), "{action}");
            assert_eq!(kind, "system");
            let said: Vec<&String> = after.as_object().ok_or("no object")?.keys().collect();
            assert_eq!(
                said,
                ["closed_reason", "organization_id", "publication", "revision", "version", "written_as", "written_by"]
            );
            assert_eq!((&after["written_by"], &after["written_as"]), (&Value::Null, &json!("system")));
        }
        Ok(())
    })
    .await
}

/// A program's login writes the end of the listings that are its to end, or an organization's listing let go, and nothing
/// else.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_programs_login_writes_nothing_but_its_own_end() -> TestResult {
    run_in_production_database("listing_programs", |admin| async move {
        let stage = Stage::new(admin).await?;
        let owner = stage.member().await?;
        let firm = stage.business(&[owner]).await?;
        let listing = stage.shown(owner, firm, &land()).await?;
        let next = |publication: &str, reason: Option<&str>, price: Option<i64>| {
            let sql = "INSERT INTO listing.listing_version (listing_id, version, publication, revision, closed_reason, \
                     organization_id, organization_kind, owner_member_id, contract, body, published_at, updated_at, written_as, action) \
                 SELECT listing_id, version + 1, $2, 'none', $3, organization_id, organization_kind, owner_member_id, contract, \
                        CASE WHEN $4::bigint IS NULL THEN body ELSE jsonb_set(body, '{sale_price_krw}', to_jsonb($4::bigint)) END, \
                        published_at, now(), 'system', 'x' \
                   FROM listing.listing_version WHERE listing_id = $1 ORDER BY version DESC LIMIT 1";
            sqlx::query(sql).bind(listing).bind(publication.to_owned()).bind(reason.map(str::to_owned)).bind(price)
        };
        for (role, own) in [(ERASER, "member_left"), (HOLDER, "organization_closed")] {
            let pool = login(&stage.admin, role).await?;
            for refused in [
                next("published", None, None),
                next("published", None, Some(1)),
                next("closed", Some("sold"), None),
                next("closed", Some(own), Some(1)),
            ] {
                assert_eq!(code(&refused.execute(&pool).await.map(drop)).as_deref(), Some("42501"), "{role}");
            }
            let mut tx = pool.begin().await?;
            let ends = next("closed", Some(own), None).execute(&mut *tx).await.map(drop);
            let expected = (role == ERASER).then_some("42501");
            assert_eq!(code(&ends).as_deref(), expected, "an organization's is the standing run's to end");
            tx.rollback().await?;
        }
        Ok(())
    })
    .await
}

/// The database's code for why it refused.
pub fn code(answer: &sqlx::Result<()>) -> Option<String> {
    let refused = answer.as_ref().err()?.as_database_error()?;
    refused.code().map(Into::into)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn no_listing_role_rewrites_or_deletes_a_version_or_reads_a_person() -> TestResult {
    run_in_production_database("listing_refused", |admin| async move {
        for role in [LISTING, ERASER, HOLDER] {
            let pool = login(&admin, role).await?;
            for statement in [
                "UPDATE listing.listing_version SET revision = 'draft'",
                "DELETE FROM listing.listing_version",
                "DELETE FROM listing.listing",
                "DELETE FROM audit.event",
                "UPDATE listing.staff_act SET reason = NULL",
                "DELETE FROM listing.staff_act",
                "DELETE FROM listing.listing_report",
                "UPDATE listing.photo_upload SET asked_at = now()",
                "DELETE FROM listing.photo_upload",
                "INSERT INTO listing.photo_leaving VALUES ('a photo')",
                "SELECT FROM member.contact_version",
                "SELECT FROM member.identity_verification",
                "SELECT registration_number FROM member.organization",
                "SELECT said FROM member.organization",
                "SELECT FROM member.deal_request",
            ] {
                let refused = sqlx::query(statement).execute(&pool).await.map(drop);
                assert_eq!(
                    code(&refused).as_deref(),
                    Some("42501"),
                    "{role}: {statement}: {refused:?}"
                );
            }
        }
        Ok(())
    })
    .await
}

/// Whether an office is open stands in its own row: a count over the whole country reads no row of the roster.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn whether_a_listing_is_out_is_asked_of_no_roster() -> TestResult {
    run_in_production_database("listing_out_plan", |admin| async move {
        for out in [visible::OUT, visible::OUT_ONE_BY_ONE, visible::OUT_OF_NEAR] {
            let plan: Vec<String> = sqlx::query_scalar(sqlx::AssertSqlSafe(format!(
                "EXPLAIN WITH near AS (SELECT {} FROM listing.listing l) SELECT count(*) FROM near l WHERE {out}",
                visible::SAID
            )))
            .fetch_all(&admin)
            .await?;
            let plan = plan.join("\n");
            assert!(plan.contains("organization"), "{plan}");
            assert!(!plan.contains("roster") && !plan.contains("real_estate_broker"), "{plan}");
        }
        Ok(())
    })
    .await
}
