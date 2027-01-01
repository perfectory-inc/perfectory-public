//! A business is a person or a corporation, whatever workplaces it has: who joins the one that is here by another
//! workplace's number, on the migrated store with a stand-in tax office; and that its id, and so its listings, stay.

mod shared;

use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_member_api::{membership::Role, nts::Registered};
use foundation_shared_kernel::{ClaimId, ListingId, OrganizationId};
use serde_json::{json, Value};
use shared::{
    claims::{
        business, claim_id, decide, holders, organization_id, person, placed, told, with, CLAIMS,
        ONE, OTHER,
    },
    rows,
    service::{Rig, TaxOffice},
};
use sqlx::PgPool;
use uuid::Uuid;

/// One corporation: its head office, the number its workplaces have since they report as one, and two branches.
const HEAD: &str = "9998100001";
const AS_ONE: &str = "9998600001";
const BRANCH: &str = "9998500001";
const BRANCH_2: &str = "9998500002";
const CORPORATION: &str = "1101111234569";

/// The tax office with `corporation`'s numbers, each with its own 대표.
fn office(numbers: &[(&str, &[&str])]) -> std::sync::Arc<TaxOffice> {
    let office = TaxOffice::of(&[ONE, OTHER]);
    for (number, names) in numbers {
        office.holds(number, CORPORATION, names);
    }
    office
}

/// `name`'s claim to the corporation's workplace `number`.
fn of_corporation(number: &str, name: &str) -> Value {
    with(
        business(number, name),
        &[("corporate_registration_number", json!(CORPORATION))],
    )
}

/// A claim made, its address placed nowhere, and decided: as its member then sees it.
async fn claimed(rig: &Rig, token: &str, claim: Value) -> TestResult<Value> {
    let (status, made) = rig.post(token, CLAIMS, claim).await?;
    assert_eq!(
        (status, &made["state"]),
        (200, &json!("checking")),
        "{made}"
    );
    placed(&rig.admin, &made, None).await?;
    assert_eq!(rig.decide().await?, 1);
    let (_, claims) = rig.get(token, CLAIMS).await?;
    Ok(claims[0].clone())
}

/// `number` was closed into its head office's.
async fn moved(pool: &PgPool, number: &str) -> TestResult {
    sqlx::query(
        "INSERT INTO member.workplace_standing (registration_number, standing, checked_at) \
         VALUES ($1, 'merged', clock_timestamp())",
    )
    .bind(number)
    .execute(pool)
    .await?;
    Ok(())
}

/// Each business here and its workplaces' numbers.
async fn businesses(pool: &PgPool) -> TestResult<Vec<(OrganizationId, Vec<String>)>> {
    Ok(sqlx::query_as(
        "SELECT organization_id, array_agg(registration_number ORDER BY registration_number) \
         FROM member.workplace GROUP BY 1 ORDER BY 2",
    )
    .fetch_all(pool)
    .await?)
}

