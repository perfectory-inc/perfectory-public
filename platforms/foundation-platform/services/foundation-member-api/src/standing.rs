//! The daily standing run (`check-standing`): what the roster and the tax office say today ends the memberships they
//! no longer bear out, the old Gongzzang's imported ones with the rest.
//!
//! - An office the roster dropped (a row loaded before, none now: closed) or holds as 폐업 or 업무정지 ends every
//!   membership in it. A representative the roster proved (`verified_roster_member_id`) and no longer holds at that office is only
//!   counted, as is everyone else the roster drops: no one's membership ends and no one is told; the representative
//!   takes people out (owner 2026-12-02: the roster is not the last word on an office's people). An office the roster
//!   never held (staff placed it on documents) is not the roster's to end.
//! - Every business a member represents is asked of the tax office (상태조회) in batches; a change of its standing is
//!   kept (`member.business_standing`), and a closed one's memberships end. A suspended one stays: its membership
//!   answer says `suspended` and the listing service takes no new listing for it, as for an office the roster holds
//!   as 휴업. A number the tax office does not know, or leaves out, is only counted: the standing last kept stands, so
//!   a suspended business does not open again on it.
//! - A business a member joined on the tax office's word is decided again by its trade name: when its claim's place and
//!   동·층·호 are an open roster office's today and its trade name holds a broker office's word, the membership ends (a
//!   broker office joins as an office). Who the roster's 대표 is was not kept, and staff's decisions stand.
//!
//! `lister-standing` answers the listing service's daily closing of stopped listers from what is kept, asking no one.

use std::collections::BTreeMap;

use anyhow::Context as _;
use foundation_shared_kernel::settings::non_blank;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    PgConnection, PgPool,
};
use uuid::Uuid;

use crate::business::{BusinessStatus, NtsRegistry, Registered, NTS_STATUS_URL, STATUS_BATCH};
use crate::Queries;

/// The settings of a standing run.
#[derive(clap::Args)]
pub struct StandingSettings {
    /// The `foundation` database as the member service's role (`foundation_member`).
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::MEMBER_API_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// The data.go.kr service key the tax office's standing is asked with.
    #[arg(long = "data-go-kr-service-key", env = "DATA_GO_KR_SERVICE_KEY", hide_env_values = true, value_parser = non_blank)]
    pub data_go_kr_service_key: String,
}

/// The settings of a lister standing answer.
#[derive(clap::Args)]
pub struct ListerStandingSettings {
    /// The `foundation` database as the member service's role (`foundation_member`).
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::MEMBER_API_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// The offices asked of.
    #[arg(long, num_args = 0..)]
    pub brokerages: Vec<Uuid>,
    /// The businesses asked of.
    #[arg(long, num_args = 0..)]
    pub businesses: Vec<Uuid>,
}

/// Answers whether each office and business `settings` names may still list, on the store it names.
///
/// # Errors
/// The store failed.
pub async fn run_lister_standing(settings: &ListerStandingSettings) -> anyhow::Result<Value> {
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect(&settings.database_url)
        .await
        .context("the member store does not connect")?;
    Ok(lister_standing(&pool, &settings.brokerages, &settings.businesses).await?)
}

