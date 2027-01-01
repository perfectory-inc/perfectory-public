//! Places by address, on the migrated store: an office's 대표 claims it and their people join by its invite code; an office
//! that is not open lets no one in; staff put a member in an organization and end it; and what the listing service hears
//! of a member's place in an organization, a business asked of the tax office at that moment.

mod shared;

use axum::http::Method;
use foundation_disposable_database::{run_in_production_database, TestResult};
use foundation_member_api::{
    membership::{roster::RosterWatch, Role},
    nts::Registered,
    organization::Kind,
};
use foundation_shared_kernel::{MemberId, OrganizationId};
use serde_json::{json, Value};
use shared::{
    rows::{self, told_in_other_words, told_of_places, SIGUNGU},
    service::{ask, left, marked, member, verified, Rig, TaxOffice},
};
use sqlx::PgPool;

const OFFICE: &str = "99999-2099-00001";
const OTHER_OFFICE: &str = "99999-2099-09999";
/// A number two 시군구 gave out.
const TWICE: &str = "99999-2099-00077";
const CLAIMS: &str = "/v1/me/claims";
const HEAD: &str = "합성 대표";
const BROKER: &str = "합성 소속";
const ASSISTANT: &str = "합성 보조";

/// The open office [`OFFICE`] on the roster with its three people, and [`OTHER_OFFICE`] with none of them: its 대표's row
/// there.
async fn roster(pool: &PgPool) -> TestResult<i64> {
    let load = rows::load(pool).await?;
    rows::roster_office(pool, load, OFFICE, "영업중").await?;
    rows::roster_office(pool, load, OTHER_OFFICE, "영업중").await?;
    let head = (HEAD, "공인중개사", Some("대표"));
    let head = rows::roster_person(pool, load, OFFICE, head).await?;
    rows::roster_person(pool, load, OFFICE, (BROKER, "공인중개사", Some("일반"))).await?;
    rows::roster_person(pool, load, OFFICE, (ASSISTANT, "중개보조원", Some("일반"))).await?;
    Ok(head)
}

/// The next load has the office doing business as `status` says.
async fn roster_says(pool: &PgPool, status: &str) -> TestResult {
    let load = rows::load(pool).await?;
    sqlx::query(
        "UPDATE member.real_estate_broker_office SET retired_by_load_id = $1 WHERE retired_by_load_id IS NULL",
    )
    .bind(load)
    .execute(pool)
    .await?;
    rows::roster_office(pool, load, OFFICE, status).await
}

/// The next load has [`OFFICE`] at `road_address` with `phone_number`.
async fn roster_gives(
    pool: &PgPool,
    road_address: Option<&str>,
    phone_number: Option<&str>,
) -> TestResult {
    let load = rows::load(pool).await?;
    sqlx::query(
        "WITH before AS (UPDATE member.real_estate_broker_office SET retired_by_load_id = $1 WHERE retired_by_load_id IS NULL) \
         INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, office_name, \
             status_code, status_name, representative_name, jibun_address, road_address, phone_number, loaded_by_load_id) \
         VALUES ($2, $3, replace($3, '-', ''), '합성 중개사무소', '1', '영업중', $4, '합성시 합성동 1', $5, $6, $1)",
    )
    .bind(load)
    .bind(SIGUNGU)
    .bind(OFFICE)
    .bind(HEAD)
    .bind(road_address)
    .bind(phone_number)
    .execute(pool)
    .await?;
    Ok(())
}

/// A claim to the office `number` by the 대표's `name`.
fn office(number: &str, name: &str) -> Value {
    json!({ "kind": "brokerage", "registration_number": number, "representative_name": name })
}

/// A member who signs in as `sub` and verified as `name`: their token and id.
async fn person(rig: &Rig, sub: &str, name: &str) -> TestResult<(String, MemberId)> {
    let member_id = member(&rig.admin, sub, name).await?;
    verified(&rig.admin, member_id, Some(name)).await?;
    Ok((rig.member(sub)?, member_id))
}

