//! Whether an organization still does business, and the places its closing ends (`check-standing`, every day).
//!
//! - A broker office stands as the roster holds it, a business as the tax office last said (`member.organization_standing`).
//!   One that is closed, for good, ends every place in it; one that is paused keeps its people, and only its listings
//!   wait.
//! - Every business with someone in it is asked of the tax office in batches (상태조회), and what it says is kept when it
//!   changed. A number it does not know, or leaves out, says nothing: the standing kept before stands.
//! - A business a member joined on the tax office's word is looked at again by its trade name: when an open roster office
//!   is in its claim's building now and its trade name holds a broker office's word, the place ends (a broker office joins
//!   as an office). What staff decided stands.
//! - A representative the roster proved and no longer holds at that office is only counted: the roster is not the last
//!   word on an office's people.
//!
//! `lister-standing` answers the listing service's daily closing of stopped listers from what is kept, asking no one.

use std::collections::{BTreeMap, HashMap};

use anyhow::Context as _;
use foundation_shared_kernel::settings::non_blank;
use serde::Serialize;
use serde_json::{json, Value};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    PgConnection, PgPool,
};
use uuid::Uuid;

use crate::{
    membership::{
        store::{self as places, By, Change},
        EndedReason,
    },
    nts::{BusinessStatus, NtsRegistry, Registered, NTS_STATUS_URL, STATUS_BATCH},
    organization::{Kind, Standing},
    AppState, Queries,
};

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
    Ok(json!({
        "brokerages": lister_standing(&pool, &settings.brokerages).await?,
        "businesses": lister_standing(&pool, &settings.businesses).await?,
    }))
}

/// Whether each of `organizations` may still list, from what is kept: `open` (`member.organization_open`), `closed` for
/// good, as its listings close, or `stopped`, one there is no such organization of too.
///
/// # Errors
/// The store failed.
pub async fn lister_standing(
    pool: &PgPool,
    organizations: &[Uuid],
) -> sqlx::Result<BTreeMap<Uuid, &'static str>> {
    let found: Vec<(Uuid, Standing, bool)> = sqlx::query_as(
        "SELECT s.organization_id, s.standing, p.organization_id IS NOT NULL \
         FROM member.organization_standing s LEFT JOIN member.organization_open p USING (organization_id) \
         WHERE s.organization_id = ANY ($1)",
    )
    .bind(organizations)
    .fetch_all(pool)
    .await?;
    let found: HashMap<Uuid, (Standing, bool)> = found
        .into_iter()
        .map(|(id, standing, lists)| (id, (standing, lists)))
        .collect();
    Ok(organizations
        .iter()
        .map(|id| {
            let answer = match found.get(id) {
                Some((_, true)) => "open",
                Some((Standing::Closed, false)) => "closed",
                Some((Standing::Open | Standing::Paused, false)) | None => "stopped",
            };
            (*id, answer)
        })
        .collect())
}

/// What a run did, as its one JSON line says it.
#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct StandingReport {
    /// Places in an office that ended because it closed.
    pub brokerage_ended: u64,
    /// Representatives the roster no longer holds at their office: counted, their place kept.
    pub representatives_off_roster: i64,
    /// Businesses asked of the tax office.
    pub businesses_asked: u64,
    /// Businesses whose standing changed since it was last kept.
    pub businesses_changed: u64,
    /// Businesses the tax office holds suspended now.
    pub businesses_paused: u64,
    /// Numbers the tax office does not know, or left out of its answer.
    pub businesses_unknown: u64,
    /// Places in a business that ended because it closed.
    pub business_ended: u64,
    /// Places in a business that ended because it is a broker office by its trade name and the roster today.
    pub business_ended_broker_office: u64,
}

