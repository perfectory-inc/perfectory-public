//! What a member hears of listings, read from the listing service's news of them. A review tells its owner. A report's
//! decision tells its reporter and, unless it dismisses, the listing's owner, each what came of it; never who reported,
//! never one who left, and a second look adds none. A listing with no owner who is still a member tells its office's 대표,
//! or with none its longest-standing 소속 공인중개사, never an 중개보조원. News committed late is told all the same.

mod shared;

use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{
    membership::Role::{self, Assistant, Broker, Representative},
    organization::Kind,
    schema, tell_listing_news, Queries,
};
use serde_json::json;
use shared::rows::{listing, organization, place, told_in_other_words, told_now};
use sqlx::PgPool;
use uuid::Uuid;

/// A synthetic member with a contact of placeholder bytes, left when `left`.
async fn member(pool: &PgPool, sub: &str, left: bool) -> TestResult<Uuid> {
    let (member_id, contact_id) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(sub)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, phone_lookup)
         VALUES ($1, 1, $2, $3, $3, $3, 'lookup:01000000000')",
    )
    .bind(contact_id)
    .bind(member_id)
    .bind(b"sealed".to_vec())
    .execute(pool)
    .await?;
    for (version, left_at) in [(1, false), (2, true)]
        .into_iter()
        .filter(|(_, l)| !*l || left)
    {
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at)
             VALUES ($1, $2, 'person', $3, CASE WHEN $4 THEN now() END)",
        )
        .bind(member_id)
        .bind(version)
        .bind(contact_id)
        .bind(left_at)
        .execute(pool)
        .await?;
    }
    Ok(member_id)
}

/// A listing's id that spells `name`.
fn id(name: &str) -> Uuid {
    Uuid::from_u128(
        name.bytes()
            .fold(0, |id, byte| (id << 8) | u128::from(byte)),
    )
}

