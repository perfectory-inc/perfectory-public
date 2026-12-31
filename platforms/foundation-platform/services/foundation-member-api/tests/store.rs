//! The member's store on the migrated schema with synthetic people: a member reads their own card, a left member reads as
//! none; a sign-in signs up once. A member keeps and drops interests by adding versions, and reads, counts and marks the
//! notifications a service sends them. A contact's values are stored sealed to their column and contact, and a phone
//! beside its lookup value, by which staff find its member. A member consents to the current terms version only, and a
//! recipient sees the contacts of those whose consent to it stands. A leaving is appended once, and the erasure deletes
//! what the member left, restores a leaving a restore lost, and deletes nothing more the second time.

mod shared;

use std::{collections::BTreeSet, sync::PoisonError};

use async_trait::async_trait;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::{
    canary,
    erasure::{self, ErasureLedger, Step, Stores, Terms},
    identity,
    link::Logins,
    membership::Role,
    organization::Kind,
    papers::{Area, PaperStore as _},
    schema,
    sign_in::{Records as _, Turned},
    suspension::{self, Suspension},
    vault::Vault as _,
    Consented, MemberKind, NewConsent, NewMember, PersonalReadError, Proof, Queries, SignUp,
};
use shared::{
    rows::{self, acting},
    service::{person, sealed, verified_as as verified, TestVault},
    MemoryLedger, MemoryPapers, Shredded,
};
use sqlx::PgPool;
use uuid::Uuid;

/// A sign-in directory without the directory: each move it is asked for, in order.
#[derive(Default)]
struct Moved(std::sync::Mutex<Vec<(String, String)>>);

impl Moved {
    fn taken(&self) -> Vec<(String, String)> {
        let mut asked = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        std::mem::take(&mut *asked)
    }
}

#[async_trait]
impl Logins for Moved {
    async fn move_to(&self, from: &str, to: &str) -> anyhow::Result<()> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((from.to_owned(), to.to_owned()));
        Ok(())
    }
}

/// A sign-up's body; its verification token is the HTTP route's, and the store's call takes the person themselves.
const fn new_person() -> NewMember {
    NewMember {
        kind: MemberKind::Person,
        identity_token: String::new(),
        consents: Vec::new(),
    }
}

