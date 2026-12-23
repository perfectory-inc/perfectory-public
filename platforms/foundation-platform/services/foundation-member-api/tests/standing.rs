//! The daily standing run on the migrated schema, as the member service's role with its grants, over a synthetic
//! roster and a fake tax office: an office the roster left out of two loads in a row or holds as 폐업 ends its memberships, one it holds as 휴업 or 업무정지 keeps them, a person the
//! roster no longer holds at their office ends theirs, an office the roster never held and a reloaded row stay; a
//! closed business's memberships end, a suspended office or business stays and its membership answer says so, an
//! unknown number is only counted; a business joined under a broker office's trade name at an open roster office's
//! place and 동·층·호 ends. A second run changes nothing, and an empty roster ends nothing.
//! The listing service's lister standing answers from what is kept: an office the roster holds open with a member and a
//! business with a representative and no suspended or closed standing are open, everything else asked of is stopped.

use std::collections::BTreeMap;

use async_trait::async_trait;
use foundation_disposable_database::{login, run_in_production_database, TestResult};
use foundation_member_api::business::{BusinessStatus, Registered};
use foundation_member_api::standing::{
    ask_now, check, count_for_move, lister_standing, StandingReport,
};
use foundation_member_api::{schema, Queries};
use sqlx::PgPool;
use uuid::Uuid;

const SIGUNGU: &str = "99999";

/// The tax office: 9999900001 open, 9999900002 suspended, 9999900003 closed, every other number unknown.
struct TestTaxOffice;

#[async_trait]
impl BusinessStatus for TestTaxOffice {
    async fn status(&self, business_no: &str) -> anyhow::Result<Registered> {
        Ok(match business_no {
            "9999900001" => Registered::Open,
            "9999900002" => Registered::Suspended,
            "9999900003" => Registered::Closed,
            _ => Registered::NoMatch,
        })
    }
}

/// A tax office that never answers in time.
struct SilentTaxOffice;

#[async_trait]
impl BusinessStatus for SilentTaxOffice {
    async fn status(&self, _business_no: &str) -> anyhow::Result<Registered> {
        anyhow::bail!("the tax office could not be reached (timeout: true)")
    }
}

async fn member(pool: &PgPool) -> TestResult<Uuid> {
    let member_id = Uuid::now_v7();
    sqlx::query("INSERT INTO member.member (member_id, zitadel_sub) VALUES ($1, $2)")
        .bind(member_id)
        .bind(format!("sub-{member_id}"))
        .execute(pool)
        .await?;
    Ok(member_id)
}

async fn load(pool: &PgPool) -> TestResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_lookup_load (office_snapshot_id, member_snapshot_id,
             office_watermark, member_watermark, changed_offices, inserted_rows, retired_rows, completes_load)
         VALUES (1, 1, '2099-01-01 00:00:00', '2099-01-01 00:00:00', 1, 1, 0, true) RETURNING id",
    )
    .fetch_one(pool)
    .await?)
}

async fn roster_office(
    pool: &PgPool,
    load: i64,
    registration_no: &str,
    status: &str,
) -> TestResult {
    sqlx::query(
        "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key,
             office_name, status_code, status_name, loaded_by_load_id)
         VALUES ($1, $2, replace($2, '-', ''), '합성 중개사무소', '1', $3, $4)",
    )
    .bind(SIGUNGU)
    .bind(registration_no)
    .bind(status)
    .bind(load)
    .execute(pool)
    .await?;
    Ok(())
}

/// A person of the office on the roster: the row's id.
async fn roster_person(
    pool: &PgPool,
    load: i64,
    registration_no: &str,
    name: &str,
) -> TestResult<i64> {
    Ok(sqlx::query_scalar(
        "INSERT INTO member.real_estate_broker_member (sigungu_code, registration_no, registration_key,
             member_name, name_key, member_kind_name, license_no, license_key, position_name, loaded_by_load_id)
         VALUES ($1, $2, replace($2, '-', ''), $3, $3, '공인중개사', '209999999', '209999999', '대표', $4) RETURNING id",
    )
    .bind(SIGUNGU)
    .bind(registration_no)
    .bind(name)
    .bind(load)
    .fetch_one(pool)
    .await?)
}