/// How a business stands.
async fn stands(pool: &PgPool, organization: OrganizationId) -> TestResult<String> {
    Ok(sqlx::query_scalar(
        "SELECT standing FROM member.organization_standing WHERE organization_id = $1",
    )
    .bind(organization)
    .fetch_one(pool)
    .await?)
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_corporations_number_alone_lets_no_one_in() -> TestResult {
    run_in_production_database("member_company_outsider", |admin| async move {
        let rig = Rig::with(admin, office(&[(HEAD, &[ONE])])).await?;
        let (owner, owner_id) = person(&rig, "sub-1", ONE).await?;
        // A corporation's number is asked for: a workplace that says none would be a business of its own.
        let without = rig.post(&owner, CLAIMS, business(HEAD, ONE)).await?;
        assert_eq!(
            (without.0, &without.1["code"]),
            (422, &json!("corporate_number_missing"))
        );
        assert_eq!(
            claimed(&rig, &owner, of_corporation(HEAD, ONE)).await?["state"],
            "joined"
        );

        // Another person of the corporation, or with a business of their own, writes its number.
        let (other, other_id) = person(&rig, "sub-2", OTHER).await?;
        let at_head = rig
            .post(&other, CLAIMS, of_corporation(HEAD, OTHER))
            .await?;
        assert_eq!(told(&at_head).1, "refused");
        let own = claimed(&rig, &other, of_corporation("9999900001", OTHER)).await?;
        assert_eq!(own["state"], "joined");
        assert_eq!(holders(&rig.admin, HEAD).await?, [owner_id]);
        assert_eq!(holders(&rig.admin, "9999900001").await?, [other_id]);
        assert_eq!(businesses(&rig.admin).await?.len(), 2);
        // Nor does a corporation's own certificate with this one's number: the tax office has another.
        let office = office(&[(HEAD, &[ONE])]);
        office.holds("9998700009", "1101119999999", &[OTHER]);
        let rig = Rig::with(rig.admin.clone(), office).await?;
        let other = rig.member("sub-2")?;
        let theirs = rig
            .post(&other, CLAIMS, of_corporation("9998700009", OTHER))
            .await?;
        assert_eq!(told(&theirs).1, "refused");
        assert_eq!(holders(&rig.admin, HEAD).await?, [owner_id]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_branch_joins_its_company_when_the_head_office_has_the_claimant_too() -> TestResult {
    run_in_production_database("member_company_branch", |admin| async move {
        let (co, manager) = ("합성 공동", "합성 지점장");
        let office = office(&[(HEAD, &[ONE, co]), (BRANCH, &[co]), (BRANCH_2, &[manager])]);
        let rig = Rig::with(admin, office.clone()).await?;
        let staff = rig.staff("staff-1")?;
        let (owner, owner_id) = person(&rig, "sub-1", ONE).await?;
        let first = claimed(&rig, &owner, of_corporation(HEAD, ONE)).await?;
        // The head office's other 대표, by a branch.
        let (token, co_id) = person(&rig, "sub-2", co).await?;
        let joined = claimed(&rig, &token, of_corporation(BRANCH, co)).await?;
        assert_eq!(joined["state"], "joined");
        assert_eq!(joined["organization_id"], first["organization_id"]);
        assert_eq!(holders(&rig.admin, HEAD).await?, [owner_id, co_id]);

        // A branch's own manager waits, told what is looked at and no one's name.
        let (token, manager_id) = person(&rig, "sub-3", manager).await?;
        let waits = claimed(&rig, &token, of_corporation(BRANCH_2, manager)).await?;
        assert_eq!(
            (
                &waits["state"],
                &waits["being_checked"],
                &waits["organization_id"]
            ),
            (&json!("waiting"), &json!("authority"), &json!(null))
        );
        assert_eq!(holders(&rig.admin, HEAD).await?, [owner_id, co_id]);
        let path = format!("/v1/staff/claims/{}", claim_id(&waits)?);
        let (_, seen) = rig.get(&staff, &path).await?;
        assert_eq!(seen["waits_for"], "head_office");
        assert_eq!(seen["joins"]["organization_id"], first["organization_id"]);
        assert_eq!(
            seen["joins"]["workplaces"].as_array().map(Vec::len),
            Some(2)
        );
        assert_eq!(seen["representatives"].as_array().map(Vec::len), Some(2));
        // Staff who saw their papers let them in, and no one ends.
        let approve = json!({ "decision": "approve", "end_earlier_representatives": false });
        let answer = decide(&rig, &staff, &path, approve).await?;
        assert_eq!(
            (answer.0, &answer.1["state"]),
            (200, &json!("joined")),
            "{}",
            answer.1
        );
        assert_eq!(
            holders(&rig.admin, HEAD).await?,
            [owner_id, co_id, manager_id]
        );
        let [(_, numbers)] = &businesses(&rig.admin).await?[..] else {
            return Err("one corporation is one business".into());
        };
        assert_eq!(numbers, &[HEAD, BRANCH, BRANCH_2]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn who_is_no_longer_a_branchs_stays_while_the_head_office_has_them() -> TestResult {
    run_in_production_database("member_company_branch_changed", |admin| async move {
        let office = office(&[(HEAD, &[ONE, OTHER]), (BRANCH, &[ONE])]);
        let rig = Rig::with(admin, office.clone()).await?;
        let (owner, owner_id) = person(&rig, "sub-1", ONE).await?;
        claimed(&rig, &owner, of_corporation(HEAD, ONE)).await?;
        claimed(&rig, &owner, of_corporation(BRANCH, ONE)).await?;
        let (token, other_id) = person(&rig, "sub-2", OTHER).await?;
        office.holds(BRANCH, CORPORATION, &[OTHER]);
        let joined = claimed(&rig, &token, of_corporation(BRANCH, OTHER)).await?;
        assert_eq!(joined["state"], "joined");
        assert_eq!(holders(&rig.admin, HEAD).await?, [owner_id, other_id]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_head_office_with_no_answer_of_the_tax_office_leaves_a_branch_to_staff() -> TestResult {
    run_in_production_database("member_company_no_answer", |admin| async move {
        let office = office(&[(HEAD, &[ONE, OTHER]), (BRANCH, &[OTHER])]);
        let rig = Rig::with(admin, office.clone()).await?;
        let (owner, owner_id) = person(&rig, "sub-1", ONE).await?;
        claimed(&rig, &owner, of_corporation(HEAD, ONE)).await?;
        let (token, _) = person(&rig, "sub-2", OTHER).await?;
        let (_, made) = rig
            .post(&token, CLAIMS, of_corporation(BRANCH, OTHER))
            .await?;
        placed(&rig.admin, &made, None).await?;
        office.says(HEAD, None);
        assert_eq!(rig.decide().await?, 1);
        let (_, claims) = rig.get(&token, CLAIMS).await?;
        assert_eq!(claims[0]["state"], "waiting");
        assert_eq!(holders(&rig.admin, HEAD).await?, [owner_id]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One branch's people from before the head office came to what staff decide of each.
#[allow(clippy::too_many_lines)]
async fn a_head_office_that_comes_after_its_branch_joins_at_once_and_its_people_are_looked_at(
) -> TestResult {
    run_in_production_database("member_company_head_after", |admin| async move {
        let (manager, second) = ("합성 지점장", "합성 둘째 지점장");
        let office = office(&[(HEAD, &[ONE, OTHER]), (BRANCH, &[manager, second, OTHER])]);
        let rig = Rig::with(admin, office).await?;
        let staff = rig.staff("staff-1")?;
        // With no head office known, a branch is a business as its number says.
        let mut branch = Vec::new();
        for (sub, name) in [("sub-1", manager), ("sub-2", second), ("sub-3", OTHER)] {
            let (token, member_id) = person(&rig, sub, name).await?;
            let claim = claimed(&rig, &token, of_corporation(BRANCH, name)).await?;
            assert_eq!(claim["state"], "joined");
            branch.push((token, member_id, claim_id(&claim)?));
        }
        let company = businesses(&rig.admin).await?[0].0;
        let listing = ListingId::now_v7();
        let whose = (branch[0].1, Some(company));
        rows::listing(&rig.admin, listing, (1, "published", "none"), whose, 0).await?;

        // The head office's 대표 joins at once, and keeps no one out.
        let (owner, owner_id) = person(&rig, "sub-4", ONE).await?;
        let head = claimed(&rig, &owner, of_corporation(HEAD, ONE)).await?;
        assert_eq!(
            (&head["state"], organization_id(&head)?),
            (&json!("joined"), company)
        );
        let everyone = [branch[0].1, branch[1].1, branch[2].1, owner_id];
        assert_eq!(holders(&rig.admin, HEAD).await?, everyone);
        // Who the head office has too is done; the others are staff's to look at, in the business meanwhile.
        let mut after = Vec::new();
        for (token, _, _) in &branch {
            let (_, claims) = rig.get(token, CLAIMS).await?;
            after.push(claims[0]["state"].clone());
        }
        assert_eq!(after, ["waiting", "waiting", "joined"]);

        let path = |claim: ClaimId| format!("/v1/staff/claims/{claim}");
        let (_, seen) = rig.get(&staff, &path(branch[0].2)).await?;
        assert_eq!(seen["waits_for"], "head_office");
        let approve = json!({ "decision": "approve", "end_earlier_representatives": false });
        let (status, seen) = decide(&rig, &staff, &path(branch[0].2), approve).await?;
        assert_eq!((status, &seen["state"]), (200, &json!("joined")), "{seen}");
        let refuse = json!({ "decision": "refuse", "reason": "not_representative" });
        let (status, seen) = decide(&rig, &staff, &path(branch[1].2), refuse).await?;
        assert_eq!((status, &seen["state"]), (200, &json!("refused")), "{seen}");
        assert_eq!(
            holders(&rig.admin, HEAD).await?,
            [branch[0].1, branch[2].1, owner_id]
        );
        let whose: Option<OrganizationId> =
            sqlx::query_scalar("SELECT organization_id FROM listing.listing WHERE listing_id = $1")
                .bind(listing)
                .fetch_one(&rig.admin)
                .await?;
        assert_eq!(whose, Some(company));
        assert_eq!(businesses(&rig.admin).await?.len(), 1);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_head_office_staff_let_in_leaves_its_branchs_people_to_staff_too() -> TestResult {
    run_in_production_database("member_company_head_by_staff", |admin| async move {
        let manager = "합성 지점장";
        let office = office(&[(HEAD, &[ONE]), (BRANCH, &[manager])]);
        let rig = Rig::with(admin, office).await?;
        let staff = rig.staff("staff-1")?;
        let (branch, manager_id) = person(&rig, "sub-1", manager).await?;
        claimed(&rig, &branch, of_corporation(BRANCH, manager)).await?;

        // A trade name such as a broker office's, at an address nobody placed, waits for staff.
        let (owner, owner_id) = person(&rig, "sub-2", ONE).await?;
        let broker = with(
            of_corporation(HEAD, ONE),
            &[("trade_name", json!("합성 공인중개사사무소"))],
        );
        let head = claimed(&rig, &owner, broker).await?;
        assert_eq!(head["state"], "waiting");
        let path = format!("/v1/staff/claims/{}", claim_id(&head)?);
        let approve = json!({ "decision": "approve", "end_earlier_representatives": false });
        let (status, seen) = decide(&rig, &staff, &path, approve).await?;
        assert_eq!((status, &seen["state"]), (200, &json!("joined")), "{seen}");
        let asked = &seen["representatives"][0]["still_represents"];
        assert_eq!(asked, "not_at_head_office");

        let (_, claims) = rig.get(&branch, CLAIMS).await?;
        assert_eq!(claims[0]["state"], "waiting");
        assert_eq!(holders(&rig.admin, HEAD).await?, [manager_id, owner_id]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_business_stays_itself_when_its_workplaces_report_as_one_or_one_closes() -> TestResult {
    run_in_production_database("member_company_as_one", |admin| async move {
        let office = office(&[
            (HEAD, &[ONE]),
            (BRANCH, &[ONE]),
            (AS_ONE, &[ONE]),
        ]);
        let rig = Rig::with(admin, office.clone()).await?;
        let (owner, _) = person(&rig, "sub-1", ONE).await?;
        let first = claimed(&rig, &owner, of_corporation(HEAD, ONE)).await?;
        claimed(&rig, &owner, of_corporation(BRANCH, ONE)).await?;
        let company = organization_id(&first)?;

        // One workplace closes: the business goes on.
        for (closed, stands_so) in [(&[BRANCH][..], "open"), (&[HEAD, BRANCH], "closed")] {
            for number in closed {
                sqlx::query(
                    "INSERT INTO member.workplace_standing (registration_number, standing, checked_at) \
                     VALUES ($1, 'closed', clock_timestamp())",
                )
                .bind(number)
                .execute(&rig.admin)
                .await?;
            }
            assert_eq!(stands(&rig.admin, company).await?, stands_so);
        }

        // Its numbers are closed into the one it reports by from now on, by which it is the same business.
        office.says(HEAD, Some(Registered::Merged));
        let now = claimed(&rig, &owner, of_corporation(AS_ONE, ONE)).await?;
        assert_eq!((&now["state"], organization_id(&now)?), (&json!("joined"), company));
        assert_eq!(stands(&rig.admin, company).await?, "open");
        // Whom the old number's record names is no 대표 by that, at the number or at a branch.
        office.holds(HEAD, CORPORATION, &[ONE, OTHER]);
        office.holds(BRANCH, CORPORATION, &[ONE, OTHER]);
        let (former, _) = person(&rig, "sub-2", OTHER).await?;
        let old = rig
            .post(&former, CLAIMS, of_corporation(HEAD, OTHER))
            .await?;
        assert_eq!(told(&old), (200, "refused", "claim_head_office"));
        let by_branch = claimed(&rig, &former, of_corporation(BRANCH, OTHER)).await?;
        assert_eq!(by_branch["state"], "waiting");
        assert_eq!(
            businesses(&rig.admin).await?,
            [(company, [HEAD, BRANCH, AS_ONE].map(str::to_owned).to_vec())]
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_persons_moved_number_leads_to_their_own_business_alone() -> TestResult {
    run_in_production_database("member_company_moved", |admin| async move {
        let office = TaxOffice::of(&[ONE]);
        office.says("9999900009", Some(Registered::Open));
        let rig = Rig::with(admin, office).await?;
        let theirs = |number: &str| business(number, ONE);
        let mut made = Vec::new();
        for (sub, was, now) in [
            ("sub-1", "9999900001", "9999900004"),
            ("sub-2", "9999900005", "9999900006"),
            ("sub-3", "9999900007", "9999900009"),
        ] {
            let (token, _) = person(&rig, sub, ONE).await?;
            let first = claimed(&rig, &token, theirs(was)).await?;
            let company = organization_id(&first)?;
            match sub {
                // The 대표 let them in by a 위임장: it is another's business.
                "sub-2" => {
                    let papers = "UPDATE member.claim SET power_of_attorney_id = $2, seal_certificate_id = $3 \
                                  WHERE claim_id = $1";
                    sqlx::query(papers)
                        .bind(claim_id(&first)?)
                        .bind(Uuid::now_v7())
                        .bind(Uuid::now_v7())
                        .execute(&rig.admin)
                        .await?;
                }
                "sub-3" => {
                    let (_, other) = person(&rig, "sub-4", OTHER).await?;
                    let role = Role::Representative;
                    rows::place(&rig.admin, company, other, role, "staff").await?;
                }
                _ => {}
            }
            moved(&rig.admin, was).await?;
            let second = claimed(&rig, &token, theirs(now)).await?;
            assert_eq!(second["state"], "joined", "{second}");
            made.push(organization_id(&second)? == company);
        }
        assert_eq!(made, [true, false, false]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn two_claims_at_once_make_one_company() -> TestResult {
    run_in_production_database("member_company_at_once", |admin| async move {
        let office = office(&[(HEAD, &[ONE]), (AS_ONE, &[OTHER])]);
        let rig = Rig::with(admin, office).await?;
        for (sub, name, number) in [("sub-1", ONE, HEAD), ("sub-2", OTHER, AS_ONE)] {
            let (token, _) = person(&rig, sub, name).await?;
            let (_, made) = rig
                .post(&token, CLAIMS, of_corporation(number, name))
                .await?;
            placed(&rig.admin, &made, None).await?;
        }
        // As two copies of the service would; what one left to the next pass is decided then.
        let (one, other) = tokio::join!(rig.decide(), rig.decide());
        let left = rig.decide().await?;
        assert_eq!(one? + other? + left, 2);
        let companies = businesses(&rig.admin).await?;
        assert_eq!(companies.len(), 1, "{companies:?}");
        Ok(())
    })
    .await
}
