//! A claim to a business by address, on the migrated store with a stand-in tax office: what is refused at once, what
//! joins, what waits for staff and what they decide; and a member of an office claims no business, nor the other way.

mod shared;

use std::sync::{atomic::Ordering, Arc};
use std::time::Duration;

use axum::http::Method;
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_member_api::{
    claim::decide::Decider, document::addresses::AddressBook, membership::Role, nts::Registered,
    organization::Kind,
};
use foundation_shared_kernel::{DocumentId, MemberId};
use serde_json::{json, Value};
use shared::{
    claims::{business, claim_id, decide, holders, person, placed, told, with, CLAIMS, ONE, OTHER},
    rows::{self, SIGUNGU},
    service::{ask, marked, member, verified, Rig, TaxOffice},
};
use sqlx::PgPool;
use uuid::Uuid;
use wiremock::{matchers::query_param, Mock, MockServer, ResponseTemplate};

/// A claim's number, state, its reason, what met it and its 주업태.
type Decided = (
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
);

/// An open roster office at `place-of-office`, 3층 301호, its 대표 [`ONE`].
async fn roster_office(pool: &PgPool) -> TestResult {
    let load = rows::load(pool).await?;
    sqlx::query(
        "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, \
             office_name, status_code, status_name, representative_name, place_id, address_unit, loaded_by_load_id) \
         VALUES ($1, '합성1', '합성1', '합성 중개사무소', '1', '영업중', $2, 'place-of-office', '3층 301호', $3)",
    )
    .bind(SIGUNGU)
    .bind(ONE)
    .bind(load)
    .execute(pool)
    .await?;
    Ok(())
}

/// What `member_id` was told of a business taken over: by whom each was proved.
async fn taken_over(pool: &PgPool, member_id: MemberId) -> TestResult<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT detail->>'verified_by' FROM member.notification \
         WHERE member_id = $1 AND kind = 'business_taken_over' ORDER BY notification_id",
    )
    .bind(member_id)
    .fetch_all(pool)
    .await?)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One claim's story from refusals to a second 대표, in order.
#[allow(clippy::too_many_lines)]
async fn a_business_is_claimed_by_its_verified_representative_while_the_tax_office_finds_it_open(
) -> TestResult {
    run_in_production_database("member_business_claim", |admin| async move {
        let without = Rig::new(admin.clone(), |_| {}).await?;
        let (owner, owner_id) = person(&without, "sub-1", ONE).await?;
        let first = business("9999900001", ONE);
        assert_eq!(without.post(&owner, CLAIMS, first.clone()).await?.0, 503, "no tax office can be asked");

        let office = TaxOffice::of(&[ONE]);
        let rig = Rig::with(admin, office.clone()).await?;
        let owner = rig.member("sub-1")?;
        // A number of another shape is no claim, and no failure of theirs. A name other than the one they verified, a
        // date the tax office does not have and a closed business are.
        for misshapen in [
            business("99999-00001", ONE),
            with(first.clone(), &[("opened_on", json!("0202-01-01"))]),
            with(first.clone(), &[("trade_name", json!("합성\u{0}상회"))]),
        ] {
            let answer = rig.post(&owner, CLAIMS, misshapen).await?;
            assert_eq!((answer.0, &answer.1["code"]), (422, &json!("values_invalid")));
        }
        for (claim, next) in [
            (business("9999900001", OTHER), "verify_again"),
            (with(first.clone(), &[("opened_on", json!("2020-01-02"))]), "check_values"),
            (business("9999900003", ONE), "wait_until_open"),
        ] {
            assert_eq!(told(&rig.post(&owner, CLAIMS, claim).await?), (200, "refused", next));
        }
        // Confirmed, nothing joins before it is decided. Sent again it is the same claim.
        let (status, claim) = rig.post(&owner, CLAIMS, first.clone()).await?;
        assert_eq!((status, &claim["state"], &claim["name"]), (200, &json!("checking"), &json!("합성 상회")));
        assert_eq!(rig.post(&owner, CLAIMS, first.clone()).await?.1["claim_id"], claim["claim_id"]);
        // Half an hour later it is late, until it is decided.
        let decider = Decider::of(&rig.state);
        assert!(decider.late().await?.is_empty());
        sqlx::query("UPDATE member.claim SET recorded_at = recorded_at - interval '31 minutes'")
            .execute(&rig.admin)
            .await?;
        let late = decider.late().await?;
        assert_eq!(late.into_iter().collect::<Vec<_>>(), [(claim_id(&claim)?, false)]);
        // Its 대표's name is kept sealed, and a refused claim keeps nothing written but the number.
        let kept: Vec<(String, Option<String>, Option<Vec<u8>>)> = sqlx::query_as(
            "SELECT state, address_unit, representative_name FROM member.claim ORDER BY recorded_at DESC",
        )
        .fetch_all(&rig.admin)
        .await?;
        assert_eq!((kept.len(), kept[0].1.as_deref()), (4, Some("3층 301호")));
        assert!(kept[0].2.as_ref().is_some_and(|name| !String::from_utf8_lossy(name).contains(ONE)));
        assert!(kept[1..].iter().all(|(state, unit, name)| state == "refused" && unit.is_none() && name.is_none()));
        // Nothing says a broker's office: they join before the lane looks for its address, once.
        assert_eq!(rig.decide().await?, 1);
        placed(&rig.admin, &claim, None).await?;
        assert_eq!(rig.decide().await?, 0);
        assert!(decider.late().await?.is_empty());
        let (_, claims) = rig.get(&owner, CLAIMS).await?;
        let stand: Vec<&Value> = claims.as_array().ok_or("no claims")?.iter().map(|one| &one["state"]).collect();
        assert_eq!(stand, ["joined", "refused", "refused", "refused"]);
        assert_eq!(rig.post(&owner, CLAIMS, first.clone()).await?.1["claim_id"], claim["claim_id"]);
        let (_, mine) = rig.get(&owner, "/v1/me/memberships").await?;
        assert_eq!(mine.as_array().map(Vec::len), Some(1));
        assert_eq!(mine[0]["organization"]["organization_id"], claims[0]["organization_id"]);
        assert_eq!(
            (&mine[0]["organization"]["name"], &mine[0]["organization"]["standing"], &mine[0]["role"]),
            (&json!("합성 상회"), &json!("open"), &json!("representative"))
        );

        // Another 대표 the tax office confirms beside the first joins them; one in the first's place ends them.
        let (second, second_id) = person(&rig, "sub-2", OTHER).await?;
        office.represented_by(&[ONE, OTHER]);
        let (_, beside) = rig.post(&second, CLAIMS, business("9999900001", OTHER)).await?;
        placed(&rig.admin, &beside, None).await?;
        assert_eq!(rig.decide().await?, 1);
        assert_eq!(holders(&rig.admin, "9999900001").await?, [owner_id, second_id]);
        assert!(taken_over(&rig.admin, owner_id).await?.is_empty());
        let third_name = "합성 셋째";
        let (third, third_id) = person(&rig, "sub-3", third_name).await?;
        office.represented_by(&[OTHER, third_name]);
        let (_, instead) = rig.post(&third, CLAIMS, business("9999900001", third_name)).await?;
        placed(&rig.admin, &instead, None).await?;
        assert_eq!(rig.decide().await?, 1);
        assert_eq!(holders(&rig.admin, "9999900001").await?, [second_id, third_id]);
        assert_eq!(taken_over(&rig.admin, owner_id).await?, ["nts"]);
        let ended: String = sqlx::query_scalar(
            "SELECT ended_reason FROM member.membership_version WHERE member_id = $1 AND NOT active",
        )
        .bind(owner_id)
        .fetch_one(&rig.admin)
        .await?;
        assert_eq!(ended, "replaced");

        // Three refusals so far; two more, and the next claim is not looked at.
        office.represented_by(&[ONE]);
        for (number, next) in [("9999900002", "wait_until_open"), ("9999900008", "claim_head_office")] {
            assert_eq!(told(&rig.post(&owner, CLAIMS, business(number, ONE)).await?), (200, "refused", next));
        }
        let stopped = rig.post(&owner, CLAIMS, first).await?;
        assert_eq!((stopped.0, &stopped.1["code"]), (429, &json!("too_many_failures")));
        Ok(())
    })
    .await
}