/// Runs the standing checks on the store `settings` names.
///
/// # Errors
/// The store or the tax office failed, or the roster holds no office at all.
pub async fn run(settings: &StandingSettings) -> anyhow::Result<StandingReport> {
    // The member service's login ends a statement in a screen's 5 s (infra/aws-base/foundation-bootstrap.sql); this daily job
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

/// The offices by the roster, then the businesses by the tax office and by their trade names.
///
/// # Errors
/// The store or the tax office failed, or the roster holds no office at all.
pub async fn check(
    pool: &PgPool,
    registry: &dyn BusinessStatus,
    queries: &Queries,
) -> anyhow::Result<StandingReport> {
    // An empty roster is a load gone wrong, not every office closed.
    let roster: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.real_estate_broker_office WHERE retired_by_load_id IS NULL)",
    )
    .fetch_one(pool)
    .await?;
    anyhow::ensure!(roster, "the roster holds no office: nothing is ended");
    let mut report = StandingReport {
        brokerage_ended: end_all(
            pool,
            &closed(pool, Kind::Brokerage).await?,
            EndedReason::OrganizationClosed,
        )
        .await?,
        representatives_off_roster: representatives_off_roster(pool).await?,
        ..StandingReport::default()
    };
    ask_all(pool, registry, &mut report).await?;
    // Also what a run that broke off kept as closed and did not end.
    report.business_ended = end_all(
        pool,
        &closed(pool, Kind::Business).await?,
        EndedReason::OrganizationClosed,
    )
    .await?;
    report.business_ended_broker_office = end_all(
        pool,
        &broker_offices(pool, queries).await?,
        EndedReason::Removed,
    )
    .await?;
    Ok(report)
}

/// A place: its organization and its member.
type PlaceOf = (Uuid, Uuid);

/// Ends each of `places` for `reason`, one transaction a place: how many.
async fn end_all(pool: &PgPool, places: &[PlaceOf], reason: EndedReason) -> anyhow::Result<u64> {
    let mut ended = 0;
    for (organization_id, member_id) in places {
        let mut tx = pool.begin().await?;
        ended += u64::from(
            places::change(
                &mut tx,
                *organization_id,
                *member_id,
                Change::End(reason),
                By::Service,
            )
            .await?,
        );
        tx.commit().await?;
    }
    Ok(ended)
}

/// The places in the organizations of `kind` that are closed.
async fn closed(pool: &PgPool, kind: Kind) -> sqlx::Result<Vec<PlaceOf>> {
    sqlx::query_as(
        "SELECT m.organization_id, m.member_id FROM member.membership m \
         JOIN member.organization_standing s USING (organization_id) \
         WHERE m.active AND s.kind = $1 AND s.standing = 'closed' ORDER BY m.organization_id, m.member_id",
    )
    .bind(kind)
    .fetch_all(pool)
    .await
}

/// The representatives whom the roster proved and holds at their office no more.
async fn representatives_off_roster(pool: &PgPool) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT count(*) FROM member.membership m \
         JOIN member.membership_version v USING (organization_id, member_id, version) \
         JOIN member.organization o USING (organization_id) \
         JOIN member.real_estate_broker_member proven ON proven.id = v.roster_person_id \
         WHERE m.active AND m.role = 'representative' \
           AND NOT EXISTS (SELECT FROM member.real_estate_broker_member now \
                            WHERE replace(now.name_key, ' ', '') = replace(proven.name_key, ' ', '') \
                              AND now.sigungu_code = o.sigungu_code AND now.registration_no = o.registration_number \
                              AND now.retired_by_load_id IS NULL)",
    )
    .fetch_one(pool)
    .await
}