async fn member(pool: &PgPool, sub: &str, left: bool) -> TestResult<Uuid> {
    let email = format!("{sub}@example.com");
    let (member_id, contact_id) = (Uuid::now_v7(), Uuid::now_v7());
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(sub)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.contact_version (contact_id, version, member_id, name, email, phone, email_lookup, phone_lookup)
         VALUES ($1, 1, $2, $3, $4, $5, $6, 'lookup:01000000000')",
    )
    .bind(contact_id)
    .bind(member_id)
    .bind(sealed(member_id, "name", contact_id, "합성 회원"))
    .bind(sealed(member_id, "email", contact_id, &email))
    .bind(sealed(member_id, "phone", contact_id, "010-0000-0000"))
    .bind(format!("lookup:{email}").into_bytes())
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.member_version (member_id, version, kind, contact_id)
         VALUES ($1, 1, 'person', $2)",
    )
    .bind(member_id)
    .bind(contact_id)
    .execute(pool)
    .await?;
    if left {
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at)
             VALUES ($1, 2, 'person', $2, now())",
        )
        .bind(member_id)
        .bind(contact_id)
        .execute(pool)
        .await?;
    }
    Ok(member_id)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_reads_their_own_card_and_each_read_is_audited() -> TestResult {
    run_in_production_database("member_reads", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let queries = Queries::from_contract(&schema()?)?;
        let member_id = member(&admin, "synthetic-sub-1", false).await?;
        member(&admin, "synthetic-sub-left", true).await?;
        // Without its audit event there is no answer: a login that may not write source member reads nothing.
        assert!(matches!(
            queries.member(&admin, &TestVault, "synthetic-sub-1").await,
            Err(PersonalReadError::Audit(_))
        ));

        let me = queries
            .member(&pool, &TestVault, "synthetic-sub-1")
            .await?
            .ok_or("no member")?;
        assert_eq!(me["member_id"], member_id.to_string());
        assert_eq!(me["kind"], "person");
        assert_eq!(me["contact"]["email"], "synthetic-sub-1@example.com");
        assert_eq!(me["contact"]["name"], "합성 회원");
        assert!(queries.member(&pool, &TestVault, "synthetic-sub-left").await?.is_none());
        assert!(queries.member(&pool, &TestVault, "no-such-sub").await?.is_none());
        // One audit event for the one answer that held a person's values, naming the member, never a value.
        let audited: Vec<(String, String, String, serde_json::Value)> = sqlx::query_as(
            "SELECT action, actor_subject, object_id, after FROM audit.event WHERE source = 'member'",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(
            audited,
            vec![(
                "member.read".to_owned(),
                format!("member:{member_id}"),
                member_id.to_string(),
                serde_json::json!({ "attributes": ["contact"] }),
            )]
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_signs_up_once() -> TestResult {
    run_in_production_database("member_sign_up", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let queries = Queries::from_contract(&schema()?)?;
        let new = new_person();
        let person = person("synthetic-ci", "합성 회원");
        let ci_hmac = TestVault.identity(&person.ci).await?;
        let proof = Proof::Verified(&ci_hmac, &person);

        let me = queries
            .sign_up(&pool, &TestVault, "synthetic-sub-1", &new, proof)
            .await?
            .ok_or("no member")?;
        assert_eq!(me["kind"], "person");
        assert_eq!(me["contact"]["phone"], "01000000000");
        assert!(queries
            .sign_up(&pool, &TestVault, "synthetic-sub-1", &new, proof)
            .await?
            .is_none());
        // Stored sealed to its contact, never as written; the phone beside the value it is found by.
        let (member_id, contact_id, phone, lookup): (Uuid, Uuid, Vec<u8>, Vec<u8>) =
            sqlx::query_as(
                "SELECT member_id, contact_id, phone, phone_lookup FROM member.contact_version",
            )
            .fetch_one(&admin)
            .await?;
        assert_eq!(phone, sealed(member_id, "phone", contact_id, "01000000000"));
        assert_eq!(lookup, b"lookup:01000000000");
        // And everything the verification gave, sealed too.
        let (record_id, given): (Uuid, Vec<u8>) = sqlx::query_as(
            "SELECT record_id, given FROM member.identity_record WHERE member_id = $1",
        )
        .bind(member_id)
        .fetch_one(&admin)
        .await?;
        assert_eq!(given, sealed(member_id, "given", record_id, &person.given));
        assert_eq!(
            acting(&pool, "synthetic-sub-1")
                .await?
                .map(|(id, _)| id.to_string()),
            me["member_id"].as_str().map(str::to_owned)
        );
        assert!(acting(&pool, "no-such-sub").await?.is_none());
        let created: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit.event WHERE source = 'member' AND action = 'member.create'",
        )
        .fetch_one(&admin)
        .await?;
        assert_eq!(created, 1);
        // A synthetic member (identity.synthetic_members): no contact, and its mark alone stands in for a verification.
        let load = Proof::Synthetic("load");
        let load = queries
            .sign_up(&pool, &TestVault, "synthetic-load-1", &new, load)
            .await?;
        assert!(load
            .as_ref()
            .is_some_and(|member| member["contact"]["name"].is_null()));
        let marked = acting(&pool, "synthetic-load-1")
            .await?
            .ok_or("no member")?;
        assert_eq!(
            Some(marked.0.to_string()),
            load.and_then(|m| m["member_id"].as_str().map(str::to_owned))
        );
        assert!(marked.1);

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_keeps_interests_and_reads_their_notifications() -> TestResult {
    run_in_production_database("member_inbox", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let queries = Queries::from_contract(&schema()?)?;
        let owner = member(&admin, "synthetic-sub-owner", false).await?;
        let fan = member(&admin, "synthetic-sub-fan", false).await?;
        member(&admin, "synthetic-sub-left", true).await?;
        assert_eq!(acting(&pool, "synthetic-sub-fan").await?, Some((fan, false)));
        assert_eq!(acting(&pool, "synthetic-sub-left").await?, None);

        // Taking twice keeps one version; dropping adds an inactive one, and taking again a third.
        let (new, interest) = queries.take_interest(&pool, fan, "listing", "lst_synthetic_1").await?;
        assert!(new);
        assert_eq!(interest["target_id"], "lst_synthetic_1");
        assert!(!queries.take_interest(&pool, fan, "listing", "lst_synthetic_1").await?.0);
        queries.take_interest(&pool, fan, "parcel", "place-synthetic-1").await?;
        let held = queries.interests(&pool, fan, None).await?;
        assert_eq!(held.as_array().map(Vec::len), Some(2));
        let parcels = queries.interests(&pool, fan, Some("parcel")).await?;
        assert_eq!(parcels[0]["target_id"], "place-synthetic-1");
        queries.drop_interest(&pool, fan, "listing", "lst_synthetic_1").await?;
        queries.drop_interest(&pool, fan, "listing", "lst_synthetic_1").await?;
        assert_eq!(queries.interests(&pool, fan, Some("listing")).await?, serde_json::json!([]));
        assert!(queries.take_interest(&pool, fan, "listing", "lst_synthetic_1").await?.0);
        let versions: Vec<(i32, bool)> = sqlx::query_as(
            "SELECT version, active FROM member.interest_version WHERE target_kind = 'listing' ORDER BY version",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(versions, vec![(1, true), (2, false), (3, true)]);

        // Two parcels found to be one are one interest, by either number, and dropping it drops both.
        queries.take_interest(&pool, fan, "parcel", "place-synthetic-2").await?;
        rows::one_place(&admin, "place-synthetic-1", "place-synthetic-2").await?;
        for number in ["place-synthetic-1", "place-synthetic-2"] {
            let (new, interest) = queries.take_interest(&pool, fan, "parcel", number).await?;
            assert_eq!((new, &interest["target_id"]), (false, &serde_json::json!("place-synthetic-2")));
        }
        let parcels = queries.interests(&pool, fan, Some("parcel")).await?;
        assert_eq!(parcels.as_array().map(Vec::len), Some(1));
        queries.drop_interest(&pool, fan, "parcel", "place-synthetic-1").await?;
        assert_eq!(queries.interests(&pool, fan, Some("parcel")).await?, serde_json::json!([]));

        // Every kind the contract names is one the store keeps; one person's news about one target is kept once.
        let tell = |kind: String| {
            sqlx::query(
                "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
                 VALUES ($1, $2, $3, CASE WHEN $3 = 'conversation_message' OR $3 LIKE 'visit\\_%' \
                     THEN 'conversation' ELSE 'listing' END, $4) ON CONFLICT DO NOTHING",
            )
            .bind(Uuid::now_v7())
            .bind(owner)
            .bind(kind)
            .bind(Uuid::from_u128(1).to_string())
            .execute(&admin)
        };
        let schema = schema()?;
        let kinds = schema["$defs"]["Notification"]["properties"]["kind"]["enum"]
            .as_array()
            .ok_or("no notification kinds")?;
        for kind in kinds {
            tell(kind.as_str().ok_or("not a string")?.to_owned()).await?;
        }
        // Of a conversation that is not theirs they are shown none.
        let kept: i64 = sqlx::query_scalar("SELECT count(*) FROM member.notification WHERE member_id = $1")
            .bind(owner)
            .fetch_one(&admin)
            .await?;
        assert_eq!(kept, i64::try_from(kinds.len())?);
        let told = kept - 3;
        assert_eq!(queries.unread(&pool, owner).await?, told);
        let all = queries.notifications(&pool, owner, false, 50).await?;
        let all = all.as_array().ok_or("not a list")?;
        assert_eq!(i64::try_from(all.len())?, told);
        assert!(all[0]["read_at"].is_null());

        let first: Uuid = all[0]["notification_id"].as_str().ok_or("no id")?.parse()?;
        assert!(queries.read(&pool, owner, first).await?);
        assert!(queries.read(&pool, owner, first).await?);
        assert!(!queries.read(&pool, fan, first).await?);
        assert_eq!(queries.unread(&pool, owner).await?, told - 1);
        let unread = queries.notifications(&pool, owner, true, 50).await?;
        assert_eq!(unread.as_array().map(Vec::len).map(i64::try_from).transpose()?, Some(told - 1));
        assert_eq!(queries.read_all(&pool, owner, Some("listing_approved")).await?, 1);
        assert_eq!(i64::try_from(queries.read_all(&pool, owner, None).await?)?, kept - 2);
        assert_eq!(queries.read_all(&pool, owner, None).await?, 0);
        assert_eq!(queries.unread(&pool, owner).await?, 0);
        assert_eq!(queries.notifications(&pool, owner, false, 2).await?.as_array().map(Vec::len), Some(2));
        Ok(())
    })
    .await
}

/// An old, the current and a later third-party version, a marketing one, and two terms of service: a major old one
/// and a minor current one.
fn synthetic_terms() -> serde_json::Value {
    let third_party = |id: &str, from: &str, recipients: &[&str]| {
        let recipients: Vec<_> = recipients
            .iter()
            .map(|id| serde_json::json!({ "recipient_id": id, "name": "", "purpose": "", "items": ["연락처"], "retention": "" }))
            .collect();
        serde_json::json!({ "terms_id": id, "kind": "third_party", "title": "합성 제3자 제공", "effective_from": from,
            "major": true, "body": "합성 전문", "recipients": recipients, "refusal_right": "", "refusal_consequence": "" })
    };
    let other = |id: &str, kind: &str, from: &str, major: bool| {
        serde_json::json!({ "terms_id": id, "kind": kind, "title": "합성 판", "effective_from": from, "major": major,
            "body": "합성 전문", "recipients": [], "refusal_right": "", "refusal_consequence": "" })
    };
    serde_json::json!([
        third_party("third-party-old", "2000-01-01", &["recipient-a"]),
        third_party(
            "third-party-now",
            "2001-01-01",
            &["recipient-a", "recipient-b"]
        ),
        third_party(
            "third-party-later",
            "2999-01-01",
            &["recipient-a", "recipient-c"]
        ),
        other("marketing-now", "marketing", "2001-01-01", false),
        other("tos-old", "terms_of_service", "2000-01-01", true),
        other("tos-now", "terms_of_service", "2001-01-01", false)
    ])
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_action_asks_only_its_kinds_until_consented_and_a_minor_version_carries_the_consent(
) -> TestResult {
    run_in_production_database("member_consent_actions", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        rows::publish(&admin, &synthetic_terms()).await?;
        let queries = Queries::from_contract(&schema()?)?;
        let consenting = member(&admin, "synthetic-sub-consenting", false).await?;
        let old_only = member(&admin, "synthetic-sub-old", false).await?;
        let consent = |terms_id: &str, given: bool| NewConsent { terms_id: terms_id.to_owned(), given };
        let recorded = |answer| matches!(answer, Consented::Recorded(_));
        let open = |member, action: &'static str| {
            let queries = &queries;
            let pool = &pool;
            async move {
                let action = queries.action_terms(pool, action, Some(member)).await?.ok_or("no action")?;
                let ids = |key: &str| -> Vec<String> {
                    action[key]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|terms| terms["terms_id"].as_str().map(str::to_owned))
                        .collect()
                };
                TestResult::<(bool, Vec<String>, Vec<String>)>::Ok((
                    action["published"] == true,
                    ids("required"),
                    ids("offered"),
                ))
            }
        };
        let ids = |ids: &[&str]| ids.iter().map(|id| (*id).to_owned()).collect::<Vec<_>>();
        // (published, required left, offered left): no privacy policy is published, so joining is closed.
        assert_eq!(open(consenting, "membership").await?, (false, ids(&["tos-now"]), ids(&["marketing-now"])));
        assert_eq!(open(consenting, "deal_request").await?, (true, ids(&["third-party-now"]), ids(&[])));
        assert!(queries.action_terms(&pool, "no_such_action", Some(consenting)).await?.is_none());
        assert!(recorded(queries.consent(&pool, consenting, &consent("third-party-now", true)).await?));
        assert_eq!(open(consenting, "deal_request").await?, (true, ids(&[]), ids(&[])));
        // A refusal is no consent: the offered version stays open.
        assert!(recorded(queries.consent(&pool, consenting, &consent("tos-now", true)).await?));
        assert!(recorded(queries.consent(&pool, consenting, &consent("marketing-now", false)).await?));
        assert_eq!(open(consenting, "membership").await?, (false, ids(&[]), ids(&["marketing-now"])));
        // The terms of service end only by leaving; a withdrawal from the third party asks it again at the request.
        assert!(matches!(
            queries.consent(&pool, consenting, &consent("tos-now", false)).await?,
            Consented::Required
        ));
        assert!(recorded(queries.consent(&pool, consenting, &consent("third-party-now", false)).await?));
        assert_eq!(open(consenting, "deal_request").await?, (true, ids(&["third-party-now"]), ids(&[])));
        // A consent to the old major version carries through the minor current one.
        sqlx::query(
            "INSERT INTO member.consent (consent_id, member_id, terms_id, given) VALUES ($1, $2, 'tos-old', true)",
        )
        .bind(Uuid::now_v7())
        .bind(old_only)
        .execute(&admin)
        .await?;
        assert_eq!(open(old_only, "membership").await?, (false, ids(&[]), ids(&["marketing-now"])));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_member_consents_to_the_current_terms_and_a_recipient_sees_only_those_who_did(
) -> TestResult {
    run_in_production_database("member_consent", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        rows::publish(&admin, &synthetic_terms()).await?;

        let queries = Queries::from_contract(&schema()?)?;
        let current = queries.current_terms(&pool).await?;
        let mut ids: Vec<&str> = current
            .as_array()
            .ok_or("no terms")?
            .iter()
            .filter_map(|terms| terms["terms_id"].as_str())
            .collect();
        ids.sort_unstable();
        assert_eq!(ids, vec!["marketing-now", "third-party-now", "tos-now"]);
        assert_eq!(queries.terms_versions(&pool).await?.as_array().map(Vec::len), Some(6));

        let consenting = member(&admin, "synthetic-sub-consenting", false).await?;
        let withdrawn = member(&admin, "synthetic-sub-withdrawn", false).await?;
        let old_only = member(&admin, "synthetic-sub-old", false).await?;
        let consent = |terms_id: &str, given: bool| NewConsent { terms_id: terms_id.to_owned(), given };
        let recorded = |answer| matches!(answer, Consented::Recorded(_));
        assert!(recorded(queries.consent(&pool, consenting, &consent("third-party-now", true)).await?));
        assert!(recorded(queries.consent(&pool, withdrawn, &consent("third-party-now", true)).await?));
        assert!(recorded(queries.consent(&pool, withdrawn, &consent("third-party-now", false)).await?));
        // A consent goes to the current version only; a withdrawal to any published one.
        assert!(matches!(
            queries.consent(&pool, old_only, &consent("third-party-old", true)).await?,
            Consented::NotCurrent
        ));
        assert!(matches!(
            queries.consent(&pool, old_only, &consent("third-party-later", true)).await?,
            Consented::NotCurrent
        ));
        assert!(matches!(
            queries.consent(&pool, old_only, &consent("no-such-terms", false)).await?,
            Consented::NotCurrent
        ));
        assert!(recorded(queries.consent(&pool, old_only, &consent("third-party-old", false)).await?));
        let mine = queries.consents(&pool, consenting).await?;
        assert_eq!(mine[0]["terms_id"], "third-party-now");
        assert_eq!(mine[0]["given"], true);

        // The canary, made once however often the service starts, opens with its key and, consenting, is no one's
        // recipient.
        canary::make(&pool, &TestVault).await?;
        canary::make(&pool, &TestVault).await?;
        canary::check(&admin, &TestVault).await?;
        assert_eq!(rows::not_the_newest(&admin).await?, 0);
        let the_canary = canary::id(&pool).await?;
        let canaries: i64 = sqlx::query_scalar("SELECT count(*) FROM member.contact_version WHERE member_id = $1")
            .bind(the_canary)
            .fetch_one(&admin)
            .await?;
        assert_eq!(canaries, 1);
        assert!(recorded(queries.consent(&pool, the_canary, &consent("third-party-now", true)).await?));

        let seen = queries.recipient_contacts(&pool, &TestVault, "recipient-b").await?;
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0]["member_id"], consenting.to_string());
        assert_eq!(seen[0]["name"], "합성 회원");
        // Listed only by a version that is not current yet: sees no one, and nothing is audited.
        assert!(queries.recipient_contacts(&pool, &TestVault, "recipient-c").await?.is_empty());
        let audited: Vec<(String, serde_json::Value)> = sqlx::query_as(
            "SELECT action, after FROM audit.event WHERE source = 'member' AND action IN ('customer.read', 'member.consent') \
             ORDER BY occurred_at, event_id",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(audited.iter().filter(|(action, _)| action == "member.consent").count(), 5);
        let read = audited.iter().find(|(action, _)| action == "customer.read").ok_or("no read")?;
        assert_eq!(read.1["member_ids"], serde_json::json!([consenting.to_string()]));
        Ok(())
    })
    .await
}

/// What the erasure run passes for this store: each kept kind's days (`config/privacy-retention.contract.json`).
fn keep() -> Vec<(String, u16)> {
    vec![
        ("rejoin_check".to_owned(), 365),
        ("consent_record".to_owned(), 1095),
        ("ownership_document".to_owned(), 30),
        ("access_record".to_owned(), 730),
        ("dispute_record".to_owned(), 1095),
    ]
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_leaving_members_consents_end_after_their_period() -> TestResult {
    run_in_production_database("member_consent_expiry", |admin| async move {
        let eraser = login(&admin, "foundation_member_erase").await?;
        let old = member(&admin, "sub-old", false).await?;
        let recent = member(&admin, "sub-recent", false).await?;
        let staying = member(&admin, "sub-staying", false).await?;
        let returned = member(&admin, "sub-returned", false).await?;
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at)
             SELECT member_id, 2, kind, contact_id, now() - make_interval(days => $3)
             FROM member.member_version WHERE member_id = $1 AND version = 1
             UNION ALL
             SELECT member_id, 2, kind, contact_id, now() - make_interval(days => $4)
             FROM member.member_version WHERE member_id = $2 AND version = 1",
        )
        .bind(old)
        .bind(recent)
        .bind(1096)
        .bind(1094)
        .execute(&admin)
        .await?;
        rows::publish(
            &admin,
            &serde_json::json!([rows::third_party("third-party-1", "2001-01-01")]),
        )
        .await?;
        sqlx::query(
            "INSERT INTO member.consent (consent_id, member_id, terms_id, given)
             SELECT gen_random_uuid(), member_id, 'third-party-1', true FROM member.member",
        )
        .execute(&admin)
        .await?;
        // They left as long ago as the first, and came back.
        sqlx::query(
            "INSERT INTO member.member_version (member_id, version, kind, contact_id, left_at)
             SELECT member_id, 2 + n, kind, contact_id, CASE n WHEN 0 THEN now() - make_interval(days => 1096) END
             FROM member.member_version, generate_series(0, 1) n WHERE member_id = $1 AND version = 1",
        )
        .bind(returned)
        .execute(&admin)
        .await?;
        erasure::end_past(&eraser, &MemoryPapers::default(), &keep()).await?;
        // Their answers now go with the ledger's rows.
        let mut kept: Vec<Uuid> = sqlx::query_scalar(
            "SELECT member_id FROM member.consent JOIN member.consent_answer USING (consent_id, member_id)
             UNION SELECT member_id FROM member.consent_answer",
        )
        .fetch_all(&admin)
        .await?;
        kept.sort();
        let mut want = vec![recent, staying, returned];
        want.sort();
        assert_eq!(
            kept, want,
            "only a leaving past its period loses its consents"
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_rejoin_check_ends_after_its_period() -> TestResult {
    run_in_production_database("member_rejoin_expiry", |admin| async move {
        let eraser = login(&admin, "foundation_member_erase").await?;
        let old = member(&admin, "sub-old", false).await?;
        let recent = member(&admin, "sub-recent", false).await?;
        sqlx::query(
            "INSERT INTO member.left_identity (member_id, ci_hmac, left_at)
             VALUES ($1, decode(repeat('ab', 32), 'hex'), now() - interval '366 days'),
                    ($2, decode(repeat('cd', 32), 'hex'), now() - interval '364 days')",
        )
        .bind(old)
        .bind(recent)
        .execute(&admin)
        .await?;
        // An access record goes by its age alone, whoever's it is.
        sqlx::query(
            "INSERT INTO member.access_record (access_id, kind, zitadel_sub, recorded_at)
             SELECT gen_random_uuid(), 'login', 'sub-old', now() - make_interval(days => days)
             FROM unnest(ARRAY[729, 731]) days",
        )
        .execute(&admin)
        .await?;
        // The run ends old checks even on a day no one is erased.
        erasure::end_past(&eraser, &MemoryPapers::default(), &keep()).await?;
        let kept: Vec<Uuid> = sqlx::query_scalar("SELECT member_id FROM member.left_identity")
            .fetch_all(&admin)
            .await?;
        assert_eq!(kept, [recent]);
        let records: Vec<bool> = sqlx::query_scalar(
            "SELECT recorded_at > now() - interval '730 days' FROM member.access_record",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(records, [true]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
#[allow(clippy::too_many_lines)]
async fn a_leaving_is_kept_and_the_erasure_deletes_what_the_member_left_once() -> TestResult {
    run_in_production_database("member_erasure", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let eraser = login(&admin, "foundation_member_erase").await?;
        let leaving = member(&admin, "sub-leaving", false).await?;
        let staying = member(&admin, "sub-staying", false).await?;
        // The owner's temporary member, who goes on launch day: what they claimed and hold goes, the mark stays.
        sqlx::raw_sql(&format!(
            "INSERT INTO member.synthetic_member (member_id, kind) VALUES ('{leaving}', 'temporary');
             INSERT INTO member.claim (claim_id, member_id, kind, registration_number, state, opened_on, trade_name, address, ask_again_at)
             VALUES ('{0}', '{leaving}', 'business', '9999900001', 'checking', '2020-01-01', '합성 상호', '예시도', now());
             INSERT INTO member.claim_decision (claim_id, step, state, state_reason)
             VALUES ('{0}', 1, 'waiting', 'address_unchecked');
             INSERT INTO member.refused_attempt (member_id) VALUES ('{leaving}');
             INSERT INTO member.access_record (access_id, kind, zitadel_sub) VALUES ('{0}', 'login', 'sub-leaving');",
            Uuid::now_v7()
        ))
        .execute(&admin)
        .await?;
        let business = rows::organization(&admin, Kind::Business, "9999900001").await?;
        rows::place(&admin, business, leaving, Role::Representative, "nts").await?;
        let paper = rows::paper(&admin, leaving, "title_deed", None).await?;
        rows::attach(&admin, paper, Uuid::now_v7()).await?;
        sqlx::query("INSERT INTO member.paper_statement (document_id, member_id, words) VALUES ($1, $2, '2026-12-24')")
            .bind(paper)
            .bind(leaving)
            .execute(&admin)
            .await?;
        sqlx::query(
            "INSERT INTO member.interest_version (member_id, target_kind, target_id, version, active)
             VALUES ($1, 'parcel', 'place-synthetic-1', 1, true), ($2, 'parcel', 'place-synthetic-1', 1, true)",
        )
        .bind(leaving)
        .bind(staying)
        .execute(&admin)
        .await?;
        // One notification to the leaving member (read), and one to the staying member that the leaving one caused.
        let (received, caused) = (Uuid::now_v7(), Uuid::now_v7());
        sqlx::query(
            "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, actor_member_id)
             VALUES ($1, $3, 'listing_approved', 'listing', 'l-1', NULL),
                    ($2, $4, 'listing_bookmarked', 'listing', 'l-2', $3)",
        )
        .bind(received)
        .bind(caused)
        .bind(leaving)
        .bind(staying)
        .execute(&admin)
        .await?;
        sqlx::query("UPDATE member.notification SET read_at = now() WHERE notification_id = $1")
            .bind(received)
            .execute(&admin)
            .await?;
        // A request for help buying, its first step and a listing sent for it.
        rows::publish(
            &admin,
            &serde_json::json!([rows::third_party("third-party-1", "2001-01-01")]),
        )
        .await?;
        sqlx::raw_sql(&format!(
            "INSERT INTO member.deal_notice (version, organization_id, recipient_id, fee_percent) VALUES (1, '{business}', 'recipient-a', 0.5);
             INSERT INTO member.deal_request (request_id, member_id, version, purpose, conditions, status, notice_version, terms_id, idempotency_key)
             VALUES ('{0}', '{leaving}', 1, 'own_use', '{{}}', 'received', 1, 'third-party-1', '{0}');
             INSERT INTO member.deal_request_step (request_id, version, step_id, kind, actor) VALUES ('{0}', 1, '{0}', 'asked', 'member');
             INSERT INTO member.deal_offer (request_id, listing_id, sent, sent_at) VALUES ('{0}', '{0}', true, now());
             INSERT INTO member.alias (member_id, name) VALUES ('{leaving}', '합성 별명'), ('{staying}', '합성 별명');
             INSERT INTO member.conversation_report (report_id, conversation_id, message_id, number, reason, reporter_member_id, side, writer_member_id)
             VALUES ('{leaving}', '{leaving}', '{leaving}', 1, 'other', '{leaving}', 'seeker', '{staying}'),
                 ('{staying}', '{leaving}', '{staying}', 2, 'other', '{staying}', 'holder', '{leaving}');
             INSERT INTO member.conversation_report_memo (report_id, member_id, memo) VALUES ('{leaving}', '{leaving}', 'x'), ('{staying}', '{staying}', 'x');
             INSERT INTO member.saved_reply (member_id, texts) VALUES ('{leaving}', 'x'), ('{staying}', 'x');
             INSERT INTO member.conversation (conversation_id, request_id, seeker_member_id, holder_organization_id, last_number)
             VALUES ('{0}', '{0}', '{leaving}', '{business}', 2);
             INSERT INTO member.conversation (conversation_id, listing_id, seeker_member_id, holder_member_id, last_number)
             VALUES ('{leaving}', '{0}', '{leaving}', '{staying}', 2);
             INSERT INTO member.conversation_message (conversation_id, number, message_id, side, member_id, staff_id, words, idempotency_key, staff_name, staff_division) VALUES
                 ('{0}', 1, gen_random_uuid(), 'seeker', '{leaving}', NULL, 'sealed', '{0}', NULL, NULL),
                 ('{0}', 2, gen_random_uuid(), 'holder', NULL, 'agent-1', 'sealed', '{0}', '합성 담당', '공인중개사'),
                 ('{leaving}', 1, gen_random_uuid(), 'seeker', '{leaving}', NULL, 'sealed', '{0}', NULL, NULL),
                 ('{leaving}', 2, gen_random_uuid(), 'holder', '{staying}', NULL, 'sealed', '{0}', NULL, NULL);
             INSERT INTO member.conversation_photo (photo_id, conversation_id, member_id, staff_id, width, height) VALUES
                 (gen_random_uuid(), '{leaving}', '{leaving}', NULL, 8, 4), (gen_random_uuid(), '{0}', NULL, 'agent-1', 8, 4),
                 ('{staying}', '{leaving}', '{staying}', NULL, 8, 4);
             -- What the other side said of a visit they proposed goes with the visit.
             INSERT INTO member.conversation_visit (visit_id, conversation_id, starts_at, state, agreed_at)
             SELECT message_id, conversation_id, now(), 'agreed', now() FROM member.conversation_message WHERE member_id = '{leaving}' AND conversation_id = '{leaving}';
             INSERT INTO member.conversation_message (conversation_id, number, message_id, side, member_id, idempotency_key, visit_id, visit_step)
             SELECT '{leaving}', 3, gen_random_uuid(), 'holder', '{staying}', gen_random_uuid(), visit_id, 'agreed' FROM member.conversation_visit;
             -- What they took back is erased with the rest, however lately.
             UPDATE member.conversation_message SET unsent_at = now() WHERE member_id = '{leaving}' AND conversation_id = '{leaving}';",
            Uuid::now_v7()
        ))
        .execute(&admin)
        .await?;
        // Each member's CI as its HMAC: two different 32-byte values.
        sqlx::query(
            "INSERT INTO member.identity_verification (member_id, ci_hmac, verified_at)
             VALUES ($1, decode(repeat('ab', 32), 'hex'), now()), ($2, decode(repeat('cd', 32), 'hex'), now())",
        )
        .bind(leaving)
        .bind(staying)
        .execute(&admin)
        .await?;

        // The old account each was made for, before their first version, and one more merged into the leaving one.
        sqlx::raw_sql("ALTER TABLE member.gongzzang_import DISABLE TRIGGER USER").execute(&admin).await?;
        sqlx::query(
            "INSERT INTO member.gongzzang_import (gongzzang_user_id, member_id, merged) VALUES \
             (gen_random_uuid(), $1, false), (gen_random_uuid(), $1, true), (gen_random_uuid(), $1, true), \
             (gen_random_uuid(), $2, false), (gen_random_uuid(), $2, true)",
        )
        .bind(leaving)
        .bind(staying)
        .execute(&admin)
        .await?;

        let (keys, papers, ledger) = (Shredded::default(), MemoryPapers::default(), MemoryLedger::default());
        erasure::left(&pool, &ledger, leaving).await?;
        erasure::left(&pool, &ledger, leaving).await?;
        assert_eq!(ledger.steps(leaving), [Step::Left], "a second leaving records nothing");
        let versions: Vec<(i32, bool)> = sqlx::query_as(
            "SELECT version, left_at IS NOT NULL FROM member.member_version WHERE member_id = $1 ORDER BY version",
        )
        .bind(leaving)
        .fetch_all(&admin)
        .await?;
        assert_eq!(versions, [(1, false), (2, true)], "a second leaving appends nothing");
        let ended: Vec<(String, i32)> = sqlx::query_as("SELECT end_reason, version FROM member.deal_request")
            .fetch_all(&admin)
            .await?;
        assert_eq!(ended, [("member_left".to_owned(), 2)], "their request ends the moment they leave, once");

        let (unknown, the_canary) = (Uuid::now_v7(), canary::id(&eraser).await?);
        ledger.append(unknown, 1, Step::Left).await?;
        for left in [leaving, unknown] {
            ledger.age(left, 30);
        }
        let stores = Stores { pool: &eraser, ledger: &ledger, keys: &keys, papers: &papers };
        let terms = Terms { after_leave_days: 30, at_once: &[], order: None };
        let lines = erasure::settle(&stores, &[leaving, unknown, the_canary, leaving], &terms).await?;
        assert_eq!((keys.taken(), papers.deleted()), (vec![leaving, unknown], vec![(leaving, None), (unknown, None)]), "never the canary's");
        assert_eq!(
            lines,
            [
                serde_json::json!({ "member_id": leaving, "zitadel_sub": "sub-leaving", "restored": false, "deleted": {
                    "notification": 2, "interest_version": 1, "membership_version": 1, "refused_attempt": 1, "claim": 1,
                    "listing_document": 1, "document": 1, "conversation_photo": 2, "conversation_message": 3, "alias": 1, "conversation_report_memo": 1, "saved_reply": 1, "deal_request": 1, "conversation": 0, "paper_statement": 1, "member_suspension": 0, "identity_verification": 1,
                    "gongzzang_import": 2, "contact_version": 1 } }),
                serde_json::json!({ "member_id": unknown, "skipped": "unknown" }),
                serde_json::json!({ "member_id": the_canary, "skipped": "canary" }),
            ]
        );
        let accounts: Vec<(bool, i64)> = sqlx::query_as(
            "SELECT member_id = $1, count(*) FROM member.gongzzang_import GROUP BY 1 ORDER BY 1",
        )
        .bind(leaving)
        .fetch_all(&admin)
        .await?;
        assert_eq!(accounts, [(false, 2), (true, 1)], "every account merged into who left goes, the staying one's stay");
        let left: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM member.contact_version) + (SELECT count(*) FROM member.interest_version)
                  + (SELECT count(*) FROM member.identity_verification) + (SELECT count(*) FROM member.access_record)",
        )
        .fetch_one(&admin)
        .await?;
        assert_eq!(left, 4, "the staying member keeps their contact, interest and verification, the law the access record");
        let went_with: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM member.membership) + (SELECT count(*) FROM member.claim_decision)
                  + (SELECT count(*) FROM member.document_reading)
                  + (SELECT count(*) FROM member.deal_request_step) + (SELECT count(*) FROM member.deal_offer)
                  + (SELECT count(*) FROM member.conversation WHERE request_id IS NOT NULL)
                  + (SELECT count(*) FROM member.interest WHERE member_id = $1)",
        )
        .bind(leaving)
        .fetch_one(&admin)
        .await?;
        let said: Vec<(Uuid, i32)> = sqlx::query_as("SELECT member_id, number FROM member.conversation_message")
            .fetch_all(&admin)
            .await?;
        assert_eq!(said, [(staying, 2)], "what the other side wrote stays theirs, and a request's conversation goes with it, the agent's name on their words too");
        assert_eq!(went_with, 0, "the interest and the place now, a claim's decisions, a paper's readings and a request's steps go with what they are of");
        let kept: Vec<(Uuid, String)> = sqlx::query_as(
            "SELECT member_id, encode(ci_hmac, 'hex') FROM member.left_identity",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(kept, [(leaving, "ab".repeat(32))], "the leaving's CI HMAC stays for the rejoin check");

        // A restored store forgot the leaving: the run appends it again, and deletes nothing more the second time.
        rows::forget(&admin, leaving).await?;
        let lines = erasure::settle(&stores, &[leaving], &terms).await?;
        assert_eq!(ledger.steps(leaving), [Step::Left, Step::Erasing], "its erasing is recorded once");
        assert_eq!(keys.taken(), [leaving], "a key a restore could not bring back is deleted again all the same");
        assert_eq!(lines[0]["restored"], serde_json::json!(true));
        assert!(lines[0]["deleted"]
            .as_object()
            .is_some_and(|deleted| deleted.values().all(|rows| rows == 0)));
        let events: Vec<String> = sqlx::query_scalar(
            "SELECT source || ' ' || action FROM audit.event WHERE object_id = $1 ORDER BY event_id",
        )
        .bind(leaving.to_string())
        .fetch_all(&admin)
        .await?;
        assert_eq!(events, ["member member.withdraw", "erasure member.leave"]);
        assert_eq!(rows::not_the_newest(&admin).await?, 0, "a contact goes with its history");

        // The staying one's photo, uploaded and never sent, stays a day and then goes with its files.
        let keep = [("consent_record", 1095), ("rejoin_check", 365), ("ownership_document", 30), ("access_record", 730), ("dispute_record", 1095)]
            .map(|(kind, days)| (kind.to_owned(), days));
        for size in ["small", "large"] {
            papers.put(Area::Said, staying, &format!("{staying}/{size}.jpg"), Vec::new()).await?;
        }
        for (files, age) in [(2, "23 hours"), (0, "25 hours")] {
            sqlx::query("UPDATE member.conversation_photo SET recorded_at = now() - $1::text::interval")
                .bind(age)
                .execute(&admin)
                .await?;
            erasure::end_past(&eraser, &papers, &keep).await?;
            let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM member.conversation_photo").fetch_one(&admin).await?;
            assert_eq!((papers.names(Area::Said).len(), rows), (files, i64::from(files > 0)), "{age}");
        }

        // Their notifications go after a year, unread ones too.
        sqlx::query(
            "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, recorded_at) \
             SELECT gen_random_uuid(), $1, 'business_number_merged', 'business', days::text, now() - make_interval(days => days) \
             FROM unnest(ARRAY[364, 366]) days",
        )
        .bind(staying)
        .execute(&admin)
        .await?;
        erasure::end_past(&eraser, &papers, &keep).await?;
        let told: Vec<String> = sqlx::query_scalar("SELECT target_id FROM member.notification WHERE member_id = $1")
            .bind(staying)
            .fetch_all(&admin)
            .await?;
        assert_eq!(told, ["364"]);
        // Until the other side leaves too, and their words were the last in it.
        let talks = || async {
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM member.conversation").fetch_one(&admin).await
        };
        assert_eq!(talks().await?, 1, "what the other side wrote keeps the conversation");
        erasure::left(&pool, &ledger, staying).await?;
        ledger.age(staying, 30);
        let lines = erasure::settle(&stores, &[leaving, staying], &terms).await?;
        assert_eq!(lines[1]["deleted"]["conversation"], serde_json::json!(1));
        assert_eq!(talks().await?, 0, "a conversation of nobody is not kept");

        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn one_person_is_one_member_and_a_second_sign_in_joins_its_logins() -> TestResult {
    run_in_production_database("member_link", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let (queries, logins, new) = (
            Queries::from_contract(&schema()?)?,
            Moved::default(),
            new_person(),
        );
        let ledger = MemoryLedger::default();
        let (one, other) = (
            TestVault.identity("ci-one").await?,
            TestVault.identity("ci-other").await?,
        );
        let up = |sub: &'static str, ci: Vec<u8>| {
            let (queries, logins, new, pool) =
                (&queries, (&logins as _, &ledger as _), &new, &pool);
            async move {
                queries
                    .sign_up_verified(
                        pool,
                        &TestVault,
                        logins,
                        sub,
                        new,
                        (&ci, &person("", "합성 회원")),
                    )
                    .await
            }
        };

        let SignUp::Joined(member) = up("synthetic-kakao", one.clone()).await? else {
            return Err("the first sign-in of a person is a new member".into());
        };
        let held: Vec<u8> = sqlx::query_scalar(
            "SELECT ci_hmac FROM member.identity_verification WHERE member_id = $1::uuid",
        )
        .bind(member["member_id"].as_str())
        .fetch_one(&admin)
        .await?;
        assert_eq!(
            held, one,
            "the verification is kept with the member, as its HMAC"
        );
        // The same person with another provider: its logins join the member, and no second member is made.
        assert!(matches!(
            up("synthetic-naver", one.clone()).await?,
            SignUp::Linked
        ));
        assert_eq!(
            logins.taken(),
            [("synthetic-naver".to_owned(), "synthetic-kakao".to_owned())]
        );
        assert!(acting(&pool, "synthetic-naver").await?.is_none());
        let linked: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit.event WHERE source = 'member' AND action = 'member.link'",
        )
        .fetch_one(&admin)
        .await?;
        assert_eq!(linked, 1);
        // A sign-in that is a member stays as it is; another person is another member.
        assert!(matches!(
            up("synthetic-kakao", other.clone()).await?,
            SignUp::AlreadyMember
        ));
        assert!(matches!(
            up("synthetic-google", other).await?,
            SignUp::Joined(_)
        ));
        assert!(logins.taken().is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_person_who_left_comes_back_as_they_were_or_joins_anew_as_suspended_as_before(
) -> TestResult {
    run_in_production_database("member_rejoin", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let eraser = login(&admin, "foundation_member_erase").await?;
        let (queries, logins, new) = (Queries::from_contract(&schema()?)?, Moved::default(), new_person());
        let ledger = MemoryLedger::default();
        let up = |sub: &'static str, ci: &'static str| {
            let (queries, logins, new, pool) = (&queries, (&logins as _, &ledger as _), &new, &pool);
            async move {
                let (ci, person) = (TestVault.identity(ci).await?, person(ci, "합성 회원"));
                anyhow::Ok(queries.sign_up_verified(pool, &TestVault, logins, sub, new, (&ci, &person)).await?)
            }
        };
        let suspended = |member_id: Uuid| {
            sqlx::query_as::<_, (bool, Option<String>)>(
                "SELECT coalesce(suspended_until > now(), false), suspension_rule FROM member.member WHERE member_id = $1",
            )
            .bind(member_id)
            .fetch_one(&admin)
        };
        let until = Some(chrono::Utc::now() + chrono::TimeDelta::days(90));
        let rule = Some(suspension::Rule::FalseListing);
        let ninety_days = Suspension { until, rule };

        // Not erased yet, their own sign-in again: they come back with it. Another of the same person: they are back.
        let leaving = member(&admin, "synthetic-leaving", false).await?;
        verified(&admin, leaving, "ci-leaving", None).await?;
        assert!(suspension::decide(&pool, "staff-sub", leaving, Some(&ninety_days), "합성 메모").await?);
        erasure::left(&pool, &ledger, leaving).await?;
        assert!(matches!(up("synthetic-leaving", "ci-leaving").await?, SignUp::Leaving));
        assert!(matches!(up("synthetic-soon", "ci-leaving").await?, SignUp::Linked));
        assert_eq!(logins.taken(), [("synthetic-soon".to_owned(), "synthetic-leaving".to_owned())]);
        assert_eq!(ledger.steps(leaving), [Step::Left, Step::Returned]);
        let is_suspended = (true, Some("false_listing".to_owned()));
        assert_eq!(suspended(leaving).await?, is_suspended, "a return lifts no suspension");

        // Erased: who joins anew is suspended to the same day, and one who left with none is not. Leaving first is no way
        // around it.
        let plain = member(&admin, "synthetic-plain", false).await?;
        verified(&admin, plain, "ci-plain", None).await?;
        let fled = member(&admin, "synthetic-fled", false).await?;
        verified(&admin, fled, "ci-fled", None).await?;
        erasure::left(&pool, &ledger, fled).await?;
        assert!(suspension::decide(&pool, "staff-sub", fled, Some(&ninety_days), "합성 메모").await?);
        let (keys, papers) = (Shredded::default(), MemoryPapers::default());
        for gone in [leaving, plain, fled] {
            erasure::left(&pool, &ledger, gone).await?;
            ledger.age(gone, 30);
        }
        let stores = Stores { pool: &eraser, ledger: &ledger, keys: &keys, papers: &papers };
        let terms = Terms { after_leave_days: 30, at_once: &[], order: None };
        erasure::settle(&stores, &[leaving, plain, fled], &terms).await?;
        assert!(!suspension::decide(&pool, "staff-sub", fled, Some(&ninety_days), "합성 메모").await?);
        for (sub, ci, expected) in [
            ("synthetic-again", "ci-leaving", is_suspended.clone()),
            ("synthetic-clean", "ci-plain", (false, None)),
        ] {
            let SignUp::Joined(again) = up(sub, ci).await? else {
                return Err("a person who left may sign up again".into());
            };
            let again = Uuid::parse_str(again["member_id"].as_str().ok_or("no member id")?)?;
            assert_eq!(suspended(again).await?, expected, "{sub}");
        }
        // An imported member, suspended once, who turns out to be that person.
        let imported = member(&admin, "synthetic-imported", false).await?;
        for decided in [Some(&ninety_days), None] {
            assert!(suspension::decide(&pool, "staff-sub", imported, decided, "합성 메모").await?);
        }
        let (ci, fled) = (TestVault.identity("ci-fled").await?, person("ci-fled", "합성 회원"));
        let beyond = (&logins as _, &ledger as _);
        identity::record(&pool, &TestVault, beyond, imported, "synthetic-imported", (&ci, &fled)).await?;
        assert_eq!(suspended(imported).await?, is_suspended);
        // Their erasing began and did not end: nobody comes back into it.
        let halfway = member(&admin, "synthetic-halfway", false).await?;
        verified(&admin, halfway, "ci-halfway", None).await?;
        erasure::left(&pool, &ledger, halfway).await?;
        ledger.append(halfway, 2, Step::Erasing).await?;
        assert!(matches!(up("synthetic-late", "ci-halfway").await?, SignUp::Erasing));
        assert!(logins.taken().is_empty());
        Ok(())
    })
    .await
}

/// Two copies of the service, each with its own connections, let one count take no more wrong passwords than one would.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn wrong_passwords_are_counted_by_every_copy_together() -> TestResult {
    run_in_production_database("member_password_tries", |admin| async move {
        let copies = [
            login(&admin, "foundation_member").await?,
            login(&admin, "foundation_member").await?,
        ];
        let (name, another) = ([7; 32], [8; 32]);
        for copy in copies.iter().cycle().take(20) {
            assert_eq!(copy.tried(&name, 10).await?, Ok(()));
            copy.not_wrong(&name).await?;
        }
        for copy in copies.iter().cycle().take(10) {
            assert_eq!(copy.tried(&name, 10).await?, Ok(()));
        }
        for copy in &copies {
            assert_eq!(
                copy.tried(&name, 10).await?,
                Err(Turned::Resting),
                "it rests at both"
            );
            assert_eq!(copy.tried(&another, 10).await?, Ok(()));
        }
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn every_table_that_names_a_member_is_erased_or_kept_for_a_reason() -> TestResult {
    run_in_production_database("member_erasure_covers", |admin| async move {
        let naming: Vec<String> = sqlx::query_scalar(
            "SELECT DISTINCT c.relname::text FROM pg_class c \
             JOIN pg_namespace n ON n.oid = c.relnamespace AND n.nspname = 'member' \
             JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum > 0 AND NOT a.attisdropped \
             WHERE c.relkind IN ('r', 'p') AND a.attname LIKE '%member\\_id' AND a.atttypid = 'uuid'::regtype",
        )
        .fetch_all(&admin)
        .await?;
        let erased = erasure::ERASED.iter().map(|(table, _)| *table);
        let kept = [
            // Who was a member, that they left, and since when.
            "member",
            "member_version",
            // Kept for their own days (`erasure::EXPIRIES`).
            "consent",
            "left_identity",
            "conversation_report",
            // It lives a minute.
            "stream_pass",
            // The mark of a test member, no person's.
            "synthetic_member",
            // They go with the newest version or answer they are.
            "contact",
            "membership",
            "interest",
            "consent_answer",
            // And this with the verification it follows.
            "identity_record",
        ];
        let answered: BTreeSet<&str> = erased.chain(kept).collect();
        let missing: Vec<&String> = naming.iter().filter(|table| !answered.contains(table.as_str())).collect();
        assert!(missing.is_empty(), "{missing:?} name a member, and no erasure answers for them");
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_find_a_member_by_their_phone_or_email_and_the_lookup_is_audited() -> TestResult {
    run_in_production_database("member_staff_lookup", |admin| async move {
        let pool = login(&admin, "foundation_member").await?;
        let queries = Queries::from_contract(&schema()?)?;
        let here = member(&admin, "synthetic-here", false).await?;
        member(&admin, "synthetic-gone", true).await?;
        for contact in ["010-0000-0000", "Synthetic-Here@example.com"] {
            let found = queries.staff_lookup(&pool, &TestVault, "staff-1", contact).await?;
            assert_eq!(found, [here], "a member who left is not found");
        }
        let audited: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT action, actor_subject, object_id || after::text FROM audit.event WHERE source = 'member'",
        )
        .fetch_all(&admin)
        .await?;
        assert_eq!(audited.len(), 2);
        for (action, actor, kept) in &audited {
            assert_eq!((action.as_str(), actor.as_str()), ("staff.member_lookup", "staff-1"));
            assert!(!kept.contains("0000-0000") && !kept.contains('@'), "what was looked for is not kept");
        }
        Ok(())
    })
    .await
}