/// A report on the listing `name` spells, decided: the decision, and whether it closed the listing.
async fn report_decided(
    pool: &PgPool,
    (name, decision, listing_closed): (&str, &str, bool),
    reporter: Uuid,
    owner: Option<Uuid>,
    office: Option<Uuid>,
) -> TestResult {
    sqlx::query(
        "WITH report AS (INSERT INTO listing.listing_report (report_id, listing_id, listing_version, reporter_member_id, \
                 owner_member_id, organization_id, reason) VALUES ($1, $2, 1, $3, $4, $5, 'wrong_price')), \
             told AS (INSERT INTO listing.audit_event (event_id, occurred_at, source, source_event_id, action, operation, actor_kind, \
                 actor_subject, actor_verified, object_type, object_id, after, reason, result) \
                 SELECT $1, now(), 'listing', $1::text, 'listing_report.decide', 'modify', 'staff', 'staff', true, 'listing_report', \
                     $1::text, '{\"told_lister\": true}', '사진이 다른 곳입니다', 'success' WHERE $6 = 'restrict') \
         INSERT INTO listing.listing_report_decision (report_id, decision, listing_closed, restrict_until, reasons, decided_by) \
         VALUES ($1, $6, $7, CASE WHEN $6 = 'restrict' THEN '2099-01-01T00:00:00Z'::timestamptz END, \
             CASE WHEN $6 = 'restrict' THEN ARRAY['already_traded', 'other'] END, 'staff')",
    )
    .bind(Uuid::now_v7())
    .bind(id(name))
    .bind(reporter)
    .bind(owner)
    .bind(office)
    .bind(decision)
    .bind(listing_closed)
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_reports_decision_tells_its_reporter_and_unless_dismissed_the_listings_owner(
) -> TestResult {
    run_in_production_database("member_report_news", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let reporter = member(&admin, "synthetic-sub-reporter", false).await?;
        let owner = member(&admin, "synthetic-sub-owner", false).await?;
        let left = member(&admin, "synthetic-sub-left", true).await?;
        for decision in ["dismiss", "take_down", "warn", "restrict"] {
            report_decided(&admin, (decision, decision, decision == "take_down"), reporter, Some(owner), None).await?;
        }
        // An owner who left, and a listing that named no owner, tell only the reporter.
        report_decided(&admin, ("take_down", "take_down", true), reporter, Some(left), None).await?;
        report_decided(&admin, ("warn", "warn", false), reporter, None, None).await?;
        // The one report whose listing is still there.
        listing(&admin, id("warn"), (1, "published", "none"), (owner, None), 0).await?;

        assert_eq!(told_now(&pool).await?, 9);
        assert_eq!(told_now(&pool).await?, 0, "a second look adds none");
        let told = |member: Uuid| {
            let admin = admin.clone();
            async move {
                sqlx::query_as::<_, (String, String, Option<Uuid>)>(
                    "SELECT kind, target_id, actor_member_id FROM member.notification WHERE member_id = $1 \
                     ORDER BY kind, target_id",
                )
                .bind(member)
                .fetch_all(&admin)
                .await
            }
        };
        assert_eq!(told(reporter).await?.len(), 6, "the reporter hears every decision");
        assert!(told(reporter).await?.iter().all(|(kind, _, actor)| kind == "listing_report_decided" && actor.is_none()));
        let to_owner: Vec<(String, String, Option<Uuid>)> = told(owner).await?;
        assert_eq!(
            to_owner,
            vec![
                ("listing_taken_down".to_owned(), id("take_down").to_string(), None),
                ("listing_warned".to_owned(), id("warn").to_string(), None),
                ("posting_restricted".to_owned(), id("restrict").to_string(), None),
            ],
            "never a dismissal, never who reported"
        );
        assert!(told(left).await?.is_empty());
        // Each hears what came of it: the reporter the outcome, the owner why and until when.
        let details = |member: Uuid| {
            let admin = admin.clone();
            async move {
                sqlx::query_scalar::<_, serde_json::Value>(
                    "SELECT jsonb_object_agg(target_id, detail) FROM member.notification WHERE member_id = $1",
                )
                .bind(member)
                .fetch_one(&admin)
                .await
            }
        };
        assert_eq!(
            details(reporter).await?,
            json!({id("dismiss").to_string(): {"outcome": "no_problem"}, id("take_down").to_string(): {"outcome": "taken_down"},
                   id("warn").to_string(): {"outcome": "acted", "category": "warehouse", "address": "가동리 603"}, id("restrict").to_string(): {"outcome": "acted"}})
        );
        let heard = details(owner).await?;
        assert_eq!(heard[id("take_down").to_string()], json!({"reason": "wrong_price"}));
        assert_eq!(
            heard[id("warn").to_string()],
            json!({"reason": "wrong_price", "category": "warehouse", "address": "가동리 603"})
        );
        // A restriction says what staff found and wrote, not what was reported, and no other decision says any.
        let restricted = &heard[id("restrict").to_string()];
        assert!(restricted["until"].as_str().is_some_and(|until| until.starts_with("2099-01-01")));
        assert_eq!((&restricted["reasons"], restricted.get("reason")), (&json!(["already_traded", "other"]), None));
        assert_eq!(restricted["told"], "사진이 다른 곳입니다");

        // A take-down that found the listing closed already took nothing down: only its reporter hears of it.
        // One reported at one land and moved to another since: neither land's address is told of it.
        listing(&admin, id("already_down"), (1, "published", "none"), (owner, None), 0).await?;
        sqlx::query("UPDATE listing.listing SET place_id = 'place-2' WHERE listing_id = $1")
            .bind(id("already_down"))
            .execute(&admin)
            .await?;
        report_decided(&admin, ("already_down", "take_down", false), reporter, Some(owner), None).await?;
        assert_eq!(told_now(&pool).await?, 1);
        assert_eq!(
            details(reporter).await?[id("already_down").to_string()],
            json!({"outcome": "already_down", "category": "warehouse"})
        );
        assert_eq!(told(owner).await?.len(), 3);
        let already_down: i64 = sqlx::query_scalar("SELECT count(*) FROM member.notification WHERE detail->>'outcome' = 'already_down'")
            .fetch_one(&admin)
            .await?;
        assert_eq!(already_down, 1);
        assert!(told_in_other_words(&admin).await?.is_empty());
        Ok(())
    })
    .await
}