async fn retire(pool: &PgPool, table: &str, registration_no: &str, by: i64) -> TestResult {
    sqlx::query(&format!(
        "UPDATE member.{table} SET retired_by_load_id = $1 WHERE registration_no = $2 AND retired_by_load_id IS NULL"
    ))
    .bind(by)
    .bind(registration_no)
    .execute(pool)
    .await?;
    Ok(())
}

/// `member_id` in the office `registration_no` as `role`, proved by the roster row `row` or put there by staff.
async fn office_member(
    pool: &PgPool,
    registration_no: &str,
    member_id: Uuid,
    row: Option<i64>,
    role: &str,
) -> TestResult<Uuid> {
    sqlx::query(
        "INSERT INTO member.brokerage (brokerage_id, sigungu_code, registration_no) VALUES ($1, $2, $3) \
         ON CONFLICT (sigungu_code, registration_no) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(SIGUNGU)
    .bind(registration_no)
    .execute(pool)
    .await?;
    let brokerage_id: Uuid = sqlx::query_scalar(
        "SELECT brokerage_id FROM member.brokerage WHERE sigungu_code = $1 AND registration_no = $2",
    )
    .bind(SIGUNGU)
    .bind(registration_no)
    .fetch_one(pool)
    .await?;
    sqlx::query(
        "INSERT INTO member.brokerage_membership_version (brokerage_id, member_id, version, role, active, pending, \
         verified_by, verified_roster_member_id, staff_subject, staff_evidence) \
         VALUES ($1, $2, 1, $7, true, false, $3, $4, $5, $6)",
    )
    .bind(brokerage_id)
    .bind(member_id)
    .bind(if row.is_some() { "registry" } else { "staff" })
    .bind(row)
    .bind(row.is_none().then_some("staff-sub"))
    .bind(row.is_none().then_some("등록증 확인"))
    .bind(role)
    .execute(pool)
    .await?;
    Ok(brokerage_id)
}

async fn business_member(
    pool: &PgPool,
    business_no: &str,
    member_id: Uuid,
    verified_by: &str,
) -> TestResult<Uuid> {
    sqlx::query(
        "INSERT INTO member.business (business_id, business_no) VALUES ($1, $2) ON CONFLICT (business_no) DO NOTHING",
    )
    .bind(Uuid::now_v7())
    .bind(business_no)
    .execute(pool)
    .await?;
    let business_id: Uuid =
        sqlx::query_scalar("SELECT business_id FROM member.business WHERE business_no = $1")
            .bind(business_no)
            .fetch_one(pool)
            .await?;
    sqlx::query(
        "INSERT INTO member.business_membership_version (business_id, member_id, version, active, verified_by) \
         VALUES ($1, $2, 1, true, $3)",
    )
    .bind(business_id)
    .bind(member_id)
    .bind(verified_by)
    .execute(pool)
    .await?;
    Ok(business_id)
}

/// The claim `member_id` joined `business_no` on, under `trade_name`, its address placed at `place-of-office`'s 3층 301호.
async fn joined_claim(
    pool: &PgPool,
    member_id: Uuid,
    business_no: &str,
    trade_name: &str,
) -> TestResult {
    let claim_id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO member.business_claim (claim_id, member_id, business_no, start_date, trade_name, address, address_unit) \
         VALUES ($1, $2, $3, '2020-01-01', $4, '합성시 합성로 1, 3층 301호', '3층 301호')",
    )
    .bind(claim_id)
    .bind(member_id)
    .bind(business_no)
    .bind(trade_name)
    .execute(pool)
    .await?;
    sqlx::query("INSERT INTO member.business_claim_place (claim_id, place_id) VALUES ($1, 'place-of-office')")
        .bind(claim_id)
        .execute(pool)
        .await?;
    sqlx::query(
        "INSERT INTO member.business_claim_decision (claim_id, outcome) VALUES ($1, 'joined')",
    )
    .bind(claim_id)
    .execute(pool)
    .await?;
    Ok(())
}