/// `{"brokerages": {id: "open"|"stopped"|"closed"}, "businesses": {…}}` from what is kept, nothing asked of the tax
/// office.
///
/// An office is open while the roster holds it neither 휴업 (as the membership answer's `suspended`), 폐업 nor 업무정지
/// and it has an active member; a business is open while its kept standing is neither suspended nor closed and it has
/// an active representative. Closed is for good, as its listings close: a business whose kept standing is closed, an
/// office the roster holds 폐업 or has left out of two loads in a row (one load gone wrong closes none), and not one the
/// roster holds under another district now. Every other, an id there is no such office or business of too, is stopped.
///
/// # Errors
/// The store failed.
pub async fn lister_standing(
    pool: &PgPool,
    brokerages: &[Uuid],
    businesses: &[Uuid],
) -> sqlx::Result<Value> {
    let open_offices: Vec<Uuid> = sqlx::query_scalar(&format!(
        "SELECT b.brokerage_id FROM member.brokerage b \
         JOIN member.real_estate_broker_office o ON o.sigungu_code = b.sigungu_code \
         AND o.registration_no = b.registration_no AND o.retired_by_load_id IS NULL \
         WHERE b.brokerage_id = ANY($1) AND NOT {} AND o.status_name NOT IN ('폐업', '업무정지') \
         AND EXISTS (SELECT FROM member.brokerage_membership_current s WHERE s.brokerage_id = b.brokerage_id AND s.active)",
        crate::ROSTER_SUSPENDED
    ))
    .bind(brokerages)
    .fetch_all(pool)
    .await?;
    let open_businesses: Vec<Uuid> = sqlx::query_scalar(
        "SELECT b.business_id FROM member.business b WHERE b.business_id = ANY($1) \
         AND EXISTS (SELECT FROM member.business_membership_current s WHERE s.business_id = b.business_id AND s.active) \
         AND NOT EXISTS (SELECT FROM member.business_standing_current t \
                         WHERE t.business_id = b.business_id AND t.standing IN ('suspended', 'closed'))",
    )
    .bind(businesses)
    .fetch_all(pool)
    .await?;
    let closed_offices: Vec<Uuid> = sqlx::query_scalar(
        "SELECT b.brokerage_id FROM member.brokerage b \
         JOIN member.real_estate_broker_office o USING (sigungu_code, registration_no) \
         WHERE b.brokerage_id = ANY($1) \
         GROUP BY b.brokerage_id \
         HAVING (bool_or(o.retired_by_load_id IS NULL) \
                 AND bool_and(o.retired_by_load_id IS NOT NULL OR o.status_name IS NOT DISTINCT FROM '폐업')) \
             OR (NOT EXISTS (SELECT FROM member.real_estate_broker_office h \
                             WHERE h.registration_key = ANY(array_agg(o.registration_key)) AND h.retired_by_load_id IS NULL) \
                 AND 2 <= (SELECT count(*) FROM member.real_estate_broker_lookup_load l \
                           WHERE l.completes_load AND l.id >= max(o.retired_by_load_id)))",
    )
    .bind(brokerages)
    .fetch_all(pool)
    .await?;
    let closed_businesses: Vec<Uuid> = sqlx::query_scalar(
        "SELECT business_id FROM member.business_standing_current WHERE business_id = ANY($1) AND standing = 'closed'",
    )
    .bind(businesses)
    .fetch_all(pool)
    .await?;
    let answer = |asked: &[Uuid], open: &[Uuid], closed: &[Uuid]| {
        asked
            .iter()
            .map(|id| {
                (
                    id.to_string(),
                    if open.contains(id) {
                        "open"
                    } else if closed.contains(id) {
                        "closed"
                    } else {
                        "stopped"
                    },
                )
            })
            .collect::<BTreeMap<_, _>>()
    };
    Ok(json!({
        "brokerages": answer(brokerages, &open_offices, &closed_offices),
        "businesses": answer(businesses, &open_businesses, &closed_businesses),
    }))
}

/// What a run did, as its one JSON line says it.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct StandingReport {
    /// Office memberships ended, by why: `office_gone`, `office_closed`, `office_stopped`.
    pub brokerage_ended: BTreeMap<String, u64>,
    /// Representatives the roster no longer holds at their office: counted, their membership kept.
    pub representatives_off_roster: u64,
    /// Businesses asked of the tax office.
    pub businesses_asked: u64,
    /// Businesses whose standing changed since it was last kept.
    pub businesses_changed: u64,
    /// Businesses the tax office holds suspended now.
    pub businesses_suspended: u64,
    /// Numbers the tax office does not know, or left out of its answer.
    pub businesses_unknown: u64,
    /// Business memberships ended because the business closed.
    pub business_ended: u64,
    /// Business memberships ended because the trade name and the roster say broker office today.
    pub business_ended_broker_office: u64,
}

/// Runs the standing checks on the store `settings` names.
///
/// # Errors
/// The store or the tax office failed, or the roster holds no office at all.
pub async fn run(settings: &StandingSettings) -> anyhow::Result<StandingReport> {
    // The member service's login ends a statement in a screen's 5 s (infra/aws/foundation-bootstrap.sql); this daily job
    // reads the whole roster at once.
    let options = settings
        .database_url
        .parse::<PgConnectOptions>()?
        .options([("statement_timeout", "5min")]);
    let pool = PgPoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .context("the member store does not connect")?;
    let registry = NtsRegistry::new(NTS_STATUS_URL, settings.data_go_kr_service_key.clone())?;
    let queries = Queries::from_contract(&crate::schema()?)?;
    check(&pool, &registry, &queries).await
}