/// An office of `staff`, each joining in turn with their role, all active.
async fn office(pool: &PgPool, number: &str, staff: &[(Uuid, Role)]) -> TestResult<Uuid> {
    let organization_id = organization(pool, Kind::Brokerage, number).await?;
    for (member_id, role) in staff {
        place(pool, organization_id, *member_id, *role, "staff").await?;
    }
    Ok(organization_id)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_decision_on_a_listing_with_no_owner_tells_its_offices_representative_or_longest_broker(
) -> TestResult {
    run_in_production_database("member_report_news_office", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let reporter = member(&admin, "synthetic-sub-reporter", false).await?;
        let left = member(&admin, "synthetic-sub-left", true).await?;
        let mut people = Vec::new();
        for n in 0..7 {
            people.push(member(&admin, &format!("synthetic-sub-staff-{n}"), false).await?);
        }
        let [older_broker, representative, assistant, first_broker, second_broker, lone_assistant, stayed]: [Uuid; 7] =
            people.try_into().map_err(|_| "seven staff")?;
        let with_representative = office(
            &admin,
            "99999-2026-00001",
            &[(older_broker, Broker), (representative, Representative), (assistant, Assistant)],
        )
        .await?;
        let brokers_only =
            office(&admin, "99999-2026-00002", &[(assistant, Assistant), (first_broker, Broker), (second_broker, Broker)]).await?;
        let assistants_only = office(&admin, "99999-2026-00003", &[(lone_assistant, Assistant)]).await?;
        // A 대표 who left the platform is passed over for the broker.
        let rep_left = office(&admin, "99999-2026-00004", &[(left, Representative), (stayed, Broker)]).await?;

        report_decided(&admin, ("warn", "warn", false), reporter, None, Some(with_representative)).await?;
        // One who left the office and is a member still hears no more of it than one who left the platform.
        report_decided(&admin, ("take_down", "take_down", true), reporter, Some(stayed), Some(brokers_only)).await?;
        report_decided(&admin, ("assistants-only", "restrict", false), reporter, None, Some(assistants_only)).await?;
        report_decided(&admin, ("restrict", "restrict", false), reporter, None, Some(rep_left)).await?;

        // The reporter hears all four; a restriction holds the whole office, so its 중개보조원 hears that one too.
        assert_eq!(told_now(&pool).await?, 8);
        assert_eq!(told_now(&pool).await?, 0, "a second look adds none");
        let told: Vec<(Uuid, String, String)> = sqlx::query_as(
            "SELECT member_id, kind, target_id FROM member.notification WHERE member_id <> $1 ORDER BY target_id",
        )
        .bind(reporter)
        .fetch_all(&admin)
        .await?;
        assert_eq!(
            told,
            vec![
                (representative, "listing_warned".to_owned(), id("warn").to_string()),
                (stayed, "posting_restricted".to_owned(), id("restrict").to_string()),
                (first_broker, "listing_taken_down".to_owned(), id("take_down").to_string()),
                (lone_assistant, "posting_restricted".to_owned(), id("assistants-only").to_string()),
            ]
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listings_owner_hears_its_review_and_no_interest() -> TestResult {
    run_in_production_database("member_listing_news", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let queries = Queries::from_contract(&schema()?)?;
        let owner = member(&admin, "synthetic-sub-owner", false).await?;
        let fan = member(&admin, "synthetic-sub-fan", false).await?;
        let left = member(&admin, "synthetic-sub-left", true).await?;
        let [approved, rejected, edited, gone] = ["approved", "rejected", "edited", "gone"].map(id);
        for (its, owner, publication, revision) in [
            (approved, owner, "published", "none"),
            (rejected, owner, "unpublished", "rejected"),
            (gone, left, "published", "none"),
        ] {
            listing(&admin, its, (1, "unpublished", "draft"), (owner, None), 0).await?;
            listing(&admin, its, (2, "unpublished", "in_review"), (owner, None), 0).await?;
            listing(&admin, its, (3, publication, revision), (owner, None), 0).await?;
        }
        // A published listing edited and rejected again: the version before stays shown.
        for (version, revision) in [(4, "draft"), (5, "in_review"), (6, "rejected")] {
            listing(&admin, approved, (version, "published", revision), (owner, None), 0).await?;
        }
        // Published, then closed by its owner: no review in between, nothing to tell of the closing.
        listing(&admin, edited, (1, "published", "none"), (owner, None), 0).await?;
        listing(&admin, edited, (2, "closed", "none"), (owner, None), 0).await?;

        assert_eq!(told_now(&pool).await?, 3);
        assert_eq!(
            told_now(&pool).await?,
            0,
            "a second look adds none"
        );
        let told: Vec<(String, String, serde_json::Value)> = sqlx::query_as(
            "SELECT kind, target_id, detail FROM member.notification WHERE member_id = $1 ORDER BY kind, target_id",
        )
        .bind(owner)
        .fetch_all(&admin)
        .await?;
        assert_eq!(
            told,
            vec![
                (
                    "listing_approved".to_owned(),
                    approved.to_string(),
                    json!({"visibility": "private", "category": "warehouse", "address": "가동리 603"})
                ),
                (
                    "listing_rejected".to_owned(),
                    approved.to_string(),
                    json!({"still_shown": true, "category": "warehouse", "address": "가동리 603"})
                ),
                (
                    "listing_rejected".to_owned(),
                    rejected.to_string(),
                    json!({"still_shown": false, "category": "warehouse", "address": "가동리 603"})
                )
            ]
        );

        // An interest tells no one: who is interested, or how many, is never the owner's to hear (owner 2026-12-02).
        queries
            .take_interest(&pool, fan, "listing", &approved.to_string())
            .await?;
        let notifications: i64 = sqlx::query_scalar("SELECT count(*) FROM member.notification")
            .fetch_one(&admin)
            .await?;
        assert_eq!(notifications, 3);
        assert!(told_in_other_words(&admin).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_review_numbered_first_and_committed_last_is_not_passed_over() -> TestResult {
    run_in_production_database("member_late_news", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let owner = member(&admin, "synthetic-sub-owner", false).await?;
        let (late, soon) = (id("late"), id("soon"));
        for its in [late, soon] {
            listing(
                &admin,
                its,
                (1, "unpublished", "in_review"),
                (owner, None),
                0,
            )
            .await?;
        }
        let mut open = admin.begin().await?;
        listing(&mut *open, late, (2, "published", "none"), (owner, None), 0).await?;
        listing(&admin, soon, (2, "published", "none"), (owner, None), 0).await?;
        assert_eq!(
            tell_listing_news(&pool).await?,
            0,
            "the later one waits with it"
        );
        open.commit().await?;
        assert_eq!(told_now(&pool).await?, 2);
        Ok(())
    })
    .await
}

/// A store moved to another server counts its transactions anew: news it would pass over in silence is an error instead.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_cursor_past_every_transaction_of_the_server_is_refused() -> TestResult {
    run_in_production_database("member_moved_news", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        tell_listing_news(&pool).await?;
        sqlx::query(
            "UPDATE member.listing_news SET read_to = (pg_snapshot_xmax(pg_current_snapshot())::text::bigint + 1000000)::text::xid8",
        )
        .execute(&admin)
        .await?;
        assert!(tell_listing_news(&pool).await.is_err());
        Ok(())
    })
    .await
}

/// Who answers for an owner's listing hears that the brokerage has it and that it is theirs again; the brokerage, and a
/// contract written again, are told nothing.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_owner_hears_that_the_brokerage_has_their_listing_and_that_it_is_back() -> TestResult {
    run_in_production_database("member_entrust_news", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let owner = member(&admin, "synthetic-sub-owner", false).await?;
        let broker = member(&admin, "synthetic-sub-broker", false).await?;
        let firm = organization(&admin, Kind::Business, "9999900001").await?;
        let office = organization(&admin, Kind::Brokerage, "99999-2099-00001").await?;
        place(&admin, firm, owner, Representative, "nts").await?;
        place(&admin, office, broker, Representative, "roster").await?;
        let sold = id("sold");
        listing(&admin, sold, (1, "published", "none"), (owner, Some(firm)), 0).await?;
        let theirs = (firm, "business", owner);
        let brokerages = (office, "brokerage", broker);
        for (version, action, revision, (organization, kind, holder)) in [
            (2, "entrust", "none", brokerages),
            (3, "entrust", "none", brokerages),
            (4, "release", "none", theirs),
            (5, "entrust", "none", brokerages),
            (6, "release", "in_review", theirs),
        ] {
            sqlx::query(
                "INSERT INTO listing.listing_version (listing_id, version, publication, revision, organization_id, \
                     organization_kind, owner_member_id, contract, body, updated_at, action) \
                 SELECT listing_id, $2, CASE $4 WHEN 'none' THEN 'published' ELSE 'unpublished' END, $4, $5, $6, $7, contract, \
                     body, now(), $3 FROM listing.listing_version WHERE listing_id = $1 AND version = 1",
            )
            .bind(sold)
            .bind(version)
            .bind(action)
            .bind(revision)
            .bind(organization)
            .bind(kind)
            .bind(holder)
            .execute(&admin)
            .await?;
        }
        assert_eq!(told_now(&pool).await?, 4);
        assert_eq!(told_now(&pool).await?, 0, "a second look adds none");
        let told: Vec<(Uuid, String, serde_json::Value)> = sqlx::query_as(
            "SELECT member_id, kind, detail FROM member.notification ORDER BY kind, detail->'still_shown'",
        )
        .fetch_all(&admin)
        .await?;
        let which = json!({"category": "warehouse", "address": "가동리 603"});
        let shown = |still_shown: bool| {
            json!({"category": "warehouse", "address": "가동리 603", "still_shown": still_shown})
        };
        let mut waits = shown(false);
        waits["in_review"] = json!(true);
        let expected = [
            ("listing_entrusted", which.clone()),
            ("listing_entrusted", which),
            ("listing_given_back", waits),
            ("listing_given_back", shown(true)),
        ];
        assert_eq!(told, expected.map(|(kind, detail)| (owner, kind.to_owned(), detail)));
        assert!(told_in_other_words(&admin).await?.is_empty());
        Ok(())
    })
    .await
}

/// Who answers for a listing hears that staff took it down, in their words, and that it is back; whom a restriction held
/// hears that it was lifted, once and only when no other holds them.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_lister_hears_why_staff_took_a_listing_down_and_that_they_took_it_back() -> TestResult {
    run_in_production_database("member_removal_news", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let owner = member(&admin, "synthetic-sub-owner", false).await?;
        let partner = member(&admin, "synthetic-sub-partner", false).await?;
        let reporter = member(&admin, "synthetic-sub-reporter", false).await?;
        let firm = organization(&admin, Kind::Business, "9999900001").await?;
        place(&admin, firm, owner, Representative, "nts").await?;
        place(&admin, firm, partner, Representative, "nts").await?;
        let (its, holder) = (id("its"), (owner, Some(firm)));
        for (version, publication, revision, action, by) in [
            (1, "unpublished", "in_review", "submit", "business"),
            (2, "unpublished", "rejected", "reject", "staff"),
            (3, "unpublished", "in_review", "submit", "business"),
            (4, "published", "none", "approve", "staff"),
            (5, "closed", "none", "close", "staff"),
            (6, "published", "none", "restore", "staff"),
            (7, "published", "draft", "restore_draft", "staff"),
            (8, "closed", "none", "close", "business"),
            (9, "closed", "none", "take_down", "staff"),
            // Back to what its lister had ended: no news.
            (10, "closed", "none", "restore", "staff"),
        ] {
            listing(&admin, its, (version, publication, revision), holder, 0).await?;
            sqlx::query("UPDATE listing.listing_version SET action = $3, written_as = $4 WHERE listing_id = $1 AND version = $2")
                .bind(its)
                .bind(version)
                .bind(action)
                .bind(by)
                .execute(&admin)
                .await?;
            sqlx::query(
                "INSERT INTO listing.audit_event (event_id, occurred_at, source, source_event_id, action, operation, actor_kind, \
                     actor_subject, actor_verified, object_type, object_id, after, reason, result) \
                 VALUES ($1::uuid, now(), 'listing', $1::uuid::text, 'listing.' || $2, 'modify', 'staff', 'staff-1', true, 'listing', $3, \
                     jsonb_build_object('version', $4::int) || CASE $2 WHEN 'close' THEN '{\"told_lister\": true}' ELSE '{}' END::jsonb, \
                     'why ' || $4, 'success')",
            )
            .bind(Uuid::now_v7())
            .bind(action)
            .bind(its.to_string())
            .bind(version)
            .execute(&admin)
            .await?;
        }
        assert_eq!(told_now(&pool).await?, 4);
        let told: Vec<(Uuid, String, serde_json::Value)> =
            sqlx::query_as("SELECT member_id, kind, detail - 'category' - 'address' FROM member.notification ORDER BY kind")
                .fetch_all(&admin)
                .await?;
        let expected = [
            ("listing_approved", json!({"visibility": "private"})),
            ("listing_rejected", json!({"told": "why 2", "still_shown": false})),
            ("listing_removed", json!({"told": "why 5"})),
            ("listing_restored", json!({"still_shown": true})),
        ];
        assert_eq!(told, expected.map(|(kind, detail)| (owner, kind.to_owned(), detail)));

        // Two restrictions of one listing lifted together, and before that one of another's that leaves them held.
        for name in ["its", "its", "other"] {
            report_decided(&admin, (name, "restrict", false), reporter, Some(owner), Some(firm)).await?;
        }
        told_now(&pool).await?;
        let lift = "INSERT INTO listing.listing_report_undone (report_id, reason, undone_by) \
             SELECT report_id, 'mistaken', 'staff-1' FROM listing.listing_report WHERE listing_id = $1";
        sqlx::query(lift).bind(id("other")).execute(&admin).await?;
        assert_eq!(told_now(&pool).await?, 0, "held still");
        sqlx::query(lift).bind(its).execute(&admin).await?;
        assert_eq!(told_now(&pool).await?, 2);
        let mut lifted: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT member_id, target_id FROM member.notification WHERE kind = 'posting_restriction_lifted'",
        )
        .fetch_all(&admin)
        .await?;
        lifted.sort();
        let mut both = [owner, partner].map(|who| (who, its.to_string()));
        both.sort();
        assert_eq!(lifted, both, "each once");
        assert!(told_in_other_words(&admin).await?.is_empty());
        Ok(())
    })
    .await
}