/// A certificate `member_id` uploaded, read clearly to say each `(field, text)` of `said`.
async fn certificate(
    pool: &PgPool,
    member_id: MemberId,
    said: &[(&str, &str)],
) -> TestResult<Value> {
    let id = rows::paper(pool, member_id, "business_certificate", None).await?;
    let values: Vec<Value> = said
        .iter()
        .map(|(field, text)| json!({ "field": field, "text": text, "confidence": 99.0, "region": null }))
        .collect();
    rows::read(pool, (id, member_id), &json!({ "values": values })).await?;
    Ok(json!(id))
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One member's claims, in order.
#[allow(clippy::too_many_lines)]
async fn a_claims_certificate_stands_for_what_the_tax_office_does_not_confirm() -> TestResult {
    run_in_production_database("member_claim_certificate", |admin| async move {
        let rig = Rig::with(admin, TaxOffice::of(&[ONE])).await?;
        let (theirs, member_id) = person(&rig, "sub-1", ONE).await?;
        // An address the tax office does not have.
        let claim = |number: &str, certificate_id: Value| {
            let fields = [("address", json!("합성시 합성로 1")), ("certificate_id", certificate_id)];
            rig.post(&theirs, CLAIMS, with(business(number, ONE), &fields))
        };
        let newest = || async {
            let (_, claims) = rig.get(&theirs, CLAIMS).await?;
            TestResult::Ok(claims[0].clone())
        };
        let own = |number: &'static str| [("registration_number", number), ("address", "합성시  합성로 1")];

        let by_hand = claim("9999900001", Value::Null).await?;
        assert_eq!(told(&by_hand), (200, "refused", "check_values"));
        assert_eq!(by_hand.1["differing_fields"], json!(["address"]));
        let closed = certificate(&rig.admin, member_id, &own("9999900003")).await?;
        assert_eq!(told(&claim("9999900003", closed).await?), (200, "refused", "wait_until_open"));
        // Another number's is a file picked by mistake.
        let of_1 = certificate(&rig.admin, member_id, &own("9999900001")).await?;
        assert_eq!(told(&claim("9999900004", of_1.clone()).await?), (200, "refused", "use_its_certificate"));
        // Its own, saying the address: they join.
        let (_, joins) = claim("9999900001", of_1).await?;
        placed(&rig.admin, &joins, Some("a-place")).await?;
        assert_eq!(rig.decide().await?, 1);
        assert_eq!(newest().await?["state"], "joined");
        // Its 종목 says a broker office's.
        let mut said = own("9999900004").to_vec();
        said.push(("item", "부동산 중개"));
        let brokers = certificate(&rig.admin, member_id, &said).await?;
        let (_, broker) = claim("9999900004", brokers).await?;
        placed(&rig.admin, &broker, Some("a-place")).await?;
        assert_eq!(rig.decide().await?, 1);
        assert_eq!(newest().await?["next_step"], "claim_brokerage");

        // One not read yet is waited for; read to say nothing, it waits for staff, or for a clearer photo, before the lane
        // looks for its address.
        let blurred = rows::asked(&rig.admin, member_id, "business_certificate", 0).await?;
        let (_, unread) = claim("9999900005", json!(blurred)).await?;
        assert_eq!(rig.decide().await?, 0);
        sqlx::query(
            "UPDATE member.document_reading SET started_at = now(), finished_at = now(), pages = 1, \
                    unread_fields = '{}' WHERE document_id = $1",
        )
        .bind(blurred)
        .execute(&rig.admin)
        .await?;
        assert_eq!(rig.decide().await?, 1);
        let waits = newest().await?;
        assert_eq!((&waits["state"], &waits["next_step"]), (&json!("waiting"), &json!("retake_certificate")));
        let staff = rig.staff("staff-1")?;
        let one = format!("/v1/staff/claims/{}", claim_id(&unread)?);
        let (_, seen) = rig.get(&staff, &one).await?;
        assert_eq!(
            (&seen["waits_for"], &seen["confirmed"]["unconfirmed"]),
            (&json!("unconfirmed"), &json!(["address"]))
        );
        let clear = certificate(&rig.admin, member_id, &own("9999900005")).await?;
        let (_, clearer) = claim("9999900005", clear).await?;
        placed(&rig.admin, &clearer, Some("a-place")).await?;
        assert_eq!(rig.decide().await?, 1);
        assert_eq!(newest().await?["state"], "joined");
        // A second business, as by the head office's number, ends nothing of the first.
        assert_eq!(holders(&rig.admin, "9999900001").await?, [member_id]);
        assert_eq!(holders(&rig.admin, "9999900005").await?, [member_id]);
        assert_eq!(rig.get(&staff, "/v1/staff/claims").await?.1["items"], json!([]));
        Ok(())
    })
    .await
}

/// It is time to ask the tax office again of every claim it did not answer for.
async fn due(pool: &PgPool) -> TestResult {
    sqlx::query("UPDATE member.claim SET ask_again_at = now() WHERE ask_again_at IS NOT NULL")
        .execute(pool)
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One member's claims while the tax office is silent, in order.
#[allow(clippy::too_many_lines)]
async fn a_claim_the_tax_office_does_not_answer_for_is_kept_and_asked_again() -> TestResult {
    run_in_production_database("member_claim_silent", |admin| async move {
        let office = TaxOffice::of(&[ONE]);
        let rig = Rig::with(admin, office.clone()).await?;
        let (theirs, member_id) = person(&rig, "sub-1", ONE).await?;
        for number in ["9999900001", "9999900004", "9999900005"] {
            office.says(number, None);
        }
        let claim = |number: &str, fields: &[(&str, Value)]| {
            rig.post(&theirs, CLAIMS, with(business(number, ONE), fields))
        };
        let put_off = || async {
            sqlx::query_scalar::<_, Option<bool>>(
                "SELECT ask_again_at BETWEEN now() + interval '25 seconds' AND now() + interval '10 minutes' \
                 FROM member.claim ORDER BY recorded_at",
            )
            .fetch_all(&rig.admin)
            .await
        };

        // Kept, and asked again when it is time; written again it is the same claim with the new values.
        let kept = claim("9999900001", &[]).await?;
        assert_eq!((told(&kept), &kept.1["tax_office_silent"]), ((200, "checking", ""), &json!(true)));
        assert_eq!(put_off().await?, [Some(true)]);
        due(&rig.admin).await?;
        assert_eq!(rig.decide().await?, 0);
        assert_eq!(put_off().await?, [Some(true)]);
        let again = claim("9999900001", &[("trade_name", json!("합성 새 상회"))]).await?;
        assert_eq!((&again.1["claim_id"], &again.1["name"]), (&kept.1["claim_id"], &json!("합성 새 상회")));

        // It answers: the claim is decided as any, and a date it does not have is a refusal that keeps nothing written.
        let wrong = claim("9999900004", &[("opened_on", json!("2020-01-02"))]).await?;
        assert_eq!(told(&wrong), (200, "checking", ""));
        for number in ["9999900001", "9999900004"] {
            office.says(number, Some(Registered::Open));
        }
        due(&rig.admin).await?;
        assert_eq!(rig.decide().await?, 2);
        let (_, claims) = rig.get(&theirs, CLAIMS).await?;
        assert_eq!(
            (&claims[0]["state"], &claims[0]["next_step"], &claims[0]["name"], &claims[0]["tax_office_silent"]),
            (&json!("refused"), &json!("check_values"), &json!(null), &json!(false))
        );
        assert_eq!(claims[0]["differing_fields"], json!(["registration_number", "opened_on", "representative"]));
        assert_eq!(claims[1]["state"], "joined");
        assert_eq!(holders(&rig.admin, "9999900001").await?, [member_id]);
        let heard: Vec<(String, String)> = sqlx::query_as(
            "SELECT kind, detail->>'verified_by' FROM member.notification WHERE member_id = $1 ORDER BY kind",
        )
        .bind(member_id)
        .fetch_all(&rig.admin)
        .await?;
        let nts = |kind: &str| (kind.to_owned(), "nts".to_owned());
        assert_eq!(heard, [nts("business_claim_approved"), nts("business_claim_refused")]);

        // Put right under another number, the one before is taken back; so is one its member takes back.
        let mistyped = claim("9999900005", &[]).await?;
        let right = claim("9999900006", &[("instead_of", mistyped.1["claim_id"].clone())]).await?;
        assert_eq!((told(&right), &right.1["tax_office_silent"]), ((200, "checking", ""), &json!(false)));
        let given_up = claim("9999900005", &[]).await?;
        // Another's claim named in place of one's own stays as it was.
        let (other, _) = person(&rig, "sub-2", OTHER).await?;
        office.represented_by(&[ONE, OTHER]);
        let instead = [("instead_of", given_up.1["claim_id"].clone())];
        let theirs_now = rig.get(&theirs, CLAIMS).await?;
        let named = with(business("9999900007", OTHER), &instead);
        assert_eq!(rig.post(&other, CLAIMS, named).await?.0, 200);
        assert_eq!(rig.get(&theirs, CLAIMS).await?, theirs_now);
        let of = |claim: &Value| TestResult::Ok(format!("{CLAIMS}/{}", claim_id(claim)?));
        for (who, claim, answer) in [
            (&other, &given_up.1, (404, "no_such_claim")),
            (&theirs, &given_up.1, (204, "")),
            (&theirs, &given_up.1, (409, "already_decided")),
            (&theirs, &kept.1, (409, "already_decided")),
        ] {
            let (status, body) = ask(&rig.app, Method::DELETE, &of(claim)?, who, None).await?;
            assert_eq!((status, body["code"].as_str().unwrap_or_default()), answer);
        }
        let (_, claims) = rig.get(&theirs, CLAIMS).await?;
        assert_eq!(claims.as_array().map(Vec::len), Some(3), "{claims}");
        assert!(rows::told_in_other_words(&rig.admin).await?.is_empty());
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_silent_claim_sent_again_with_other_papers_is_still_one_nobody_confirmed() -> TestResult {
    run_in_production_database("member_claim_silent_papers", |admin| async move {
        let office = TaxOffice::of(&[ONE]);
        let rig = Rig::with(admin, office.clone()).await?;
        let staff = rig.staff("staff-1")?;
        let agent = member(&rig.admin, "sub-1", "합성 직원").await?;
        verified(&rig.admin, agent, None).await?;
        let token = rig.member("sub-1")?;
        let attorney = rows::paper(&rig.admin, agent, "power_of_attorney", None).await?;
        let seal = rows::paper(&rig.admin, agent, "seal_certificate", None).await?;
        let papers = json!({ "power_of_attorney_id": attorney, "seal_certificate_id": seal });
        office.says("9999900001", None);
        let by = with(business("9999900001", ONE), &[("delegated", papers)]);
        let (_, claim) = rig.post(&token, CLAIMS, by).await?;
        sqlx::query("UPDATE member.claim SET recorded_at = recorded_at - interval '25 hours'")
            .execute(&rig.admin)
            .await?;
        assert_eq!(rig.decide().await?, 1);
        let claim_id = claim_id(&claim)?;
        let path = format!("/v1/staff/claims/{claim_id}");
        let refuse = json!({ "decision": "refuse", "reason": "power_of_attorney_wrong" });
        assert_eq!(decide(&rig, &staff, &path, refuse).await?.0, 200);
        let (_, theirs) = rig.get(&token, CLAIMS).await?;
        assert_eq!(theirs[0]["next_step"], "replace_power_of_attorney");
        assert_eq!(
            (
                &theirs[0]["tax_office_silent"],
                &theirs[0]["differing_fields"]
            ),
            (&json!(false), &json!([]))
        );
        // Refused, it is not asked of.
        due(&rig.admin).await?;
        assert_eq!(rig.decide().await?, 0);

        let better = rows::paper(&rig.admin, agent, "power_of_attorney", None).await?;
        let again = format!("{CLAIMS}/{claim_id}/papers");
        let (status, claim) = rig
            .post(&token, &again, json!({ "power_of_attorney_id": better }))
            .await?;
        assert_eq!((status, &claim["tax_office_silent"]), (200, &json!(true)));
        let approve = json!({ "decision": "approve", "end_earlier_representatives": false });
        let answer = decide(&rig, &staff, &path, approve.clone()).await?;
        assert_eq!(
            (answer.0, &answer.1["code"]),
            (422, &json!("certificate_missing"))
        );
        // Once the tax office answers, its papers alone are left for staff.
        office.says("9999900001", Some(Registered::Open));
        due(&rig.admin).await?;
        assert_eq!(rig.decide().await?, 1);
        let (_, seen) = rig.get(&staff, &path).await?;
        assert_eq!(
            (&seen["waits_for"], &seen["confirmed"]["unconfirmed"]),
            (&json!("delegated"), &json!([]))
        );
        assert_eq!(decide(&rig, &staff, &path, approve).await?.0, 200);
        assert_eq!(holders(&rig.admin, "9999900001").await?, [agent]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_claim_taken_back_while_the_tax_office_is_asked_lets_no_one_in_and_ends_no_one(
) -> TestResult {
    run_in_production_database("member_claim_taken_back", |admin| async move {
        let office = TaxOffice::of(&[ONE]);
        let rig = Rig::with(admin, office.clone()).await?;
        let (first, first_id) = person(&rig, "sub-1", ONE).await?;
        rig.post(&first, CLAIMS, business("9999900001", ONE))
            .await?;
        assert_eq!(rig.decide().await?, 1);
        // Another 대표 in the first's place, whom the decider asks the tax office of.
        office.represented_by(&[OTHER]);
        let (second, _) = person(&rig, "sub-2", OTHER).await?;
        let (_, claim) = rig
            .post(&second, CLAIMS, business("9999900001", OTHER))
            .await?;
        placed(&rig.admin, &claim, None).await?;
        let path = format!("{CLAIMS}/{}", claim_id(&claim)?);
        office.slow.store(true, Ordering::Relaxed);
        let (decided, taken_back) = tokio::join!(rig.decide(), async {
            tokio::time::sleep(Duration::from_millis(100)).await;
            ask(&rig.app, Method::DELETE, &path, &second, None).await
        });
        assert_eq!((decided?, taken_back?.0), (0, 204));
        assert_eq!(holders(&rig.admin, "9999900001").await?, [first_id]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn claims_the_tax_office_has_yet_to_answer_for_count_against_the_days_failures() -> TestResult
{
    run_in_production_database("member_claim_silent_cap", |admin| async move {
        let office = TaxOffice::of(&[ONE]);
        let rig = Rig::with(admin, office.clone()).await?;
        let (theirs, _) = person(&rig, "sub-1", ONE).await?;
        for number in [
            "9999900001",
            "9999900004",
            "9999900005",
            "9999900006",
            "9999900007",
        ] {
            office.says(number, None);
            let kept = rig.post(&theirs, CLAIMS, business(number, ONE)).await?;
            assert_eq!(told(&kept), (200, "checking", ""));
        }
        let stopped = rig
            .post(&theirs, CLAIMS, business("9999900002", ONE))
            .await?;
        assert_eq!(
            (stopped.0, &stopped.1["code"]),
            (429, &json!("too_many_failures"))
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_day_of_silence_leaves_a_claim_to_staff_or_the_tax_office_whichever_answers_first(
) -> TestResult {
    run_in_production_database("member_claim_silent_day", |admin| async move {
        let office = TaxOffice::of(&[ONE]);
        let rig = Rig::with(admin, office.clone()).await?;
        let (theirs, member_id) = person(&rig, "sub-1", ONE).await?;
        let staff = rig.staff("staff-1")?;
        let said = [("registration_number", "9999900004")];
        let photo = certificate(&rig.admin, member_id, &said).await?;
        let mut paths = Vec::new();
        for (number, fields) in [
            ("9999900001", vec![]),
            ("9999900004", vec![("certificate_id", photo)]),
        ] {
            office.says(number, None);
            let (_, claim) = rig
                .post(&theirs, CLAIMS, with(business(number, ONE), &fields))
                .await?;
            paths.push(format!("/v1/staff/claims/{}", claim_id(&claim)?));
        }
        sqlx::query("UPDATE member.claim SET recorded_at = recorded_at - interval '25 hours'")
            .execute(&rig.admin)
            .await?;
        assert_eq!((rig.decide().await?, rig.decide().await?), (2, 0));
        let (_, seen) = rig.get(&staff, &paths[0]).await?;
        assert_eq!(
            (&seen["waits_for"], &seen["confirmed"]["unconfirmed"]),
            (
                &json!("tax_office_silent"),
                &json!([
                    "registration_number",
                    "opened_on",
                    "representative",
                    "trade_name",
                    "address"
                ])
            )
        );
        let (_, claims) = rig.get(&theirs, CLAIMS).await?;
        assert_eq!(
            (&claims[0]["state"], &claims[0]["tax_office_silent"]),
            (&json!("waiting"), &json!(true))
        );

        // Staff take one by its certificate alone, and what the tax office says later changes nothing of it.
        let approve = json!({ "decision": "approve", "end_earlier_representatives": false });
        let bare = decide(&rig, &staff, &paths[0], approve.clone()).await?;
        assert_eq!(
            (bare.0, &bare.1["code"]),
            (422, &json!("certificate_missing"))
        );
        let taken = decide(&rig, &staff, &paths[1], approve.clone()).await?;
        assert_eq!(
            (taken.0, &taken.1["state"]),
            (200, &json!("joined")),
            "{}",
            taken.1
        );
        office.says("9999900004", Some(Registered::NoMatch));
        office.says("9999900001", Some(Registered::Open));
        due(&rig.admin).await?;
        assert_eq!((rig.decide().await?, rig.decide().await?), (1, 0));
        for number in ["9999900001", "9999900004"] {
            assert_eq!(holders(&rig.admin, number).await?, [member_id]);
        }
        let late = decide(&rig, &staff, &paths[0], approve).await?;
        assert_eq!((late.0, &late.1["code"]), (409, &json!("not_waiting")));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_broker_office_is_found_by_its_sector_or_in_its_building_and_staff_see_what_it_met(
) -> TestResult {
    run_in_production_database("member_broker_office_signals", |admin| async move {
        let office = TaxOffice::of(&[ONE]);
        office.says("9999900002", Some(Registered::Open));
        let rig = Rig::with(admin, office).await?;
        roster_office(&rig.admin).await?;
        // The building by the number it had before it was found to be the office's.
        rows::one_place(&rig.admin, "place-that-was", "place-of-office").await?;
        let (theirs, _) = person(&rig, "sub-1", ONE).await?;
        let broker = json!("부동산 중개");
        for (number, fields, place) in [
            // A 주업태 the tax office does not confirm is asked again without: kept unconfirmed, and says no broker.
            ("9999900001", vec![("sector", json!("제조업")), ("item", broker.clone())], Some("another-place")),
            // The person is a roster office's 대표, and nobody knows whether the claim is at it.
            ("9999900002", vec![], None),
            ("9999900004", vec![("sector", json!("부동산업")), ("item", broker)], Some("another-place")),
            // In the office's building: a broker's trade name on any floor; the person themself with no 호, or another's.
            (
                "9999900005",
                vec![("trade_name", json!("합성 공인중개사사무소")), ("address", json!("예시도 예시시 예시로 99, 5층"))],
                Some("place-of-office"),
            ),
            ("9999900006", vec![("address", json!("예시도 예시시 예시로 99"))], Some("place-that-was")),
            ("9999900007", vec![("address", json!("예시도 예시시 예시로 99, 3층 302호"))], Some("place-of-office")),
        ] {
            let (_, claim) = rig.post(&theirs, CLAIMS, with(business(number, ONE), &fields)).await?;
            placed(&rig.admin, &claim, place).await?;
        }
        assert_eq!(rig.decide().await?, 6);
        let decided: Vec<Decided> = sqlx::query_as(
            "SELECT c.registration_number, c.state, c.state_reason, d.matched_by, c.sector FROM member.claim c \
             JOIN member.claim_decision d USING (claim_id) ORDER BY c.registration_number",
        )
        .fetch_all(&rig.admin)
        .await?;
        let row = |number: &str, state: &str, reason: Option<&str>, by: Option<&str>, sector: Option<&str>| {
            let own = |text: Option<&str>| text.map(str::to_owned);
            (number.to_owned(), state.to_owned(), own(reason), own(by), own(sector))
        };
        assert_eq!(
            decided,
            [
                row("9999900001", "joined", None, None, None),
                row("9999900002", "waiting", Some("address_unchecked"), None, None),
                row("9999900004", "refused", Some("broker_office"), Some("sector"), Some("부동산업")),
                row("9999900005", "refused", Some("broker_office"), Some("trade_name"), None),
                row("9999900006", "waiting", Some("named_in_building"), Some("representative"), None),
                row("9999900007", "joined", None, None, None),
            ]
        );
        let staff = rig.staff("staff-1")?;
        let (_, page) = rig.get(&staff, "/v1/staff/claims").await?;
        let waits: Vec<&Value> = page["items"].as_array().ok_or("no claims")?.iter().map(|one| &one["waits_for"]).collect();
        assert_eq!(waits, ["address_unchecked", "named_in_building"], "the oldest first");
        let one = format!("/v1/staff/claims/{}", claim_id(&page["items"][1])?);
        let (_, met) = rig.get(&staff, &one).await?;
        assert_eq!(met["roster_office"], json!({ "registration_number": "합성1", "units_compared": false }));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn only_a_claim_that_may_be_at_a_roster_office_of_that_name_waits_for_its_place() -> TestResult
{
    run_in_production_database("member_claim_waits_for_its_place", |admin| async move {
        let rig = Rig::with(admin, TaxOffice::of(&[ONE])).await?;
        roster_office(&rig.admin).await?;
        let (theirs, _) = person(&rig, "sub-1", ONE).await?;
        // Where the data API finds each address: in another 시군구, in the office's, at the office itself by a code
        // of before and by the place's number now, and nowhere.
        rows::one_place(&rig.admin, "place-of-office", "place-now").await?;
        let server = MockServer::start().await;
        for (road, sigungu_code, place_id) in [
            ("예시로 1", "99998", "a-place"),
            ("예시로 2", SIGUNGU, "a-place"),
            ("예시로 3", "99998", "place-now"),
        ] {
            let pnu = format!("{sigungu_code}00000100010000");
            let address = format!("예시도 예시시 {road}");
            let lot = json!({ "pnu": pnu, "place_id": place_id, "label": address, "matched": "exact" });
            Mock::given(query_param("q", address))
                .respond_with(ResponseTemplate::new(200).set_body_json(json!({ "lots": [lot] })))
                .mount(&server)
                .await;
        }
        let mut decider = Decider::of(&rig.state);
        decider.addresses = Some(Arc::new(AddressBook::new(&server.uri())?));
        let mut claims = Vec::new();
        for (number, road, trade_name) in [
            ("9999900001", "예시로 1", "합성 상회"),
            ("9999900004", "예시로 2", "합성 상회"),
            ("9999900005", "예시로 3", "합성 상회"),
            ("9999900006", "예시로 4", "합성 상회"),
            // A broker's trade name is one's in whatever building.
            ("9999900007", "예시로 1", "합성 공인중개사사무소"),
        ] {
            let fields = [
                ("address", json!(format!("예시도 예시시 {road}, 3층"))),
                ("trade_name", json!(trade_name)),
            ];
            let claim = with(business(number, ONE), &fields);
            claims.push(rig.post(&theirs, CLAIMS, claim).await?.1);
        }
        assert_eq!((decider.pass().await?, decider.pass().await?), (1, 0));
        let states = || async {
            sqlx::query_scalar::<_, String>(
                "SELECT c.state || (SELECT count(*) FROM member.claim_decision d WHERE d.claim_id = c.claim_id) \
                 FROM member.claim c ORDER BY c.registration_number",
            )
            .fetch_all(&rig.admin)
            .await
        };
        assert_eq!(states().await?, ["joined1", "checking0", "checking0", "checking0", "checking0"]);
        assert_eq!(decider.for_the_lane.lock().map(|known| known.len()).ok(), Some(4));
        // The lane places them all: the one decided is not decided again.
        for claim in &claims {
            placed(&rig.admin, claim, Some("a-place")).await?;
        }
        assert_eq!((decider.pass().await?, decider.pass().await?), (4, 0));
        assert_eq!(states().await?, ["joined1", "joined1", "joined1", "joined1", "joined1"]);
        // None of them is remembered once it waits no more.
        assert_eq!(decider.for_the_lane.lock().map(|known| known.len()).ok(), Some(0));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// Three claims on one business, in order: split, each part would build the same state again.
#[allow(clippy::too_many_lines)]
async fn staff_decide_a_claim_once_and_end_an_earlier_representative_only_with_a_reason(
) -> TestResult {
    run_in_production_database("member_business_review", |admin| async move {
        let office = TaxOffice::of(&[ONE, OTHER]);
        let rig = Rig::with(admin, office.clone()).await?;
        let staff = rig.staff("staff-1")?;
        // The old Gongzzang's 대표: no name of theirs was kept, so the tax office cannot be asked of them.
        let imported = member(&rig.admin, "sub-old", "합성 옛 대표").await?;
        let organization = rows::organization(&rig.admin, Kind::Business, "9999900001").await?;
        rows::place(&rig.admin, organization, imported, Role::Representative, "import").await?;
        let (first, first_id) = person(&rig, "sub-1", ONE).await?;
        let (_, claim) = rig.post(&first, CLAIMS, business("9999900001", ONE)).await?;
        placed(&rig.admin, &claim, None).await?;
        assert_eq!(rig.decide().await?, 1);
        let path = format!("/v1/staff/claims/{}", claim_id(&claim)?);
        let (_, seen) = rig.get(&staff, &path).await?;
        assert_eq!(seen["waits_for"], "other_representative");
        assert_eq!(
            seen["representatives"],
            json!([{ "member_id": imported, "member_name": "합성 옛 대표", "still_represents": "cannot_ask", "asked_at": null }])
        );
        assert_eq!(seen["member_name"], ONE);
        // The member is told that it waits, not why.
        let (_, theirs) = rig.get(&first, CLAIMS).await?;
        assert_eq!((&theirs[0]["state"], &theirs[0]["next_step"]), (&json!("waiting"), &json!(null)));
        assert!(!theirs.to_string().contains("representative"));

        let stale = json!({ "decision": "refuse", "reason": "other", "note": "합성 메모", "fingerprint": "0" });
        let answer = rig.post(&staff, &path, stale).await?;
        assert_eq!((answer.0, &answer.1["code"]), (409, &json!("changed")));
        let end = json!({ "decision": "approve", "end_earlier_representatives": true });
        let answer = decide(&rig, &staff, &path, end.clone()).await?;
        assert_eq!((answer.0, &answer.1["code"]), (422, &json!("end_reason_missing")));
        assert_eq!(holders(&rig.admin, "9999900001").await?, [imported]);
        let answer = decide(&rig, &staff, &path, with(end.clone(), &[("end_reason", json!("confirmed"))])).await?;
        assert_eq!((answer.0, &answer.1["state"]), (200, &json!("joined")), "{}", answer.1);
        assert_eq!(answer.1["decisions"][1]["decided_by_staff_id"], "staff-1");
        assert_eq!(holders(&rig.admin, "9999900001").await?, [first_id]);
        assert_eq!(taken_over(&rig.admin, imported).await?, ["staff"]);
        let answer = decide(&rig, &staff, &path, end.clone()).await?;
        assert_eq!((answer.0, &answer.1["code"]), (409, &json!("not_waiting")));

        // The owner's temporary member proves no name: beside a 대표 the tax office still has, theirs waits. Once it says
        // that one is none now, staff end them with no reason of their own.
        let trial = member(&rig.admin, "sub-trial", OTHER).await?;
        marked(&rig.admin, trial, "temporary").await?;
        let (token, second) = (rig.member("sub-trial")?, business("9999900001", OTHER));
        let (_, claim) = rig.post(&token, CLAIMS, second.clone()).await?;
        placed(&rig.admin, &claim, None).await?;
        assert_eq!(rig.decide().await?, 1);
        let path = format!("/v1/staff/claims/{}", claim_id(&claim)?);
        let (_, seen) = rig.get(&staff, &path).await?;
        assert_eq!((&seen["test_member"], &seen["representatives"][0]["still_represents"]), (&json!(true), &json!("yes")));
        for (names, said, now) in [
            (&[OTHER][..], Some(Registered::Open), "no"),
            (&[OTHER], None, "no_answer"),
            (&[OTHER], Some(Registered::Open), "no"),
        ] {
            office.represented_by(names);
            office.says("9999900001", said);
            let (status, seen) = rig.post(&staff, &format!("{path}/ask-representatives"), json!({})).await?;
            assert_eq!((status, &seen["representatives"][0]["still_represents"]), (200, &json!(now)));
        }
        assert_eq!(decide(&rig, &staff, &path, end).await?.0, 200);
        assert_eq!(holders(&rig.admin, "9999900001").await?, [trial]);

        // Refused: the member hears only what to do next, and the note is staff's alone.
        rows::place(&rig.admin, organization, imported, Role::Representative, "import").await?;
        office.represented_by(&[ONE, OTHER]);
        let (_, claim) = rig.post(&first, CLAIMS, business("9999900001", ONE)).await?;
        placed(&rig.admin, &claim, None).await?;
        assert_eq!(rig.decide().await?, 1);
        let path = format!("/v1/staff/claims/{}", claim_id(&claim)?);
        let refuse = json!({ "decision": "refuse", "reason": "other_representative" });
        let answer = decide(&rig, &staff, &path, refuse).await?;
        assert_eq!((answer.0, &answer.1["refusal_reason"]), (200, &json!("other_representative")));
        let (_, theirs) = rig.get(&first, CLAIMS).await?;
        assert_eq!((&theirs[0]["state"], &theirs[0]["next_step"]), (&json!("refused"), &json!("contact_us")));
        assert!(!theirs.to_string().contains("other_representative") && !theirs.to_string().contains("메모"));
        let heard: Vec<(MemberId, String)> = sqlx::query_as(
            "SELECT member_id, kind FROM member.notification WHERE target_kind = 'business_claim' ORDER BY notification_id",
        )
        .fetch_all(&rig.admin)
        .await?;
        let approved = "business_claim_approved".to_owned();
        assert_eq!(heard, [(first_id, approved.clone()), (trial, approved), (first_id, "business_claim_refused".to_owned())]);
        assert!(rows::told_in_other_words(&rig.admin).await?.is_empty());
        // The audit names who decided, never the note.
        let noted: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM audit.event WHERE coalesce(after::text, '') LIKE '%합성%'",
        )
        .fetch_one(&rig.admin)
        .await?;
        assert_eq!(noted, 0);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One agent's story from refusals to staff's approval, in order.
#[allow(clippy::too_many_lines)]
async fn a_representatives_agent_claims_with_two_papers_and_sends_only_the_wrong_one_again(
) -> TestResult {
    run_in_production_database("member_business_agent", |admin| async move {
        let rig = Rig::with(admin, TaxOffice::of(&[ONE])).await?;
        let staff = rig.staff("staff-1")?;
        let (_, owner) = person(&rig, "sub-1", ONE).await?;
        // The agent's own verification kept no name, and needs none: they name the 대표.
        let agent = member(&rig.admin, "sub-2", "합성 직원").await?;
        verified(&rig.admin, agent, None).await?;
        let token = rig.member("sub-2")?;
        let attorney = rows::paper(&rig.admin, agent, "power_of_attorney", Some("unread")).await?;
        let seal = rows::paper(&rig.admin, agent, "seal_certificate", Some("unsure")).await?;
        let someone_elses = rows::paper(&rig.admin, owner, "seal_certificate", None).await?;
        let plain = business("9999900001", ONE);
        let by = |attorney: DocumentId, seal: DocumentId| {
            let papers = json!({ "power_of_attorney_id": attorney, "seal_certificate_id": seal });
            with(business("9999900001", ONE), &[("delegated", papers)])
        };
        for wrong in [
            by(attorney, someone_elses),
            by(seal, attorney),
            with(
                by(attorney, seal),
                &[("certificate_id", json!(Uuid::now_v7()))],
            ),
        ] {
            let answer = rig.post(&token, CLAIMS, wrong).await?;
            assert_eq!(
                (answer.0, &answer.1["code"]),
                (422, &json!("paper_not_theirs"))
            );
        }
        let answer = rig.post(&token, CLAIMS, plain).await?;
        assert_eq!(
            (answer.0, &answer.1["code"]),
            (403, &json!("not_verified")),
            "they claim as the 대표 themself"
        );
        let (_, claim) = rig.post(&token, CLAIMS, by(attorney, seal)).await?;
        placed(&rig.admin, &claim, None).await?;
        assert_eq!(rig.decide().await?, 1);

        let claim_id = claim_id(&claim)?;
        let path = format!("/v1/staff/claims/{claim_id}");
        let (_, seen) = rig.get(&staff, &path).await?;
        assert_eq!(
            (&seen["waits_for"], &seen["masking_waits"]),
            (&json!("delegated"), &json!(true))
        );
        assert_eq!(seen["document_ids"], json!([attorney, seal]));
        // Not while a number may still show on one of its papers.
        let refuse = json!({ "decision": "refuse", "reason": "power_of_attorney_wrong" });
        for paper in [attorney, seal] {
            let answer = decide(&rig, &staff, &path, refuse.clone()).await?;
            assert_eq!(
                (answer.0, &answer.1["code"]),
                (409, &json!("masking_waits"))
            );
            sqlx::query(
                "UPDATE member.document_reading SET waits_for = NULL WHERE document_id = $1",
            )
            .bind(paper)
            .execute(&rig.admin)
            .await?;
        }
        assert_eq!(decide(&rig, &staff, &path, refuse).await?.0, 200);
        let (_, theirs) = rig.get(&token, CLAIMS).await?;
        assert_eq!(theirs[0]["next_step"], "replace_power_of_attorney");

        let again = format!("{CLAIMS}/{claim_id}/papers");
        let better = rows::paper(&rig.admin, agent, "power_of_attorney", None).await?;
        let theirs = rows::paper(&rig.admin, owner, "power_of_attorney", None).await?;
        let answer = rig
            .post(&token, &again, json!({ "power_of_attorney_id": theirs }))
            .await?;
        assert_eq!(
            (answer.0, &answer.1["code"]),
            (422, &json!("paper_not_theirs"))
        );
        let answer = rig
            .post(&token, &again, json!({ "seal_certificate_id": seal }))
            .await?;
        assert_eq!(
            (answer.0, &answer.1["code"]),
            (422, &json!("values_invalid")),
            "the seal certificate was right"
        );
        let (status, claim) = rig
            .post(&token, &again, json!({ "power_of_attorney_id": better }))
            .await?;
        assert_eq!((status, &claim["state"]), (200, &json!("waiting")));
        let answer = rig
            .post(&token, &again, json!({ "power_of_attorney_id": better }))
            .await?;
        assert_eq!(
            (answer.0, &answer.1["code"]),
            (409, &json!("papers_not_replaceable"))
        );
        let approve = json!({ "decision": "approve", "end_earlier_representatives": false });
        let (status, seen) = decide(&rig, &staff, &path, approve).await?;
        assert_eq!(
            (status, &seen["state"], &seen["document_ids"]),
            (200, &json!("joined"), &json!([better, seal]))
        );
        let steps: Vec<&Value> = seen["decisions"]
            .as_array()
            .ok_or("no steps")?
            .iter()
            .map(|step| &step["state"])
            .collect();
        assert_eq!(steps, ["waiting", "refused", "waiting", "joined"]);
        assert_eq!(holders(&rig.admin, "9999900001").await?, [agent]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_certificate_with_several_representatives_leaves_the_claim_to_staff_or_asks_for_them_all(
) -> TestResult {
    run_in_production_database("member_co_representatives", |admin| async move {
        // The tax office has the other 대표 alone.
        let rig = Rig::with(admin, TaxOffice::of(&[OTHER])).await?;
        let (theirs, member_id) = person(&rig, "sub-1", ONE).await?;
        let names = |names: &[&str], missing: bool| {
            let values: Vec<Value> = names
                .iter()
                .map(|name| json!({ "field": "representative", "text": name, "confidence": 99.0, "region": null }))
                .collect();
            json!({ "values": values, "representatives_missing": missing })
        };
        for (values, state, next) in [
            (names(&[ONE], false), "refused", "check_values"),
            (names(&[OTHER], false), "refused", "check_values"),
            (names(&[ONE], true), "refused", "show_all_representatives"),
            (names(&[ONE, OTHER], false), "checking", ""),
        ] {
            let certificate = rows::paper(&rig.admin, member_id, "business_certificate", None).await?;
            rows::read(&rig.admin, (certificate, member_id), &values).await?;
            let claim = with(business("9999900001", ONE), &[("certificate_id", json!(certificate))]);
            let answer = rig.post(&theirs, CLAIMS, claim).await?;
            assert_eq!(told(&answer), (200, state, next), "{values}");
            if state == "checking" {
                placed(&rig.admin, &answer.1, None).await?;
            }
        }
        assert_eq!(rig.decide().await?, 1);
        let waits: String = sqlx::query_scalar("SELECT state_reason FROM member.claim WHERE state = 'waiting'")
            .fetch_one(&rig.admin)
            .await?;
        assert_eq!(waits, "co_representative");
        // Each asked the tax office, so each counts.
        let counted: i64 = sqlx::query_scalar("SELECT count(*) FROM member.refused_attempt")
            .fetch_one(&rig.admin)
            .await?;
        assert_eq!(counted, 3);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn only_the_owners_temporary_member_claims_without_a_verification_one_claim_at_a_time(
) -> TestResult {
    run_in_production_database("member_trial_claim", |admin| async move {
        let office = TaxOffice::of(&[ONE]);
        let rig = Rig::with(admin, office.clone()).await?;
        for (sub, kind) in [
            ("plain", None),
            ("load", Some("load")),
            ("trial", Some("temporary")),
        ] {
            let member_id = member(&rig.admin, sub, "합성 회원").await?;
            if let Some(kind) = kind {
                marked(&rig.admin, member_id, kind).await?;
            }
        }
        for sub in ["plain", "load"] {
            let answer = rig
                .post(&rig.member(sub)?, CLAIMS, business("9999900001", ONE))
                .await?;
            assert_eq!(
                (answer.0, &answer.1["code"]),
                (403, &json!("not_verified")),
                "{sub}"
            );
        }
        // The tax office is asked by the name written all the same. One claim is answered at a time, so that the day's
        // limit counts each.
        let trial = rig.member("trial")?;
        office.slow.store(true, Ordering::Relaxed);
        let (one, other) = tokio::join!(
            rig.post(&trial, CLAIMS, business("9999900001", ONE)),
            rig.post(&trial, CLAIMS, business("9999900001", ONE))
        );
        let mut statuses = [one?.0, other?.0];
        statuses.sort_unstable();
        assert_eq!(statuses, [200, 429]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_offices_member_claims_no_business_and_a_businesss_member_no_office() -> TestResult {
    run_in_production_database("member_office_or_business", |admin| async move {
        let rig = Rig::with(admin, TaxOffice::of(&[ONE])).await?;
        let number = "99999-2099-00001";
        let load = rows::load(&rig.admin).await?;
        rows::roster_office(&rig.admin, load, number, "영업중").await?;
        rows::roster_person(&rig.admin, load, number, (OTHER, "공인중개사", Some("대표"))).await?;
        let (broker, broker_id) = person(&rig, "sub-1", ONE).await?;
        let office = rows::organization(&rig.admin, Kind::Brokerage, number).await?;
        rows::place(&rig.admin, office, broker_id, Role::Broker, "staff").await?;
        let answer = rig.post(&broker, CLAIMS, business("9999900001", ONE)).await?;
        assert_eq!(told(&answer), (200, "refused", "leave_first"));

        let (lister, lister_id) = person(&rig, "sub-2", OTHER).await?;
        let firm = rows::organization(&rig.admin, Kind::Business, "9999900004").await?;
        rows::place(&rig.admin, firm, lister_id, Role::Representative, "nts").await?;
        let claim = json!({ "kind": "brokerage", "registration_number": number, "representative_name": OTHER });
        assert_eq!(told(&rig.post(&lister, CLAIMS, claim).await?), (200, "refused", "leave_first"));
        // By an invite no more than by a claim, and by staff neither.
        let representative = member(&rig.admin, "sub-3", "합성 회원").await?;
        rows::place(&rig.admin, office, representative, Role::Representative, "staff").await?;
        let (_, invite) = rig.get(&rig.member("sub-3")?, &format!("/v1/organizations/{office}/invite")).await?;
        let join = format!("/v1/invites/{}/join", invite["code"].as_str().ok_or("no code")?);
        let answer = rig.post(&lister, &join, json!({ "name": OTHER })).await?;
        assert_eq!((answer.0, &answer.1["code"]), (409, &json!("in_other_kind")));
        let placement = json!({ "kind": "business", "registration_number": "9999900004", "role": "representative", "note": "합성 메모" });
        let memberships = format!("/v1/staff/members/{broker_id}/memberships");
        let answer = rig.post(&rig.staff("staff-1")?, &memberships, placement).await?;
        assert_eq!((answer.0, &answer.1["code"]), (409, &json!("in_other_kind")));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One story: two claims wait, one is put right, and the roster's load decides the other.
#[allow(clippy::too_many_lines)]
async fn an_office_the_roster_does_not_have_yet_is_claimed_by_waiting_for_it() -> TestResult {
    run_in_production_database("member_office_awaited", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        let claim = |number: &str, name: &str| {
            json!({ "kind": "brokerage", "registration_number": number, "representative_name": name })
        };
        let (number, mistyped) = ("99999-2099-00001", "99999-2099-0001");
        let (owner, owner_id) = person(&rig, "sub-1", ONE).await?;
        // A name that is not theirs waits for nothing.
        let other = rig.post(&owner, CLAIMS, claim(number, OTHER)).await?;
        assert_eq!(told(&other), (200, "refused", "verify_again"));
        // The number put right takes the place of the one before, and claimed again is the same claim.
        let first = rig.post(&owner, CLAIMS, claim(mistyped, ONE)).await?;
        assert_eq!(told(&first), (200, "checking", ""));
        let waits = rig.post(&owner, CLAIMS, claim(number, ONE)).await?;
        assert_eq!(told(&waits), (200, "checking", ""));
        let again = rig.post(&owner, CLAIMS, claim(number, ONE)).await?;
        assert_eq!(again.1["claim_id"], waits.1["claim_id"]);
        let (_, all) = rig.get(&owner, CLAIMS).await?;
        let states: Vec<_> = (0..2).map(|at| all[at]["state"].as_str()).collect();
        assert_eq!(states, [Some("checking"), Some("refused")]);
        assert_eq!(rig.decide().await?, 0, "the roster has no such office yet");
        let staff = rig.staff("staff-1")?;
        let (_, listed) = rig.get(&staff, "/v1/staff/claims").await?;
        assert_eq!(listed["items"], json!([]), "it waits for no one's decision");
        // Another waits for an office the load has under another 대표, and one for a number that never comes.
        let (other, other_id) = person(&rig, "sub-2", OTHER).await?;
        let theirs = "99999-2099-00002";
        assert_eq!(told(&rig.post(&other, CLAIMS, claim(theirs, OTHER)).await?), (200, "checking", ""));
        let (late, late_id) = person(&rig, "sub-3", ONE).await?;
        assert_eq!(told(&rig.post(&late, CLAIMS, claim(mistyped, ONE)).await?), (200, "checking", ""));
        sqlx::query("UPDATE member.claim SET recorded_at = now() - interval '31 days' WHERE member_id = $1")
            .bind(late_id)
            .execute(&rig.admin)
            .await?;
        let load = rows::load(&rig.admin).await?;
        for office in [number, theirs] {
            rows::roster_office(&rig.admin, load, office, "영업중").await?;
            rows::roster_person(&rig.admin, load, office, (ONE, "공인중개사", Some("대표"))).await?;
        }
        assert_eq!(rig.decide().await?, 3);
        assert_eq!(rig.decide().await?, 0, "each is decided once");
        for (who, member_id, state, news) in [
            (&owner, owner_id, "joined", "business_claim_approved"),
            (&other, other_id, "refused", "business_claim_refused"),
            (&late, late_id, "refused", "business_claim_refused"),
        ] {
            let (_, claims) = rig.get(who, CLAIMS).await?;
            assert_eq!(claims[0]["state"], json!(state));
            let told: Vec<(String, String)> = sqlx::query_as(
                "SELECT kind, detail->>'verified_by' FROM member.notification WHERE member_id = $1",
            )
            .bind(member_id)
            .fetch_all(&rig.admin)
            .await?;
            assert_eq!(told, [(news.to_owned(), "roster".to_owned())]);
        }
        assert!(rows::told_in_other_words(&rig.admin).await?.is_empty());
        assert_eq!(holders(&rig.admin, number).await?, [owner_id]);
        assert_eq!(holders(&rig.admin, theirs).await?, Vec::<MemberId>::new());
        // An office the roster has, under another name, is refused at once.
        let known = rig.post(&late, CLAIMS, claim(theirs, ONE)).await?;
        assert_eq!(told(&known).1, "joined");
        let unknown = rig.post(&other, CLAIMS, claim(theirs, OTHER)).await?;
        assert_eq!(told(&unknown), (200, "refused", "check_values"));
        Ok(())
    })
    .await
}