/// The roster's checks, then the tax office's, then the businesses decided again by their trade names.
///
/// # Errors
/// The store or the tax office failed, or the roster holds no office at all.
pub async fn check(
    pool: &PgPool,
    registry: &dyn BusinessStatus,
    queries: &Queries,
) -> anyhow::Result<StandingReport> {
    let mut report = StandingReport::default();
    check_offices(pool, &mut report).await?;
    check_businesses(pool, registry, &mut report).await?;
    let mut tx = pool.begin().await?;
    for (business_id, member_id, version) in broker_office_memberships(&mut tx, queries).await? {
        sqlx::query(
            "INSERT INTO member.business_membership_version (business_id, member_id, version, active, verified_by) \
             VALUES ($1, $2, $3, false, 'nts')",
        )
        .bind(business_id)
        .bind(member_id)
        .bind(version + 1)
        .execute(&mut *tx)
        .await?;
        audit(
            &mut tx,
            "business.standing_end",
            member_id,
            &json!({ "business_id": business_id, "version": version + 1, "why": "broker_office" }),
        )
        .await?;
        report.business_ended_broker_office += 1;
    }
    tx.commit().await?;
    Ok(report)
}

/// The active memberships a member joined on a claim the tax office confirmed (`nts`) whose claim's building (place)
/// holds an open roster office now, whatever its 동·층·호, and whose trade name, its spaces removed, holds a broker
/// office's word (x-member.broker_office): the trade name's rule of a claim's decision, again. Each business, member
/// and version.
async fn broker_office_memberships(
    tx: &mut PgConnection,
    queries: &Queries,
) -> sqlx::Result<Vec<(Uuid, Uuid, i32)>> {
    sqlx::query_as(
        "SELECT s.business_id, s.member_id, s.version \
         FROM member.business_membership_current s JOIN member.business b USING (business_id) \
         WHERE s.active AND s.verified_by = 'nts' AND EXISTS ( \
           SELECT FROM member.business_claim c \
           JOIN member.business_claim_decision d USING (claim_id) \
           JOIN member.business_claim_place p USING (claim_id) \
           JOIN member.real_estate_broker_office o \
             ON o.place_id = p.place_id AND o.retired_by_load_id IS NULL AND o.status_name = $1 \
           WHERE c.member_id = s.member_id AND c.business_no = b.business_no AND d.outcome = 'joined' \
             AND EXISTS (SELECT FROM unnest($2::text[]) w \
                         WHERE strpos(regexp_replace(c.trade_name, '\\s', '', 'g'), w) > 0)) \
         ORDER BY s.business_id, s.member_id",
    )
    .bind(&queries.broker_office_open)
    .bind(&queries.broker_office_words)
    .fetch_all(&mut *tx)
    .await
}

/// The active office memberships the roster no longer bears out, with why (`person_gone` is only counted).
const UNBORNE_OFFICE_MEMBERSHIPS: &str = "\
SELECT DISTINCT brokerage_id, member_id, version, role, why FROM (
SELECT s.brokerage_id, s.member_id, s.version, s.role,
       CASE WHEN o.id IS NULL AND EXISTS (SELECT FROM member.real_estate_broker_office r
                                           WHERE r.sigungu_code = b.sigungu_code AND r.registration_no = b.registration_no)
              THEN 'office_gone'
            WHEN o.status_name = '폐업' AND NOT EXISTS (SELECT FROM member.real_estate_broker_office h
                          WHERE h.sigungu_code = b.sigungu_code AND h.registration_no = b.registration_no
                            AND h.retired_by_load_id IS NULL AND h.status_name IS DISTINCT FROM '폐업')
              THEN 'office_closed'
            WHEN o.status_name = '업무정지' THEN 'office_stopped'
            WHEN s.role = 'representative' AND EXISTS (SELECT FROM member.real_estate_broker_member v
                          WHERE v.id = s.verified_roster_member_id
                            AND NOT EXISTS (SELECT FROM member.real_estate_broker_member m
                                             WHERE replace(m.name_key, ' ', '') = replace(v.name_key, ' ', '') AND m.sigungu_code = b.sigungu_code
                                               AND m.registration_no = b.registration_no AND m.retired_by_load_id IS NULL))
              THEN 'person_gone'
       END AS why
  FROM member.brokerage_membership_current s
  JOIN member.brokerage b USING (brokerage_id)
  LEFT JOIN member.real_estate_broker_office o
    ON o.sigungu_code = b.sigungu_code AND o.registration_no = b.registration_no AND o.retired_by_load_id IS NULL
 WHERE s.active) unborne
 WHERE why IS NOT NULL
 ORDER BY brokerage_id, member_id";