/// Who answers for an owner's listing hears of each that is asked of or shown no more; everyone in an office hears once
/// how many of its own are, and who left hears nothing.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_lister_hears_that_a_listing_is_asked_of_and_an_office_how_many() -> TestResult {
    run_in_production_database("member_validity_news", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let owner = member(&admin, "synthetic-sub-owner", false).await?;
        let left = member(&admin, "synthetic-sub-left", true).await?;
        let broker = member(&admin, "synthetic-sub-broker", false).await?;
        let assistant = member(&admin, "synthetic-sub-assistant", false).await?;
        let firm = organization(&admin, Kind::Business, "9999900001").await?;
        let staff = [(broker, Representative), (assistant, Assistant), (left, Broker)];
        let its = office(&admin, "99999-2099-00001", &staff).await?;
        place(&admin, firm, owner, Representative, "nts").await?;
        for (name, holder, organization) in [
            ("direct", owner, firm),
            ("one", broker, its),
            ("two", broker, its),
        ] {
            listing(&admin, id(name), (1, "published", "none"), (holder, Some(organization)), 0).await?;
        }
        sqlx::query("UPDATE listing.listing SET organization_kind = CASE organization_id WHEN $1 THEN 'brokerage' ELSE 'business' END")
            .bind(its)
            .execute(&admin)
            .await?;
        // In one write, as the daily run's: a look between two writes would tell the office twice.
        sqlx::query("INSERT INTO listing.validity_notice (listing_id, said) VALUES ($1, 'asked'), ($2, 'asked'), ($3, 'asked'), ($1, 'lapsed')")
            .bind(id("direct"))
            .bind(id("one"))
            .bind(id("two"))
            .execute(&admin)
            .await?;
        assert_eq!(told_now(&pool).await?, 4);
        assert_eq!(told_now(&pool).await?, 0, "a second look adds none");
        let told: Vec<(Uuid, String, String, String, serde_json::Value)> = sqlx::query_as(
            "SELECT member_id, kind, target_kind, target_id, detail FROM member.notification \
             ORDER BY target_kind DESC, kind, member_id = $1 DESC",
        )
        .bind(broker)
        .fetch_all(&admin)
        .await?;
        let which = json!({"category": "warehouse", "address": "가동리 603"});
        let (direct, count) = (id("direct").to_string(), json!({"count": 2}));
        let expected = [
            (owner, "listing_asked", "listing", direct.clone(), which.clone()),
            (owner, "listing_lapsed", "listing", direct, which),
            (broker, "listing_asked", "brokerage", its.to_string(), count.clone()),
            (assistant, "listing_asked", "brokerage", its.to_string(), count),
        ];
        assert_eq!(told, expected.map(|(who, kind, of, id, detail)| (who, kind.to_owned(), of.to_owned(), id, detail)));
        assert!(told_in_other_words(&admin).await?.is_empty());
        Ok(())
    })
    .await
}