async fn count(pool: &PgPool, query: &str) -> sqlx::Result<i64> {
    sqlx::query_scalar(query).fetch_one(pool).await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
// One run's story over one roster, in order.
#[allow(clippy::too_many_lines)]
async fn the_roster_and_the_tax_office_end_the_memberships_they_no_longer_bear_out() -> TestResult {
    run_in_production_database("member_standing", |admin| async move {
        let runner = login(&admin, "foundation_member").await?;
        let first = load(&admin).await?;
        for (office, status) in [
            ("99999-2026-00001", "영업중"),
            ("99999-2026-00002", "업무정지"),
            ("99999-2026-00003", "영업중"),
            ("99999-2026-00005", "휴업"),
            ("99999-2026-00007", "폐업"),
        ] {
            roster_office(&admin, first, office, status).await?;
        }
        office_member(&admin, "99999-2026-00007", member(&admin).await?, None, "broker").await?;
        let kept = roster_person(&admin, first, "99999-2026-00001", "합성 가").await?;
        let gone = roster_person(&admin, first, "99999-2026-00001", "합성 나").await?;
        let stopped = roster_person(&admin, first, "99999-2026-00002", "합성 다").await?;
        let closed = roster_person(&admin, first, "99999-2026-00003", "합성 라").await?;
        let resting = roster_person(&admin, first, "99999-2026-00005", "합성 마").await?;
        let m: Vec<Uuid> = {
            let mut m = Vec::new();
            for _ in 0..12 {
                m.push(member(&admin).await?);
            }
            m
        };
        let open_office = office_member(&admin, "99999-2026-00001", m[0], Some(kept), "broker").await?;
        office_member(&admin, "99999-2026-00001", m[1], Some(gone), "representative").await?;
        // A broker the roster no longer lists stays: only the representative takes them out.
        let left = roster_person(&admin, first, "99999-2026-00001", "합성 바").await?;
        let stays = member(&admin).await?;
        office_member(&admin, "99999-2026-00001", stays, Some(left), "broker").await?;
        office_member(&admin, "99999-2026-00001", m[2], None, "broker").await?;
        let stopped_office = office_member(&admin, "99999-2026-00002", m[3], Some(stopped), "broker").await?;
        let left_out = office_member(&admin, "99999-2026-00003", m[4], Some(closed), "broker").await?;
        let never_held = office_member(&admin, "99999-2026-00004", m[5], None, "broker").await?;
        let resting_office = office_member(&admin, "99999-2026-00005", m[6], Some(resting), "broker").await?;
        // The next load: office 3 closed, 합성 나 and 합성 바 left office 1, 합성 가's row reloaded.
        let second = load(&admin).await?;
        retire(&admin, "real_estate_broker_office", "99999-2026-00003", second).await?;
        retire(&admin, "real_estate_broker_member", "99999-2026-00001", second).await?;
        roster_person(&admin, second, "99999-2026-00001", "합성 가").await?;
        let open = business_member(&admin, "9999900001", m[7], "nts").await?;
        let suspended = business_member(&admin, "9999900002", m[8], "nts").await?;
        business_member(&admin, "9999900003", m[9], "nts").await?;
        business_member(&admin, "9999900003", m[10], "gongzzang-import").await?;
        business_member(&admin, "9999900004", m[11], "nts").await?;
        // An open roster office at a place and 동·층·호: the business joined there under a broker office's trade name
        // ends, the one under another trade name stays.
        sqlx::query(
            "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, office_name, \
                 status_code, status_name, place_id, address_unit, loaded_by_load_id) \
             VALUES ($1, '99999-2026-00006', '99999202600006', '합성 공인중개사사무소', '1', '영업중', 'place-of-office', \
                 '3층 301호', $2)",
        )
        .bind(SIGUNGU)
        .bind(second)
        .execute(&admin)
        .await?;
        let broker = member(&admin).await?;
        business_member(&admin, "9999900001", broker, "nts").await?;
        joined_claim(&admin, broker, "9999900001", "합성 공인중개사 사무소").await?;
        joined_claim(&admin, m[7], "9999900001", "합성 상회").await?;
        let queries = Queries::from_contract(&schema()?)?;

        let report = check(&runner, &TestTaxOffice, &queries).await?;
        // Office 3 is left out of one load only: its members stay until the next leaves it out too.
        let ended = BTreeMap::from([("office_closed".to_owned(), 1)]);
        assert_eq!(
            report,
            StandingReport {
                brokerage_ended: ended,
                representatives_off_roster: 1,
                businesses_asked: 4,
                businesses_changed: 3,
                businesses_suspended: 1,
                businesses_unknown: 1,
                business_ended: 2,
                business_ended_broker_office: 1,
                to_move: None,
            }
        );
        let held: Vec<Uuid> = sqlx::query_scalar(
            "SELECT member_id FROM member.brokerage_membership_current WHERE active \
             UNION ALL SELECT member_id FROM member.business_membership_current WHERE active ORDER BY 1",
        )
        .fetch_all(&admin)
        .await?;
        // The representative the roster dropped (m[1]) stays too: the roster is only counted for them.
        let mut expected = vec![m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8], m[11], stays];
        expected.sort();
        assert_eq!(held, expected);
        assert_eq!(
            count(&admin, "SELECT count(*) FROM member.audit_event WHERE source = 'member' \
                          AND action IN ('brokerage.standing_end', 'business.standing_end')").await?,
            4
        );

        // A suspended office or business keeps its members, and the membership answer says it is suspended.
        let suspended_of = |answer: Option<serde_json::Value>| answer.and_then(|a| a["suspended"].as_bool());
        assert_eq!(suspended_of(queries.membership(&admin, resting_office, m[6]).await?), Some(true));
        assert_eq!(suspended_of(queries.membership(&admin, stopped_office, m[3]).await?), Some(true));
        // So it says of one the roster left out once; one it never held is staff's to place.
        assert_eq!(suspended_of(queries.membership(&admin, left_out, m[4]).await?), Some(true));
        assert_eq!(suspended_of(queries.membership(&admin, never_held, m[5]).await?), Some(false));
        assert_eq!(suspended_of(queries.membership(&admin, open_office, m[0]).await?), Some(false));
        assert_eq!(suspended_of(queries.business_membership(&admin, suspended, m[8]).await?), Some(true));
        assert_eq!(suspended_of(queries.business_membership(&admin, open, m[7]).await?), Some(false));

        // A second run after a load that leaves office 3 out again ends its membership, and keeps no standing again.
        load(&admin).await?;
        let again = check(&runner, &TestTaxOffice, &queries).await?;
        assert_eq!(
            again,
            StandingReport {
                brokerage_ended: BTreeMap::from([("office_gone".to_owned(), 1)]),
                representatives_off_roster: 1,
                businesses_asked: 3,
                businesses_suspended: 1,
                businesses_unknown: 1,
                ..StandingReport::default()
            }
        );

        // The rows to move are counted as the service's own role reads them; no one is in both kinds here.
        let to_move = count_for_move(&runner).await?;
        assert_eq!(to_move["held"], serde_json::json!({"brokerage:registry": 5, "brokerage:staff": 2, "business:nts": 3}));
        assert_eq!(to_move["in_both_kinds"], 0);
        assert_eq!(to_move["claims"], serde_json::json!({"joined": 2}));

        // A tax office that does not answer fails the run: no standing is kept and no membership ends.
        let kept = "SELECT (SELECT count(*) FROM member.business_standing) \
                    + (SELECT count(*) FROM member.business_membership_current WHERE active)";
        let before = count(&admin, kept).await?;
        assert!(check(&runner, &SilentTaxOffice, &queries).await.is_err());
        assert_eq!(count(&admin, kept).await?, before);

        // A roster load gone wrong (no office at all) ends nothing.
        let empty = load(&admin).await?;
        sqlx::query("UPDATE member.real_estate_broker_office SET retired_by_load_id = $1 WHERE retired_by_load_id IS NULL")
            .bind(empty)
            .execute(&admin)
            .await?;
        assert!(check(&runner, &TestTaxOffice, &queries).await.is_err());
        assert_eq!(
            count(&admin, "SELECT count(*) FROM member.brokerage_membership_current WHERE active").await?,
            7
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_asks_the_tax_office_now_and_goes_on_the_last_standing_when_it_is_silent(
) -> TestResult {
    run_in_production_database("member_standing_now", |admin| async move {
        let runner = login(&admin, "foundation_member").await?;
        let owner = member(&admin).await?;
        let open = business_member(&admin, "9999900001", owner, "nts").await?;
        let closed = business_member(&admin, "9999900003", owner, "nts").await?;
        let standings = "SELECT count(*) FROM member.business_standing";

        // Nothing asked yet and a silent tax office: unknown, nothing kept, the member waits no longer.
        assert_eq!(
            ask_now(&runner, Some(&SilentTaxOffice), open).await?,
            Some("unknown")
        );
        assert_eq!(ask_now(&runner, None, open).await?, Some("unknown"));
        // A number the tax office does not know: the standing last kept stands, a suspended business stays suspended.
        let unheard = business_member(&admin, "9999900009", owner, "nts").await?;
        assert_eq!(
            ask_now(&runner, Some(&TestTaxOffice), unheard).await?,
            Some("unknown")
        );
        assert_eq!(count(&admin, standings).await?, 0);
        sqlx::query(
            "INSERT INTO member.business_standing (business_id, standing) VALUES ($1, 'suspended')",
        )
        .bind(unheard)
        .execute(&admin)
        .await?;
        assert_eq!(
            ask_now(&runner, Some(&TestTaxOffice), unheard).await?,
            Some("suspended")
        );
        // An answer is kept as the daily run keeps it; asking again keeps nothing twice.
        assert_eq!(
            ask_now(&runner, Some(&TestTaxOffice), open).await?,
            Some("open")
        );
        assert_eq!(
            ask_now(&runner, Some(&TestTaxOffice), open).await?,
            Some("open")
        );
        assert_eq!(count(&admin, standings).await?, 2);
        // Silent again: the standing last kept.
        assert_eq!(
            ask_now(&runner, Some(&SilentTaxOffice), open).await?,
            Some("open")
        );
        // A closed business is refused and its memberships end, audited.
        assert_eq!(
            ask_now(&runner, Some(&TestTaxOffice), closed).await?,
            Some("closed")
        );
        assert_eq!(
            count(
                &admin,
                "SELECT count(*) FROM member.business_membership_current WHERE active"
            )
            .await?,
            2
        );
        assert_eq!(
            count(
                &admin,
                "SELECT count(*) FROM member.audit_event WHERE action = 'business.standing_end'"
            )
            .await?,
            1
        );
        assert_eq!(
            ask_now(&runner, Some(&SilentTaxOffice), closed).await?,
            Some("closed")
        );
        // No such business.
        assert_eq!(
            ask_now(&runner, Some(&TestTaxOffice), Uuid::now_v7()).await?,
            None
        );
        Ok(())
    })
    .await
}

/// Records what the tax office last answered about a business.
async fn business_stands(admin: &PgPool, business_id: Uuid, standing: &str) -> TestResult {
    sqlx::query("INSERT INTO member.business_standing (business_id, standing) VALUES ($1, $2)")
        .bind(business_id)
        .bind(standing)
        .execute(admin)
        .await?;
    Ok(())
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_lister_is_open_only_while_the_roster_or_the_tax_office_and_its_members_bear_it_out(
) -> TestResult {
    run_in_production_database("member_lister_standing", |admin| async move {
        let runner = login(&admin, "foundation_member").await?;
        let first = load(&admin).await?;
        for (office, status) in [
            ("99999-2026-00001", "영업중"),
            ("99999-2026-00002", "휴업연장"),
            ("99999-2026-00003", "폐업"),
            ("99999-2026-00005", "영업중"),
            ("99999-2026-00006", "업무정지"),
        ] {
            roster_office(&admin, first, office, status).await?;
        }
        let mut offices = Vec::new();
        for office in ["99999-2026-00001", "99999-2026-00002", "99999-2026-00003", "99999-2026-00004", "99999-2026-00005", "99999-2026-00006"] {
            offices.push(office_member(&admin, office, member(&admin).await?, None, "broker").await?);
        }
        // Office 5's only member left.
        sqlx::query(
            "INSERT INTO member.brokerage_membership_version (brokerage_id, member_id, version, role, active, pending, \
             verified_by, staff_subject, staff_evidence) \
             SELECT brokerage_id, member_id, 2, role, false, false, 'staff', 'staff-sub', '탈퇴' \
             FROM member.brokerage_membership_current WHERE brokerage_id = $1",
        )
        .bind(offices[4])
        .execute(&admin)
        .await?;
        let open = business_member(&admin, "9999900001", member(&admin).await?, "nts").await?;
        let suspended = business_member(&admin, "9999900002", member(&admin).await?, "nts").await?;
        business_stands(&admin, suspended, "suspended").await?;
        let unknown = Uuid::now_v7();

        let answer = lister_standing(&runner, &[offices.clone(), vec![unknown]].concat(), &[open, suspended, unknown]).await?;
        let of = |kind: &str, id: Uuid| answer[kind][id.to_string()].as_str().map(str::to_owned);
        let stopped = Some("stopped".to_owned());
        assert_eq!(of("brokerages", offices[0]), Some("open".to_owned()));
        for id in [offices[1], offices[3], offices[4], offices[5], unknown] {
            assert_eq!(of("brokerages", id), stopped);
        }
        assert_eq!(of("brokerages", offices[2]), Some("closed".to_owned()));
        assert_eq!(of("businesses", open), Some("open".to_owned()));
        assert_eq!(of("businesses", suspended), stopped);
        assert_eq!(of("businesses", unknown), stopped);
        business_stands(&admin, suspended, "closed").await?;
        let answer = lister_standing(&runner, &[], &[suspended]).await?;
        assert_eq!(answer["businesses"][suspended.to_string()], "closed");
        // An office one load left out is stopped, two in a row closed; one held under another district now is not closed.
        let of_first = |answer: serde_json::Value| answer["brokerages"][offices[0].to_string()].clone();
        let second = load(&admin).await?;
        // The 업무정지 over, the office is open again with the members it had.
        retire(&admin, "real_estate_broker_office", "99999-2026-00006", second).await?;
        roster_office(&admin, second, "99999-2026-00006", "영업중").await?;
        let reopened = lister_standing(&runner, &[offices[5]], &[]).await?;
        assert_eq!(reopened["brokerages"][offices[5].to_string()], "open");
        retire(&admin, "real_estate_broker_office", "99999-2026-00001", second).await?;
        assert_eq!(of_first(lister_standing(&runner, &offices, &[]).await?), "stopped");
        let third = load(&admin).await?;
        assert_eq!(of_first(lister_standing(&runner, &offices, &[]).await?), "closed");
        sqlx::query(
            "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, \
                 status_code, status_name, loaded_by_load_id) \
             SELECT '99998', registration_no, registration_key, status_code, status_name, $1 \
             FROM member.real_estate_broker_office WHERE registration_no = '99999-2026-00001'",
        )
        .bind(third)
        .execute(&admin)
        .await?;
        assert_eq!(of_first(lister_standing(&runner, &offices, &[]).await?), "stopped");
        // Closed under that district too, it is closed.
        let fourth = load(&admin).await?;
        retire(&admin, "real_estate_broker_office", "99999-2026-00001", fourth).await?;
        sqlx::query(
            "INSERT INTO member.real_estate_broker_office (sigungu_code, registration_no, registration_key, \
                 status_code, status_name, loaded_by_load_id) \
             VALUES ('99998', '99999-2026-00001', '99999202600001', '1', '폐업', $1)",
        )
        .bind(fourth)
        .execute(&admin)
        .await?;
        assert_eq!(of_first(lister_standing(&runner, &offices, &[]).await?), "closed");
        // A membership answer names the office's 대표, whose an 중개보조원's listings are; null with none.
        let queries = Queries::from_contract(&schema()?)?;
        let head = member(&admin).await?;
        office_member(&admin, "99999-2026-00001", head, None, "representative").await?;
        let first: Uuid = sqlx::query_scalar(
            "SELECT member_id FROM member.brokerage_membership_current WHERE brokerage_id = $1 AND role = 'broker'",
        )
        .bind(offices[0])
        .fetch_one(&admin)
        .await?;
        assert_eq!(queries.membership(&runner, offices[0], first).await?.map(|a| a["representative_member_id"].clone()), Some(serde_json::json!(head)));
        let second: Uuid = sqlx::query_scalar("SELECT member_id FROM member.brokerage_membership_current WHERE brokerage_id = $1")
            .bind(offices[1])
            .fetch_one(&admin)
            .await?;
        assert_eq!(
            queries.membership(&runner, offices[1], second).await?.map(|a| a["representative_member_id"].clone()),
            Some(serde_json::Value::Null)
        );
        assert_eq!(lister_standing(&runner, &[], &[]).await?, serde_json::json!({"brokerages": {}, "businesses": {}}));
        Ok(())
    })
    .await
}