/// The status and the problem's code of an answer.
fn refused(answer: &(u16, Value)) -> (u16, &str) {
    (answer.0, answer.1["code"].as_str().unwrap_or_default())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One office's story, claim to invite to join, in order: split, each part would build the same state again.
#[allow(clippy::too_many_lines)]
async fn an_office_is_claimed_by_its_representative_and_its_people_join_by_its_invite_code(
) -> TestResult {
    run_in_production_database("member_office_claim", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        let roster_row = roster(&rig.admin).await?;
        let (head, head_id) = person(&rig, "sub-1", HEAD).await?;
        let (broker, broker_id) = person(&rig, "sub-2", BROKER).await?;
        // A name other than the one verified, though the office lists it; an office that does not list theirs; and one of
        // the office who is not its 대표: each is refused with what to do next.
        for (who, claim, next) in [
            (&head, office(OFFICE, BROKER), "verify_again"),
            (&head, office(OTHER_OFFICE, HEAD), "check_values"),
            (&broker, office(OFFICE, BROKER), "ask_for_invite"),
        ] {
            let (status, claim) = rig.post(who, CLAIMS, claim).await?;
            assert_eq!((status, &claim["state"], &claim["next_step"]), (200, &json!("refused"), &json!(next)));
        }
        let (_, claim) = rig.post(&head, CLAIMS, office(OFFICE, HEAD)).await?;
        assert_eq!((&claim["state"], &claim["name"]), (&json!("joined"), &json!("합성 중개사무소")));
        // Again, it is the claim that stands; its one version names the roster's row that proved it.
        assert_eq!(rig.post(&head, CLAIMS, office(OFFICE, HEAD)).await?.1["claim_id"], claim["claim_id"]);
        let versions: Vec<(i32, String, String, Option<i64>)> = sqlx::query_as(
            "SELECT version, role, verified_through, roster_person_id FROM member.membership_version",
        )
        .fetch_all(&rig.admin)
        .await?;
        assert_eq!(versions, [(1, "representative".to_owned(), "roster".to_owned(), Some(roster_row))]);

        let organization = claim["organization_id"].as_str().ok_or("no office")?.to_owned();
        let invite = format!("/v1/organizations/{organization}/invite");
        assert_eq!(refused(&rig.get(&broker, &invite).await?), (403, "not_representative"));
        let code = |answer: (u16, Value)| answer.1["code"].as_str().map(str::to_owned).ok_or("no code");
        let first = code(rig.get(&head, &invite).await?)?;
        assert_eq!(code(rig.get(&head, &invite).await?)?, first);
        let (_, to) = rig.get(&broker, &format!("/v1/invites/{}", first.to_lowercase())).await?;
        assert_eq!(to, json!({ "organization_id": organization, "name": "합성 중개사무소" }));
        // Remade, the old code lets no one in.
        let now = code(rig.post(&head, &invite, json!({})).await?)?;
        let join = |code: &str| format!("/v1/invites/{code}/join");
        let nothing = json!({});
        assert_eq!(refused(&rig.post(&broker, &join(&first), nothing.clone()).await?), (422, "unknown_invite"));

        // They join as the roster has them, a name it does not list as the least role; twice changes nothing.
        let (assistant, assistant_id) = person(&rig, "sub-3", ASSISTANT).await?;
        let (stranger, stranger_id) = person(&rig, "sub-4", "합성 아무개").await?;
        for (who, name, role) in [
            (&broker, BROKER, "broker"),
            (&broker, BROKER, "broker"),
            (&assistant, ASSISTANT, "assistant"),
            (&stranger, "합성 아무개", "assistant"),
        ] {
            let (status, place) = rig.post(who, &join(&now), nothing.clone()).await?;
            assert_eq!((status, &place["role"]), (200, &json!(role)), "{name}");
            assert_eq!(place["organization"]["organization_id"], organization.as_str());
        }
        // One whose verification kept no name has none to look for, and is counted no failure.
        let unnamed = member(&rig.admin, "sub-5", BROKER).await?;
        verified(&rig.admin, unnamed, None).await?;
        let unnamed = rig.member("sub-5")?;
        assert_eq!(refused(&rig.post(&unnamed, &join(&now), nothing.clone()).await?), (403, "not_verified"));
        assert_eq!(refused(&rig.post(&unnamed, CLAIMS, office(OFFICE, HEAD)).await?), (403, "not_verified"));

        // The 대표 sees their people, sets a role whatever the roster says, and takes one out.
        let people = format!("/v1/organizations/{organization}/members");
        assert_eq!(refused(&rig.get(&broker, &people).await?), (403, "not_representative"));
        let (_, seen) = rig.get(&head, &people).await?;
        let roles: Vec<&Value> = seen.as_array().ok_or("no people")?.iter().map(|one| &one["role"]).collect();
        assert_eq!(roles, ["representative", "broker", "assistant", "assistant"]);
        assert_eq!(seen[1]["contact_hint"], "m***@e***.com");
        assert_eq!(seen[1]["name"], BROKER, "the name their verification gave");
        let on_roster: Vec<&Value> = seen.as_array().ok_or("no people")?.iter().map(|one| &one["roster"]).collect();
        let word = |division: &str, role: &str| json!({ "division": division, "role": role });
        let (theirs, assists) = (word("공인중개사", "broker"), word("중개보조원", "assistant"));
        assert_eq!(on_roster, [&word("공인중개사", "representative"), &theirs, &assists, &Value::Null]);
        let can = |role: &str| match role {
            "representative" => json!(["oversee", "manage_people", "write_listings", "take_charge", "answer", "offer"]),
            "broker" => json!(["write_listings", "take_charge", "answer", "offer"]),
            _ => json!(["write_listings"]),
        };
        let given = |role: &str| json!({ "role": role, "can": can(role) });
        assert_eq!(seen[0]["may_be"], json!([]), "no one sets a representative's role");
        assert_eq!(seen[2]["may_be"], json!([given("broker"), given("assistant")]));
        assert_eq!(rig.get(&broker, "/v1/me/memberships").await?.1[0]["can"], can("broker"));
        // A business's 대표 has no one to take in and no request to answer; a role no kind has may do nothing.
        let said: (Vec<String>, Vec<String>) =
            sqlx::query_as("SELECT member.duties('business', 'representative'), member.duties('business', 'broker')")
                .fetch_one(&rig.admin)
                .await?;
        assert_eq!(said, (["oversee", "write_listings", "take_charge", "answer"].map(str::to_owned).to_vec(), Vec::new()));
        // Whoever is there reads who the others are, and no more of them; no one else does.
        let colleagues = format!("/v1/organizations/{organization}/colleagues");
        let one = |id: MemberId, name: &str, role: &str| json!({ "member_id": id, "name": name, "role": role, "can": can(role) });
        let everyone = json!([
            one(head_id, HEAD, "representative"),
            one(broker_id, BROKER, "broker"),
            one(assistant_id, ASSISTANT, "assistant"),
            one(stranger_id, "합성 아무개", "assistant"),
        ]);
        assert_eq!(rig.get(&assistant, &colleagues).await?, (200, everyone));
        assert_eq!(refused(&rig.get(&unnamed, &colleagues).await?), (403, "not_representative"));
        for (who, whose, role, answer) in [
            (&broker, stranger_id, "broker", (403, "not_representative")),
            (&head, stranger_id, "representative", (422, "role_not_given")),
            (&head, head_id, "broker", (404, "no_such_membership")),
        ] {
            let path = format!("{people}/{whose}");
            let change = Some(json!({ "role": role }));
            assert_eq!(refused(&ask(&rig.app, Method::PATCH, &path, who, change).await?), answer);
        }
        let path = format!("{people}/{stranger_id}");
        let change = Some(json!({ "role": "broker" }));
        let (status, person) = ask(&rig.app, Method::PATCH, &path, &head, change).await?;
        assert_eq!((status, &person["role"]), (200, &json!("broker")));
        // Whoever left may know the code: it ends with their place.
        for (who, whose, answer) in [
            (&broker, stranger_id, 403),
            (&head, assistant_id, 204),
            (&head, assistant_id, 404),
        ] {
            let path = format!("{people}/{whose}");
            assert_eq!(ask(&rig.app, Method::DELETE, &path, who, None).await?.0, answer);
        }
        assert_eq!(refused(&rig.get(&assistant, &colleagues).await?), (403, "not_representative"));
        let (_, gone) = rig.get(&assistant, "/v1/me/memberships").await?;
        assert_eq!(gone, json!([]));
        let again = rig.post(&assistant, &join(&now), nothing).await?;
        assert_eq!(refused(&again), (422, "unknown_invite"));
        // Anyone leaves by themself, the last 대표 too.
        for (who, whose) in [(&broker, broker_id), (&head, head_id)] {
            let path = format!("{people}/{whose}");
            assert_eq!(ask(&rig.app, Method::DELETE, &path, who, None).await?.0, 204);
        }
        let ended: Vec<(MemberId, String, Option<MemberId>)> = sqlx::query_as(
            "SELECT member_id, ended_reason, by_member_id FROM member.membership_version \
             WHERE NOT active ORDER BY recorded_at",
        )
        .fetch_all(&rig.admin)
        .await?;
        let (removed, resigned) = ("removed".to_owned(), "resigned".to_owned());
        assert_eq!(
            ended,
            [
                (assistant_id, removed, Some(head_id)),
                (broker_id, resigned.clone(), Some(broker_id)),
                (head_id, resigned, Some(head_id)),
            ]
        );
        // Each is told of what another did to their place, and of nothing they did themself.
        for (whose, told) in [
            (stranger_id, &["brokerage role_set broker"][..]),
            (assistant_id, &["brokerage removed_by_representative"][..]),
            (broker_id, &[][..]),
            (head_id, &[][..]),
        ] {
            assert_eq!(told_of_places(&rig.admin, whose).await?, told);
        }
        assert_eq!(told_in_other_words(&rig.admin).await?, []);
        let audited: Vec<(String, i64)> = sqlx::query_as(
            "SELECT action, count(*) FROM audit.event \
             WHERE action LIKE 'membership.%' OR action LIKE 'organization.%' GROUP BY action ORDER BY action",
        )
        .fetch_all(&rig.admin)
        .await?;
        let audited: Vec<(&str, i64)> = audited.iter().map(|(action, count)| (action.as_str(), *count)).collect();
        assert_eq!(
            audited,
            [
                ("membership.end", 3),
                ("membership.join", 4),
                ("membership.role_set", 1),
                ("organization.invite_made", 2),
                ("organization.members_read", 2),
            ]
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn what_the_roster_says_of_a_person_follows_the_roster_and_leaves_their_role() -> TestResult {
    run_in_production_database("member_office_roster", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        roster(&rig.admin).await?;
        let (head, head_id) = person(&rig, "sub-1", HEAD).await?;
        let (_, late_id) = person(&rig, "sub-2", "합성 새 사람").await?;
        let office = rows::organization(&rig.admin, Kind::Brokerage, OFFICE).await?;
        rows::place(&rig.admin, office, head_id, Role::Representative, "import").await?;
        rows::place(&rig.admin, office, late_id, Role::Broker, "invite").await?;
        let watch = RosterWatch {
            pool: rig.state.pool.clone(),
            vault: rig.state.vault.clone(),
            roster: rig.state.broker.clone(),
        };
        let path = format!("/v1/organizations/{office}/members");
        let seen = || async {
            let (_, people) = rig.get(&head, &path).await?;
            let one = &people[1];
            TestResult::Ok((one["role"].clone(), one["roster"].clone()))
        };
        // The 대표 is on the roster and the other is not yet.
        assert_eq!(watch.look().await?, (2, 1));
        assert_eq!(seen().await?, (json!("broker"), Value::Null));

        let load = rows::load(&rig.admin).await?;
        let late = ("합성 새 사람", "중개보조원", Some("일반"));
        rows::roster_person(&rig.admin, load, OFFICE, late).await?;
        assert_eq!(watch.look().await?, (1, 1));
        assert_eq!(watch.look().await?, (0, 0));
        let assists = json!({ "division": "중개보조원", "role": "assistant" });
        assert_eq!(seen().await?, (json!("broker"), assists));

        // The next load writes the office anew, with their licence; the one after does not have them.
        for (kind, said) in [
            (Some("공인중개사"), json!({ "division": "공인중개사", "role": "broker" })),
            (None, Value::Null),
        ] {
            let load = rows::load(&rig.admin).await?;
            sqlx::query("UPDATE member.real_estate_broker_member SET retired_by_load_id = $1 WHERE retired_by_load_id IS NULL")
                .bind(load)
                .execute(&rig.admin)
                .await?;
            if let Some(kind) = kind {
                rows::roster_person(&rig.admin, load, OFFICE, ("합성 새 사람", kind, Some("일반"))).await?;
            }
            assert_eq!(seen().await?, (json!("broker"), said));
        }
        let written: Vec<(i32, bool)> = sqlx::query_as(
            "SELECT version, by_member_id IS NULL AND by_staff_id IS NULL FROM member.membership_version \
             WHERE member_id = $1 AND roster_person_id IS NOT NULL",
        )
        .bind(late_id)
        .fetch_all(&rig.admin)
        .await?;
        assert_eq!(written, [(2, true)]);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn an_office_that_is_not_open_lets_no_one_in_and_a_day_of_refusals_stops_a_member(
) -> TestResult {
    run_in_production_database("member_office_not_open", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        roster(&rig.admin).await?;
        let (head, _) = person(&rig, "sub-1", HEAD).await?;
        let (broker, _) = person(&rig, "sub-2", BROKER).await?;
        roster_says(&rig.admin, "휴업").await?;
        let (_, claim) = rig.post(&head, CLAIMS, office(OFFICE, HEAD)).await?;
        assert_eq!(
            (&claim["state"], &claim["next_step"]),
            (&json!("refused"), &json!("wait_until_open"))
        );
        roster_says(&rig.admin, "영업중").await?;
        // The owner's temporary member claims by the 대표's name unverified; a load member does not.
        for (sub, kind, answer) in [("load", "load", 403), ("trial", "temporary", 200)] {
            let member_id = member(&rig.admin, sub, "합성 회원").await?;
            marked(&rig.admin, member_id, kind).await?;
            assert_eq!(
                rig.post(&rig.member(sub)?, CLAIMS, office(OFFICE, HEAD))
                    .await?
                    .0,
                answer
            );
        }
        let (_, claim) = rig.post(&head, CLAIMS, office(OFFICE, HEAD)).await?;
        let organization = claim["organization_id"].as_str().ok_or("no office")?;
        let (_, invite) = rig
            .get(&head, &format!("/v1/organizations/{organization}/invite"))
            .await?;
        let code = invite["code"].as_str().ok_or("no code")?;
        let join = format!("/v1/invites/{code}/join");
        for status in ["휴업", "폐업"] {
            roster_says(&rig.admin, status).await?;
            let answer = rig.post(&broker, &join, json!({})).await?;
            assert_eq!(refused(&answer), (409, "organization_not_open"), "{status}");
        }
        roster_says(&rig.admin, "영업중").await?;
        for _ in 0..3 {
            assert_eq!(
                refused(&rig.get(&broker, "/v1/invites/00000000").await?),
                (422, "unknown_invite")
            );
        }
        for answer in [
            rig.post(&broker, &join, json!({})).await?,
            rig.get(&broker, &format!("/v1/invites/{code}")).await?,
            rig.post(&broker, CLAIMS, office(OFFICE, BROKER)).await?,
        ] {
            assert_eq!(refused(&answer), (429, "too_many_failures"));
        }
        Ok(())
    })
    .await
}

/// However the number is typed: every 시군구's office of that number, as the roster has it now.
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_find_a_broker_office_by_its_number() -> TestResult {
    run_in_production_database("member_staff_office", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        let staff = rig.staff("staff-1")?;
        rows::roster_office(&rig.admin, rows::load(&rig.admin).await?, TWICE, "영업중").await?;
        let load = rows::load(&rig.admin).await?;
        sqlx::query("UPDATE member.real_estate_broker_office SET retired_by_load_id = $1")
            .bind(load)
            .execute(&rig.admin)
            .await?;
        rows::roster_office(&rig.admin, load, TWICE, "휴업").await?;
        sqlx::query(
            "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, office_name, \
                 road_address, jibun_address, status_name, loaded_by_load_id) \
             SELECT '99998', registration_no, registration_key, '합성 다른 사무소', '합성로 1', '합성동 1', '영업중', \
                 loaded_by_load_id FROM member.real_estate_broker_office \
             WHERE retired_by_load_id IS NULL AND registration_no = $1",
        )
        .bind(TWICE)
        .execute(&rig.admin)
        .await?;
        let named = |number: &str| format!("/v1/staff/broker-offices?registration_number={number}");
        let found = rig.get(&staff, &named("99999209900077")).await?;
        assert_eq!(found, (200, json!([
            { "sigungu_code": "99998", "registration_number": TWICE, "name": "합성 다른 사무소", "address": "합성로 1",
                "status_name": "영업중" },
            { "sigungu_code": SIGUNGU, "registration_number": TWICE, "name": "합성 중개사무소", "address": null,
                "status_name": "휴업" },
        ])));
        assert_eq!(rig.get(&staff, &named(TWICE)).await?, found);
        assert_eq!(rig.get(&staff, &named(OTHER_OFFICE)).await?, (200, json!([])));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn staff_put_a_member_in_an_organization_and_end_it_on_the_papers_they_checked() -> TestResult
{
    run_in_production_database("member_staff_place", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        let (one, two) = (rig.staff("staff-1")?, rig.staff("staff-2")?);
        let someone = member(&rig.admin, "sub-1", "합성 회원").await?;
        let gone = member(&rig.admin, "sub-2", "합성 회원").await?;
        left(&rig.admin, gone).await?;
        let places = |member_id: MemberId| format!("/v1/staff/members/{member_id}/memberships");
        let note = "합성 등록증 사본 확인";
        let office = json!({
            "kind": "brokerage", "sigungu_code": SIGUNGU, "registration_number": OFFICE, "role": "broker", "note": note,
        });
        let but = |field: &str, value: Value| {
            let mut changed = office.clone();
            changed[field] = value;
            changed
        };
        assert_eq!(refused(&rig.post(&one, &places(gone), office.clone()).await?), (404, "no_such_member"));
        assert_eq!(refused(&rig.get(&one, &places(gone)).await?), (404, "no_such_member"));
        for (placement, code) in [
            (but("note", json!("  ")), "evidence_invalid"),
            (but("sigungu_code", json!("999")), "placement_invalid"),
            // A business has no district, a number of ten digits, and its 대표 alone.
            (but("kind", json!("business")), "placement_invalid"),
            (
                json!({ "kind": "business", "registration_number": "9999900001", "role": "broker", "note": note }),
                "placement_invalid",
            ),
        ] {
            assert_eq!(refused(&rig.post(&one, &places(someone), placement).await?), (422, code));
        }
        // An office the roster does not have yet is one all the same; again in the same role adds nothing.
        for _ in 0..2 {
            let (status, place) = rig.post(&one, &places(someone), office.clone()).await?;
            assert_eq!((status, &place["verified_through"], &place["active"]), (200, &json!("staff"), &json!(true)));
        }
        let (_, held) = rig.get(&one, &places(someone)).await?;
        assert_eq!(held["member_name"], "합성 회원");
        let held = &held["memberships"];
        assert_eq!(held.as_array().map(Vec::len), Some(1));
        let organization = held[0]["organization"]["organization_id"].as_str().ok_or("no office")?;
        let end = format!("{}/{organization}/end", places(someone));
        let closed = json!({ "note": "합성 폐업 확인" });
        assert_eq!(rig.post(&two, &end, closed.clone()).await?.0, 204);
        assert_eq!(refused(&rig.post(&two, &end, closed).await?), (404, "no_such_membership"));
        let (_, held) = rig.get(&one, &places(someone)).await?;
        let held = &held["memberships"][0];
        assert_eq!((&held["active"], &held["ended_reason"]), (&json!(false), &json!("removed")));
        // The same way brings one back.
        assert_eq!(rig.post(&one, &places(someone), office).await?.0, 200);
        let kept: Vec<(i32, bool, Option<String>, Option<String>)> = sqlx::query_as(
            "SELECT version, active, by_staff_id, note FROM member.membership_version ORDER BY version",
        )
        .fetch_all(&rig.admin)
        .await?;
        let kept: Vec<_> = kept
            .iter()
            .map(|(version, active, by, note)| (*version, *active, by.as_deref(), note.as_deref()))
            .collect();
        assert_eq!(
            kept,
            [
                (1, true, Some("staff-1"), Some(note)),
                (2, false, Some("staff-2"), Some("합성 폐업 확인")),
                (3, true, Some("staff-1"), Some(note)),
            ]
        );
        assert_eq!(
            told_of_places(&rig.admin, someone).await?,
            ["brokerage joined broker", "brokerage removed_by_staff", "brokerage joined broker"]
        );
        // The audit names who did what where, never their note.
        let audited: Vec<(String, String, String)> = sqlx::query_as(
            "SELECT action, actor_subject, coalesce(after::text, '') FROM audit.event \
             WHERE action LIKE 'membership.%' ORDER BY event_id",
        )
        .fetch_all(&rig.admin)
        .await?;
        let who: Vec<(&str, &str)> = audited.iter().map(|(action, who, _)| (action.as_str(), who.as_str())).collect();
        assert_eq!(
            who,
            [
                ("membership.join", "staff-1"),
                ("membership.end", "staff-2"),
                ("membership.join", "staff-1"),
            ]
        );
        assert!(audited.iter().all(|(_, _, after)| !after.contains("합성")));
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn the_listing_service_hears_a_members_place_and_how_the_organization_stands_now(
) -> TestResult {
    run_in_production_database("member_listing_membership", |admin| async move {
        let office = TaxOffice::of(&[HEAD]);
        let rig = Rig::with(admin, office.clone()).await?;
        let number = "9999900001";
        let (first, second) = (
            member(&rig.admin, "sub-1", HEAD).await?,
            member(&rig.admin, "sub-2", BROKER).await?,
        );
        let business = rows::organization(&rig.admin, Kind::Business, number).await?;
        for member_id in [first, second] {
            rows::place(&rig.admin, business, member_id, Role::Representative, "nts").await?;
        }
        let of = |member_id: MemberId, organization: OrganizationId| format!("/v1/members/{member_id}/memberships/{organization}");
        // The tax office is asked each time; when it does not answer, what it last said stands.
        for (said, standing) in [
            (Some(Registered::Open), "open"),
            (Some(Registered::Suspended), "paused"),
            (None, "paused"),
            (Some(Registered::NoMatch), "paused"),
            (Some(Registered::Closed), "closed"),
            (Some(Registered::Open), "open"),
        ] {
            office.says(number, said);
            let (status, place) = rig.get(&rig.listing_service()?, &of(second, business)).await?;
            assert_eq!(status, 200);
            assert_eq!(
                place,
                json!({
                    "organization_id": business, "kind": "business", "member_id": second, "role": "representative",
                    "standing": standing, "representative_member_ids": [first, second],
                }),
                "{said:?}"
            );
        }
        let kept: Vec<String> =
            sqlx::query_scalar("SELECT standing FROM member.workplace_standing ORDER BY checked_at").fetch_all(&rig.admin).await?;
        assert_eq!(kept, ["open", "paused", "closed", "open"], "a line each time it changed");
        // An office stands as the roster has it, and one who is not in an organization has no place there.
        roster(&rig.admin).await?;
        let brokerage = rows::organization(&rig.admin, Kind::Brokerage, OFFICE).await?;
        let assistant = member(&rig.admin, "sub-3", ASSISTANT).await?;
        rows::place(&rig.admin, brokerage, assistant, Role::Assistant, "invite").await?;
        for (status, standing) in [("영업중", "open"), ("휴업", "paused"), ("폐업", "closed")] {
            roster_says(&rig.admin, status).await?;
            let (_, place) = rig.get(&rig.listing_service()?, &of(assistant, brokerage)).await?;
            assert_eq!((&place["standing"], &place["role"]), (&json!(standing), &json!("assistant")));
        }
        assert_eq!(rig.get(&rig.listing_service()?, &of(first, brokerage)).await?.0, 404);
        rows::end(&rig.admin, brokerage, assistant).await?;
        assert_eq!(rig.get(&rig.listing_service()?, &of(assistant, brokerage)).await?.0, 404);
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn anyone_reads_what_an_advertisement_says_of_a_brokerage_and_nothing_of_a_business(
) -> TestResult {
    run_in_production_database("member_brokerage_notice", |admin| async move {
        let rig = Rig::new(admin, |_| {}).await?;
        roster_gives(&rig.admin, None, Some("02-000-0000")).await?;
        let of = |organization: OrganizationId| format!("/v1/organizations/{organization}/notice");
        let brokerage = of(rows::organization(&rig.admin, Kind::Brokerage, OFFICE).await?);
        let mut notice = json!({
            "name": "합성 중개사무소", "registration_number": OFFICE, "representative_name": HEAD,
            "address": "합성시 합성동 1", "phone": "02-000-0000",
        });
        assert_eq!(rig.get("", &brokerage).await?, (200, notice.clone()));
        // The next load has a new address and no telephone: the row now is what is read, not the one before it.
        roster_gives(&rig.admin, Some("합성시 합성로 2"), None).await?;
        notice["address"] = json!("합성시 합성로 2");
        notice["phone"] = Value::Null;
        assert_eq!(rig.get("", &brokerage).await?, (200, notice.clone()));
        // A load that leaves the office out takes none of it away but its name, which its standing says.
        let load = rows::load(&rig.admin).await?;
        sqlx::query(
            "UPDATE member.real_estate_broker_office SET retired_by_load_id = $1 WHERE retired_by_load_id IS NULL",
        )
        .bind(load)
        .execute(&rig.admin)
        .await?;
        assert_eq!(rig.get("", &brokerage).await?.1["address"], notice["address"]);
        let business = rows::organization(&rig.admin, Kind::Business, "9999900001").await?;
        for nobody in [business, OrganizationId::now_v7()] {
            assert_eq!(refused(&rig.get("", &of(nobody)).await?), (404, "no_such_brokerage"));
        }
        Ok(())
    })
    .await
}