async fn check_offices(pool: &PgPool, report: &mut StandingReport) -> anyhow::Result<()> {
    // An empty roster is a load gone wrong, not every office closed.
    let offices: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM member.real_estate_broker_office WHERE retired_by_load_id IS NULL",
    )
    .fetch_one(pool)
    .await?;
    anyhow::ensure!(offices > 0, "the roster holds no office: nothing is ended");
    let unborne: Vec<(Uuid, Uuid, i32, String, String)> =
        sqlx::query_as(UNBORNE_OFFICE_MEMBERSHIPS)
            .fetch_all(pool)
            .await?;
    for (brokerage_id, member_id, version, role, why) in unborne {
        if why == "person_gone" {
            report.representatives_off_roster += 1;
            continue;
        }
        let mut tx = pool.begin().await?;
        sqlx::query(
            "INSERT INTO member.brokerage_membership_version \
             (brokerage_id, member_id, version, role, active, pending, verified_by) \
             VALUES ($1, $2, $3, $4, false, false, 'registry')",
        )
        .bind(brokerage_id)
        .bind(member_id)
        .bind(version + 1)
        .bind(&role)
        .execute(&mut *tx)
        .await?;
        audit(
            &mut tx,
            "brokerage.standing_end",
            member_id,
            &json!({ "brokerage_id": brokerage_id, "version": version + 1, "why": why }),
        )
        .await?;
        tx.commit().await?;
        *report.brokerage_ended.entry(why).or_default() += 1;
    }
    Ok(())
}

/// The standing kept of what the tax office said; none when it does not know the number, which says nothing of it.
const fn standing_name(standing: &Registered) -> Option<&'static str> {
    match standing {
        Registered::Open => Some("open"),
        Registered::Suspended => Some("suspended"),
        Registered::Closed => Some("closed"),
        Registered::NoMatch => None,
    }
}

async fn check_businesses(
    pool: &PgPool,
    registry: &dyn BusinessStatus,
    report: &mut StandingReport,
) -> anyhow::Result<()> {
    let businesses: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT DISTINCT b.business_id, b.business_no FROM member.business b \
         JOIN member.business_membership_current s USING (business_id) WHERE s.active ORDER BY b.business_no",
    )
    .fetch_all(pool)
    .await?;
    for batch in businesses.chunks(STATUS_BATCH) {
        let numbers: Vec<String> = batch.iter().map(|(_, number)| number.clone()).collect();
        let found = registry.statuses(&numbers).await?;
        for (business_id, number) in batch {
            report.businesses_asked += 1;
            let Some(standing) = found.get(number) else {
                report.businesses_unknown += 1;
                continue;
            };
            let mut tx = pool.begin().await?;
            let (changed, ended) = keep(&mut tx, *business_id, standing).await?;
            tx.commit().await?;
            report.businesses_changed += changed;
            report.business_ended += ended;
            match standing {
                Registered::Suspended => report.businesses_suspended += 1,
                Registered::NoMatch => report.businesses_unknown += 1,
                Registered::Closed | Registered::Open => {}
            }
        }
    }
    Ok(())
}

/// Keeps what the tax office said of `business_id` when it changed, and ends a closed business's memberships: whether
/// it changed (0 or 1) and how many memberships ended. A number it does not know keeps nothing. The daily run and a
/// listing's own ask ([`ask_now`]) both keep through it.
async fn keep(
    tx: &mut PgConnection,
    business_id: Uuid,
    standing: &Registered,
) -> anyhow::Result<(u64, u64)> {
    let Some(name) = standing_name(standing) else {
        return Ok((0, 0));
    };
    let kept = sqlx::query(
        "INSERT INTO member.business_standing (business_id, standing) SELECT $1, $2 \
         WHERE $2 IS DISTINCT FROM (SELECT standing FROM member.business_standing_current WHERE business_id = $1)",
    )
    .bind(business_id)
    .bind(name)
    .execute(&mut *tx)
    .await?;
    let ended = if matches!(standing, Registered::Closed) {
        end_business(tx, business_id).await?
    } else {
        0
    };
    Ok((kept.rows_affected(), ended))
}