/// The places a member joined on a claim the tax office confirmed whose building holds an open roster office now and whose
/// trade name, its spaces removed, holds a broker office's word (x-member.broker_office).
async fn broker_offices(pool: &PgPool, queries: &Queries) -> sqlx::Result<Vec<PlaceOf>> {
    sqlx::query_as(
        "SELECT m.organization_id, m.member_id FROM member.membership m \
         WHERE m.active AND m.kind = 'business' AND m.verified_through = 'nts' AND EXISTS ( \
           SELECT FROM member.claim c JOIN member.real_estate_broker_office o \
               ON o.place_id = c.place_id AND o.retired_by_load_id IS NULL AND o.status_name = $1 \
            WHERE c.member_id = m.member_id AND c.organization_id = m.organization_id \
              AND EXISTS (SELECT FROM unnest($2::text[]) word \
                           WHERE strpos(regexp_replace(c.trade_name, '\\s', '', 'g'), word) > 0)) \
         ORDER BY m.organization_id, m.member_id",
    )
    .bind(&queries.broker_office_open)
    .bind(&queries.broker_office_words)
    .fetch_all(pool)
    .await
}

/// Asks the tax office of every business with someone in it, and keeps what it says.
async fn ask_all(
    pool: &PgPool,
    registry: &dyn BusinessStatus,
    report: &mut StandingReport,
) -> anyhow::Result<()> {
    let businesses: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT o.organization_id, o.registration_number FROM member.organization o \
         WHERE EXISTS (SELECT FROM member.membership m \
                        WHERE m.organization_id = o.organization_id AND m.active AND m.kind = 'business') \
         ORDER BY o.registration_number",
    )
    .fetch_all(pool)
    .await?;
    for batch in businesses.chunks(STATUS_BATCH) {
        let numbers: Vec<String> = batch.iter().map(|(_, number)| number.clone()).collect();
        let said = registry.statuses(&numbers).await?;
        let mut tx = pool.begin().await?;
        for (organization_id, number) in batch {
            report.businesses_asked += 1;
            let Some(standing) = said.get(number).copied().and_then(standing_of) else {
                report.businesses_unknown += 1;
                continue;
            };
            report.businesses_changed +=
                u64::from(keep(&mut tx, *organization_id, standing).await?);
            report.businesses_paused += u64::from(standing == Standing::Paused);
        }
        tx.commit().await?;
    }
    Ok(())
}

/// The standing the tax office's word means; none when it does not know the number, which says nothing of it.
const fn standing_of(said: Registered) -> Option<Standing> {
    match said {
        Registered::Open => Some(Standing::Open),
        Registered::Suspended => Some(Standing::Paused),
        Registered::Closed => Some(Standing::Closed),
        Registered::NoMatch => None,
    }
}

/// Keeps what the tax office said of a business when it changed: whether it did.
async fn keep(
    tx: &mut PgConnection,
    organization_id: Uuid,
    standing: Standing,
) -> sqlx::Result<bool> {
    let kept = sqlx::query(
        "INSERT INTO member.nts_standing (organization_id, standing, checked_at) \
         SELECT $1, $2, clock_timestamp() WHERE $2 IS DISTINCT FROM ( \
             SELECT standing FROM member.nts_standing WHERE organization_id = $1 ORDER BY checked_at DESC LIMIT 1)",
    )
    .bind(organization_id)
    .bind(standing)
    .execute(&mut *tx)
    .await?;
    Ok(kept.rows_affected() > 0)
}

/// How a business stands as the tax office says now, asked when a member lists for it, and kept.
///
/// None when it does not know the number, does not answer in time or cannot be asked: the standing kept before stands,
/// and the member waits no longer than the ask. A closed one's places are ended by the daily run.
///
/// # Errors
/// The store failed.
pub(crate) async fn ask_now(
    state: &AppState,
    organization_id: Uuid,
    registration_number: &str,
) -> anyhow::Result<Option<Standing>> {
    let Some(registry) = &state.standing else {
        return Ok(None);
    };
    let said = match registry.status_now(registration_number).await {
        Ok(said) => said,
        // The registry's errors name no key.
        Err(error) => {
            tracing::warn!(%organization_id, %error, "the tax office did not answer a listing's ask");
            return Ok(None);
        }
    };
    let Some(standing) = standing_of(said) else {
        return Ok(None);
    };
    let mut tx = state.pool.begin().await?;
    keep(&mut tx, organization_id, standing).await?;
    tx.commit().await?;
    Ok(Some(standing))
}
