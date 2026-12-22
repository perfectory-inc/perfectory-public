//! The daily standing run on the migrated schema, as the member service's role with its grants, over a synthetic
//! roster and a fake tax office: an office the roster dropped or holds as 업무정지 ends its memberships, a person the
//! roster no longer holds at their office ends theirs, an office the roster never held and a reloaded row stay; a
//! closed business's memberships end, a suspended office or business stays and its membership answer says so, an
//! unknown number is only counted; a business joined under a broker office's trade name at an open roster office's
//! place and 동·층·호 ends. A second run changes nothing, and an empty roster ends nothing.
//! The listing service's lister standing answers from what is kept: an office the roster holds open with a member and a
//! business with a representative and no suspended or closed standing are open, everything else asked of is stopped.

use std::collections::BTreeMap;

use async_trait::async_trait;
use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_member_api::business::{BusinessStatus, Registered};
use foundation_member_api::standing::{ask_now, check, lister_standing, StandingReport};
use foundation_member_api::{schema, Queries};
use sqlx::{postgres::PgPoolOptions, Executor, PgPool};
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");
const GRANTS: &str = include_str!("../../../infra/aws/foundation-runtime-grants-aws.sql");
const SIGUNGU: &str = "99999";

/// A pool whose one session is the member service's role, holding the grants the platform gives it and no more.
async fn as_member_role(pool: &PgPool) -> anyhow::Result<PgPool> {
    sqlx::raw_sql(
        "DO $$ BEGIN CREATE ROLE foundation_member; EXCEPTION WHEN duplicate_object THEN NULL; END $$",
    )
    .execute(pool)
    .await?;
    // Comments go first: one may hold a `;`.
    let statements: String = GRANTS
        .lines()
        .map(|line| line.split("--").next().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("\n");
    for grant in statements.split(';').filter(|statement| {
        statement.trim_start().starts_with("GRANT")
            && statement.split_whitespace().last() == Some("foundation_member")
    }) {
        sqlx::raw_sql(grant).execute(pool).await?;
    }
    Ok(PgPoolOptions::new()
        .max_connections(1)
        .after_connect(|conn, _| {
            Box::pin(async move {
                conn.execute("SET SESSION AUTHORIZATION foundation_member")
                    .await?;
                Ok(())
            })
        })
        .connect_with((*pool.connect_options()).clone())
        .await?)
}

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
    run_in_disposable_database("member_standing", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let runner = as_member_role(&pool).await?;
        let first = load(&pool).await?;
        for (office, status) in [
            ("99999-2026-00001", "영업중"),
            ("99999-2026-00002", "업무정지"),
            ("99999-2026-00003", "영업중"),
            ("99999-2026-00005", "휴업"),
        ] {
            roster_office(&pool, first, office, status).await?;
        }
        let kept = roster_person(&pool, first, "99999-2026-00001", "합성 가").await?;
        let gone = roster_person(&pool, first, "99999-2026-00001", "합성 나").await?;
        let stopped = roster_person(&pool, first, "99999-2026-00002", "합성 다").await?;
        let closed = roster_person(&pool, first, "99999-2026-00003", "합성 라").await?;
        let resting = roster_person(&pool, first, "99999-2026-00005", "합성 마").await?;
        let m: Vec<Uuid> = {
            let mut m = Vec::new();
            for _ in 0..12 {
                m.push(member(&pool).await?);
            }
            m
        };
        let open_office = office_member(&pool, "99999-2026-00001", m[0], Some(kept), "broker").await?;
        office_member(&pool, "99999-2026-00001", m[1], Some(gone), "representative").await?;
        // A broker the roster no longer lists stays: only the representative takes them out.
        let left = roster_person(&pool, first, "99999-2026-00001", "합성 바").await?;
        let stays = member(&pool).await?;
        office_member(&pool, "99999-2026-00001", stays, Some(left), "broker").await?;
        office_member(&pool, "99999-2026-00001", m[2], None, "broker").await?;
        office_member(&pool, "99999-2026-00002", m[3], Some(stopped), "broker").await?;
        office_member(&pool, "99999-2026-00003", m[4], Some(closed), "broker").await?;
        office_member(&pool, "99999-2026-00004", m[5], None, "broker").await?;
        let resting_office = office_member(&pool, "99999-2026-00005", m[6], Some(resting), "broker").await?;
        // The next load: office 3 closed, 합성 나 and 합성 바 left office 1, 합성 가's row reloaded.
        let second = load(&pool).await?;
        retire(&pool, "real_estate_broker_office", "99999-2026-00003", second).await?;
        retire(&pool, "real_estate_broker_member", "99999-2026-00001", second).await?;
        roster_person(&pool, second, "99999-2026-00001", "합성 가").await?;
        let open = business_member(&pool, "9999900001", m[7], "nts").await?;
        let suspended = business_member(&pool, "9999900002", m[8], "nts").await?;
        business_member(&pool, "9999900003", m[9], "nts").await?;
        business_member(&pool, "9999900003", m[10], "gongzzang-import").await?;
        business_member(&pool, "9999900004", m[11], "nts").await?;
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
        .execute(&pool)
        .await?;
        let broker = member(&pool).await?;
        business_member(&pool, "9999900001", broker, "nts").await?;
        joined_claim(&pool, broker, "9999900001", "합성 공인중개사 사무소").await?;
        joined_claim(&pool, m[7], "9999900001", "합성 상회").await?;
        // The flow probe's business is not asked about.
        let probe = member(&pool).await?;
        sqlx::query("INSERT INTO member.synthetic_member (member_id, kind) VALUES ($1, 'probe')")
            .bind(probe)
            .execute(&pool)
            .await?;
        business_member(&pool, "0000000000", probe, "nts").await?;
        let queries = Queries::from_contract(&schema()?)?;

        let report = check(&runner, &TestTaxOffice, &queries).await?;
        let ended = BTreeMap::from([
            ("office_gone".to_owned(), 1),
            ("office_stopped".to_owned(), 1),
        ]);
        assert_eq!(
            report,
            StandingReport {
                brokerage_ended: ended,
                representatives_off_roster: 1,
                businesses_asked: 4,
                businesses_changed: 4,
                businesses_suspended: 1,
                businesses_unknown: 1,
                business_ended: 2,
                business_ended_broker_office: 1,
            }
        );
        let held: Vec<Uuid> = sqlx::query_scalar(
            "SELECT member_id FROM member.brokerage_membership_current WHERE active \
             UNION ALL SELECT member_id FROM member.business_membership_current WHERE active ORDER BY 1",
        )
        .fetch_all(&pool)
        .await?;
        // The representative the roster dropped (m[1]) stays too: the roster is only counted for them.
        // The probe's stays because no office is asked about it.
        let mut expected = vec![m[0], m[1], m[2], m[5], m[6], m[7], m[8], m[11], stays, probe];
        expected.sort();
        assert_eq!(held, expected);
        assert_eq!(
            count(&pool, "SELECT count(*) FROM member.audit_event WHERE source = 'member' \
                          AND action IN ('brokerage.standing_end', 'business.standing_end')").await?,
            5
        );

        // A suspended office or business keeps its members, and the membership answer says it is suspended.
        let suspended_of = |answer: Option<serde_json::Value>| answer.and_then(|a| a["suspended"].as_bool());
        assert_eq!(suspended_of(queries.membership(&pool, resting_office, m[6]).await?), Some(true));
        assert_eq!(suspended_of(queries.membership(&pool, open_office, m[0]).await?), Some(false));
        assert_eq!(suspended_of(queries.business_membership(&pool, suspended, m[8]).await?), Some(true));
        assert_eq!(suspended_of(queries.business_membership(&pool, open, m[7]).await?), Some(false));

        // A second run ends nothing and keeps no standing again.
        let again = check(&runner, &TestTaxOffice, &queries).await?;
        assert_eq!(
            again,
            StandingReport {
                representatives_off_roster: 1,
                businesses_asked: 3,
                businesses_suspended: 1,
                businesses_unknown: 1,
                ..StandingReport::default()
            }
        );

        // A roster load gone wrong (no office at all) ends nothing.
        let empty = load(&pool).await?;
        sqlx::query("UPDATE member.real_estate_broker_office SET retired_by_load_id = $1 WHERE retired_by_load_id IS NULL")
            .bind(empty)
            .execute(&pool)
            .await?;
        assert!(check(&runner, &TestTaxOffice, &queries).await.is_err());
        assert_eq!(
            count(&pool, "SELECT count(*) FROM member.brokerage_membership_current WHERE active").await?,
            6
        );
        Ok(())
    })
    .await
}

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_listing_asks_the_tax_office_now_and_goes_on_the_last_standing_when_it_is_silent(
) -> TestResult {
    run_in_disposable_database("member_standing_now", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let runner = as_member_role(&pool).await?;
        let owner = member(&pool).await?;
        let open = business_member(&pool, "9999900001", owner, "nts").await?;
        let closed = business_member(&pool, "9999900003", owner, "nts").await?;
        let standings = "SELECT count(*) FROM member.business_standing";

        // Nothing asked yet and a silent tax office: unknown, nothing kept, the member waits no longer.
        assert_eq!(
            ask_now(&runner, Some(&SilentTaxOffice), open).await?,
            Some("unknown")
        );
        assert_eq!(ask_now(&runner, None, open).await?, Some("unknown"));
        // An answer is kept as the daily run keeps it; asking again keeps nothing twice.
        assert_eq!(
            ask_now(&runner, Some(&TestTaxOffice), open).await?,
            Some("open")
        );
        assert_eq!(
            ask_now(&runner, Some(&TestTaxOffice), open).await?,
            Some("open")
        );
        assert_eq!(count(&pool, standings).await?, 1);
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
                &pool,
                "SELECT count(*) FROM member.business_membership_current WHERE active"
            )
            .await?,
            1
        );
        assert_eq!(
            count(
                &pool,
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

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_lister_is_open_only_while_the_roster_or_the_tax_office_and_its_members_bear_it_out(
) -> TestResult {
    run_in_disposable_database("member_lister_standing", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let runner = as_member_role(&pool).await?;
        let first = load(&pool).await?;
        for (office, status) in [
            ("99999-2026-00001", "영업중"),
            ("99999-2026-00002", "휴업연장"),
            ("99999-2026-00003", "폐업"),
            ("99999-2026-00005", "영업중"),
        ] {
            roster_office(&pool, first, office, status).await?;
        }
        let mut offices = Vec::new();
        for office in ["99999-2026-00001", "99999-2026-00002", "99999-2026-00003", "99999-2026-00004", "99999-2026-00005"] {
            offices.push(office_member(&pool, office, member(&pool).await?, None, "broker").await?);
        }
        // Office 5's only member left.
        sqlx::query(
            "INSERT INTO member.brokerage_membership_version (brokerage_id, member_id, version, role, active, pending, \
             verified_by, staff_subject, staff_evidence) \
             SELECT brokerage_id, member_id, 2, role, false, false, 'staff', 'staff-sub', '탈퇴' \
             FROM member.brokerage_membership_current WHERE brokerage_id = $1",
        )
        .bind(offices[4])
        .execute(&pool)
        .await?;
        let open = business_member(&pool, "9999900001", member(&pool).await?, "nts").await?;
        let suspended = business_member(&pool, "9999900002", member(&pool).await?, "nts").await?;
        sqlx::query("INSERT INTO member.business_standing (business_id, standing) VALUES ($1, 'suspended')")
            .bind(suspended)
            .execute(&pool)
            .await?;
        let unknown = Uuid::now_v7();

        let answer = lister_standing(&runner, &[offices.clone(), vec![unknown]].concat(), &[open, suspended, unknown]).await?;
        let of = |kind: &str, id: Uuid| answer[kind][id.to_string()].as_str().map(str::to_owned);
        let stopped = Some("stopped".to_owned());
        assert_eq!(of("brokerages", offices[0]), Some("open".to_owned()));
        for id in [offices[1], offices[2], offices[3], offices[4], unknown] {
            assert_eq!(of("brokerages", id), stopped);
        }
        assert_eq!(of("businesses", open), Some("open".to_owned()));
        assert_eq!(of("businesses", suspended), stopped);
        assert_eq!(of("businesses", unknown), stopped);
        // A membership answer names the office's 대표, whose an 중개보조원's listings are; null with none.
        let queries = Queries::from_contract(&schema()?)?;
        let head = member(&pool).await?;
        office_member(&pool, "99999-2026-00001", head, None, "representative").await?;
        let first: Uuid = sqlx::query_scalar(
            "SELECT member_id FROM member.brokerage_membership_current WHERE brokerage_id = $1 AND role = 'broker'",
        )
        .bind(offices[0])
        .fetch_one(&pool)
        .await?;
        assert_eq!(queries.membership(&runner, offices[0], first).await?.map(|a| a["representative_member_id"].clone()), Some(serde_json::json!(head)));
        let second: Uuid = sqlx::query_scalar("SELECT member_id FROM member.brokerage_membership_current WHERE brokerage_id = $1")
            .bind(offices[1])
            .fetch_one(&pool)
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