/// The standing of `business_id` as the tax office says it now, asked when a member lists for it.
///
/// It is kept as the daily run keeps it (a closed one's memberships end). When the tax office does not know the number,
/// does not answer in time or fails, the standing last kept (`unknown` when none was): the member waits no longer than
/// the ask.
/// `None` when there is no such business.
///
/// # Errors
/// The store failed.
pub async fn ask_now(
    pool: &PgPool,
    registry: Option<&dyn BusinessStatus>,
    business_id: Uuid,
) -> anyhow::Result<Option<&'static str>> {
    let Some(number) = sqlx::query_scalar::<_, String>(
        "SELECT business_no FROM member.business WHERE business_id = $1",
    )
    .bind(business_id)
    .fetch_optional(pool)
    .await?
    else {
        return Ok(None);
    };
    if let Some(registry) = registry {
        match registry.status_now(&number).await {
            Ok(standing) => {
                let mut tx = pool.begin().await?;
                keep(&mut tx, business_id, &standing).await?;
                tx.commit().await?;
                if let Some(name) = standing_name(&standing) {
                    return Ok(Some(name));
                }
            }
            // The registry's errors name no key (business.rs ask).
            Err(error) => {
                tracing::warn!(%business_id, error = %error, "the tax office did not answer a listing's ask");
            }
        }
    }
    let last: Option<String> = sqlx::query_scalar(
        "SELECT standing FROM member.business_standing_current WHERE business_id = $1",
    )
    .bind(business_id)
    .fetch_optional(pool)
    .await?;
    Ok(Some(match last.as_deref() {
        Some("open") => "open",
        Some("suspended") => "suspended",
        Some("closed") => "closed",
        _ => "unknown",
    }))
}

/// Ends every active membership of the closed business `business_id`: how many.
async fn end_business(tx: &mut PgConnection, business_id: Uuid) -> anyhow::Result<u64> {
    let held: Vec<(Uuid, i32)> = sqlx::query_as(
        "SELECT member_id, version FROM member.business_membership_current WHERE business_id = $1 AND active",
    )
    .bind(business_id)
    .fetch_all(&mut *tx)
    .await?;
    for (member_id, version) in &held {
        sqlx::query(
            "INSERT INTO member.business_membership_version (business_id, member_id, version, active, verified_by) \
             VALUES ($1, $2, $3, false, 'nts')",
        )
        .bind(business_id)
        .bind(member_id)
        .bind(version + 1)
        .execute(&mut *tx)
        .await?;
        audit(
            tx,
            "business.standing_end",
            *member_id,
            &json!({ "business_id": business_id, "version": version + 1, "why": "closed" }),
        )
        .await?;
    }
    Ok(u64::try_from(held.len())?)
}

/// `GET /v1/businesses/{business_id}/standing`: the tax office's standing of the business now ([`ask_now`]).
///
/// The listing service asks it before a business lists or submits for review: `{"standing": …}`, one of `open`,
/// `suspended`, `closed` and `unknown` (nothing known now and nothing kept), `404` when there is no such business. A GET that keeps what it heard, as the daily run would: asking twice keeps nothing twice.
pub async fn business_standing(
    axum::extract::State(state): axum::extract::State<crate::AppState>,
    axum::extract::Path(business_id): axum::extract::Path<Uuid>,
) -> axum::response::Response {
    use axum::response::IntoResponse as _;
    match ask_now(&state.pool, state.standing.as_deref(), business_id).await {
        Ok(Some(standing)) => axum::Json(json!({ "standing": standing })).into_response(),
        Ok(None) => axum::http::StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "a business standing ask failed"
            );
            axum::http::StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The run's audit event of source `member` on `member_id`: a system's change, no person's.
async fn audit(
    tx: &mut PgConnection,
    action: &str,
    member_id: Uuid,
    after: &Value,
) -> sqlx::Result<()> {
    let event_id = Uuid::now_v7();
    sqlx::query(
        "SELECT member.audit($1, now(), 'member', $2, $3, 'modify', 'system', NULL, 'check-standing', NULL, false, \
         NULL, 'member', $4, NULL, $5, NULL, NULL, NULL, 'succeeded', NULL, NULL)",
    )
    .bind(event_id)
    .bind(event_id.to_string())
    .bind(action)
    .bind(member_id.to_string())
    .bind(after)
    .execute(&mut *tx)
    .await
    .map(|_| ())
}
