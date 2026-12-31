//! Whether an organization still does business, and the places its closing ends (`check-standing`, every day). The same run
//! asks buyers whether they still look ([`validity`]).
//!
//! - A broker office stands as the roster holds it, a business as the tax office last said (`member.organization_standing`).
//!   One that is closed, for good, ends every place in it; one that is paused keeps its people, and only its listings
//!   wait.
//! - Every workplace of a business with someone in it is asked of the tax office in batches (상태조회), and what it says is
//!   kept when it changed. A number it does not know, or leaves out, says nothing: the standing kept before stands. The
//!   business is open while one of its workplaces is.
//! - A batch the tax office does not answer changes nothing of its businesses; the rest of the run is done all the same, and
//!   then fails, so that it is asked again.
//! - A number closed into its head office's (단위과세 전환) is no closing: the business goes on, so its places and listings
//!   stay. When no other workplace of it is open, its members are told once to join by the head office's number.
//! - A business a member joined on the tax office's word is looked at again by its trade name: when an open roster office
//!   is in its claim's building now and its trade name holds a broker office's word, the place ends (a broker office joins
//!   as an office). What staff decided stands.
//! - A representative the roster proved and no longer holds at that office is only counted: the roster is not the last
//!   word on an office's people.
//!
//! A preview is the same run in one transaction that is rolled back.

use std::collections::{BTreeMap, BTreeSet};

use foundation_shared_kernel::settings::non_blank;
use serde::Serialize;
use service_shell::commit;
use sqlx::{Acquire as _, PgConnection, PgPool};
use uuid::Uuid;

use crate::{
    deal::{
        tally::{tally, Tally},
        validity::{self, Validity},
    },
    membership::{
        store::{self as places, By, Change},
        EndedReason,
    },
    nts::{BusinessStatus, NtsRegistry, Registered, NTS_STATUS_URL, STATUS_BATCH},
    organization::{Kind, Standing, Workplace, WorkplaceStanding},
    place, AppState, Queries,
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
    /// Does everything, says what it did to which organization, and keeps none of it.
    #[arg(long)]
    pub preview: bool,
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
    /// Their workplaces, each a number asked.
    pub workplaces_asked: u64,
    /// Workplaces whose standing changed since it was last kept.
    pub businesses_changed: u64,
    /// Businesses suspended now: no workplace of theirs is open.
    pub businesses_paused: u64,
    /// Businesses with no workplace open but one closed into its head office's number.
    pub businesses_merged: u64,
    /// Corporations that are two businesses here: one joined without its 법인등록번호 confirmed before another did with it.
    pub corporations_in_two: i64,
    /// Numbers the tax office does not know, or left out of its answer.
    pub businesses_unknown: u64,
    /// Places in a business that ended because it closed.
    pub business_ended: u64,
    /// Places in a business that ended because it is a broker office by its trade name and the roster today.
    pub business_ended_broker_office: u64,
    /// Buying requests whose members were asked whether they still look.
    pub deal_requests_asked: u64,
    /// How the members' requests stand after it.
    #[serde(flatten)]
    pub deals: Tally,
}

/// Why a run changes an organization.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Why {
    /// It closed.
    Closed,
    /// It is suspended since this run.
    Paused,
    /// It is a broker office that joined as a business.
    BrokerOffice,
    /// Its number was closed into its head office's.
    Merged,
}

/// An organization a run changes, by its id alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Changed {
    /// Which.
    pub organization_id: Uuid,
    /// Why.
    pub why: Why,
    /// Whether its listings may be out after the run.
    pub open: bool,
}

/// What a run would do.
#[derive(Debug, PartialEq, Eq, Serialize)]
pub struct Preview {
    /// The counts the run would print.
    #[serde(flatten)]
    pub report: StandingReport,
    /// The organizations it would change.
    pub organizations: Vec<Changed>,
}

/// Runs the standing checks on the store `settings` names: its report, or its preview.
///
/// # Errors
/// The store or the tax office failed, or the roster holds no office at all.
pub async fn run(settings: &StandingSettings) -> anyhow::Result<serde_json::Value> {
    // The member service's login ends a statement in a screen's 5 s (infra/aws-base/foundation-bootstrap.sql); this daily job
    // reads the whole roster at once. A preview's transaction is idle while the tax office is asked.
    let long = [
        ("statement_timeout", "5min"),
        ("idle_in_transaction_session_timeout", "5min"),
    ];
    let pool = service_shell::store_with(&settings.database_url, 1, &long).await?;
    let registry = NtsRegistry::new(NTS_STATUS_URL, settings.data_go_kr_service_key.clone())?;
    let queries = Queries::from_contract(&crate::schema()?)?;
    if settings.preview {
        let preview = preview(&pool, &registry, &queries).await?;
        return Ok(serde_json::to_value(preview)?);
    }
    let (report, _) = whole(&mut *pool.acquire().await?, &registry, &queries).await?;
    Ok(serde_json::to_value(report)?)
}

/// What the run would do, none of it kept: neither a row nor a notification.
///
/// # Errors
/// As the run's.
pub async fn preview(
    pool: &PgPool,
    registry: &dyn BusinessStatus,
    queries: &Queries,
) -> anyhow::Result<Preview> {
    let mut tx = pool.begin().await?;
    let (report, changed) = whole(&mut tx, registry, queries).await?;
    let open: Vec<Uuid> = sqlx::query_scalar(
        "SELECT organization_id FROM member.organization_open WHERE organization_id = ANY($1)",
    )
    .bind(changed.keys().copied().collect::<Vec<_>>())
    .fetch_all(&mut *tx)
    .await?;
    tx.rollback().await?;
    let organizations = changed
        .into_iter()
        .map(|(organization_id, why)| Changed {
            organization_id,
            why,
            open: open.contains(&organization_id),
        })
        .collect();
    Ok(Preview {
        report,
        organizations,
    })
}

/// The buyers asked, then the standing checks: what was done, and to which organizations.
async fn whole(
    store: &mut PgConnection,
    registry: &dyn BusinessStatus,
    queries: &Queries,
) -> anyhow::Result<(StandingReport, BTreeMap<Uuid, Why>)> {
    // First: a tax office that does not answer holds back no question.
    let deal_requests_asked = validity::ask(&mut *store, &Validity::from_contract()?).await?;
    let (mut report, changed, unanswered) = settle(store, registry, queries).await?;
    report.deal_requests_asked = deal_requests_asked;
    report.deals = tally(store).await?;
    unanswered.map_or(Ok((report, changed)), Err)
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
    let (report, _, unanswered) = settle(&mut *pool.acquire().await?, registry, queries).await?;
    unanswered.map_or(Ok(report), Err)
}

/// [`check`] to its end, which organizations it changed, and why the tax office did not answer when it did not.
async fn settle(
    store: &mut PgConnection,
    registry: &dyn BusinessStatus,
    queries: &Queries,
) -> anyhow::Result<(StandingReport, BTreeMap<Uuid, Why>, Option<anyhow::Error>)> {
    // An empty roster is a load gone wrong, not every office closed.
    let roster: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM member.real_estate_broker_office WHERE retired_by_load_id IS NULL)",
    )
    .fetch_one(&mut *store)
    .await?;
    anyhow::ensure!(roster, "the roster holds no office: nothing is ended");
    let offices = closed(store, Kind::Brokerage).await?;
    let mut report = StandingReport {
        brokerage_ended: end_all(store, &offices, EndedReason::OrganizationClosed).await?,
        representatives_off_roster: representatives_off_roster(store).await?,
        corporations_in_two: corporations_in_two(store).await?,
        ..StandingReport::default()
    };
    let (mut changed, unanswered) = ask_all(store, registry, &mut report).await?;
    // Also what a run that broke off kept as closed and did not end.
    let businesses = closed(store, Kind::Business).await?;
    report.business_ended = end_all(store, &businesses, EndedReason::OrganizationClosed).await?;
    let brokers = broker_offices(store, queries).await?;
    report.business_ended_broker_office = end_all(store, &brokers, EndedReason::Removed).await?;
    changed.extend(brokers.iter().map(|(id, _)| (*id, Why::BrokerOffice)));
    changed.extend(offices.iter().map(|(id, _)| (*id, Why::Closed)));
    changed.extend(businesses.iter().map(|(id, _)| (*id, Why::Closed)));
    Ok((report, changed, unanswered))
}

/// A place: its organization and its member.
type PlaceOf = (Uuid, Uuid);

/// Ends each of `places` for `reason`, one transaction a place: how many.
async fn end_all(
    store: &mut PgConnection,
    places: &[PlaceOf],
    reason: EndedReason,
) -> anyhow::Result<u64> {
    let mut ended = 0;
    for (organization_id, member_id) in places {
        let mut tx = store.begin().await?;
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
        commit(tx).await?;
    }
    Ok(ended)
}

/// The places in the organizations of `kind` that are closed.
async fn closed(store: &mut PgConnection, kind: Kind) -> sqlx::Result<Vec<PlaceOf>> {
    sqlx::query_as(
        "SELECT m.organization_id, m.member_id FROM member.membership m \
         JOIN member.organization_standing s USING (organization_id) \
         WHERE m.active AND s.kind = $1 AND s.standing = 'closed' ORDER BY m.organization_id, m.member_id",
    )
    .bind(kind)
    .fetch_all(store)
    .await
}

/// The representatives whom the roster proved and holds at their office no more.
async fn representatives_off_roster(store: &mut PgConnection) -> sqlx::Result<i64> {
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
    .fetch_one(store)
    .await
}

/// The corporations of which another business here has the confirmed 법인등록번호.
async fn corporations_in_two(store: &mut PgConnection) -> sqlx::Result<i64> {
    sqlx::query_scalar(
        "SELECT count(DISTINCT c.organization_id) FROM member.claim c \
         JOIN member.organization o ON o.corporate_registration_number = c.corporate_registration_number \
         WHERE c.state = 'joined' AND o.organization_id <> c.organization_id \
           AND substr(c.registration_number, 4, 2) BETWEEN '81' AND '88'",
    )
    .fetch_one(store)
    .await
}

/// The places a member joined on a claim the tax office confirmed whose building holds an open roster office now and whose
/// trade name, its spaces removed, holds a broker office's word (x-member.broker_office).
async fn broker_offices(store: &mut PgConnection, queries: &Queries) -> sqlx::Result<Vec<PlaceOf>> {
    let theirs = place::now("c.place_id");
    sqlx::query_as(&format!(
        "WITH office AS MATERIALIZED (SELECT DISTINCT coalesce(moved.redirect_to, r.place_id) AS place_id \
                                       FROM member.real_estate_broker_office r \
                                       LEFT JOIN member.place_redirect moved ON moved.place_id = r.place_id \
                                       WHERE r.retired_by_load_id IS NULL AND r.status_name = $1) \
         SELECT m.organization_id, m.member_id FROM member.membership m \
         WHERE m.active AND m.kind = 'business' AND m.verified_through = 'nts' AND EXISTS ( \
           SELECT FROM member.claim c JOIN office o ON o.place_id = {theirs} \
            WHERE c.member_id = m.member_id AND c.organization_id = m.organization_id \
              AND EXISTS (SELECT FROM unnest($2::text[]) word \
                           WHERE strpos(regexp_replace(c.trade_name, '\\s', '', 'g'), word) > 0)) \
         ORDER BY m.organization_id, m.member_id"
    ))
    .bind(&queries.broker_office_open)
    .bind(&queries.broker_office_words)
    .fetch_all(store)
    .await
}

/// Asks the tax office of every workplace of a business with someone in it, and keeps what it says: the businesses it
/// stopped, and the ones that go on under another number. With why it did not answer, the first time it did not.
async fn ask_all(
    store: &mut PgConnection,
    registry: &dyn BusinessStatus,
    report: &mut StandingReport,
) -> anyhow::Result<(BTreeMap<Uuid, Why>, Option<anyhow::Error>)> {
    let workplaces: Vec<(Uuid, String)> = sqlx::query_as(
        "SELECT w.organization_id, w.registration_number FROM member.workplace w \
         WHERE EXISTS (SELECT FROM member.membership m \
                        WHERE m.organization_id = w.organization_id AND m.active AND m.kind = 'business') \
         ORDER BY w.registration_number",
    )
    .fetch_all(&mut *store)
    .await?;
    let mut news = BTreeSet::new();
    let mut unanswered = None;
    for batch in workplaces.chunks(STATUS_BATCH) {
        let numbers: Vec<String> = batch.iter().map(|(_, number)| number.clone()).collect();
        let said = match registry.statuses(&numbers).await {
            Ok(said) => said,
            Err(error) => {
                unanswered.get_or_insert(error);
                continue;
            }
        };
        let mut tx = store.begin().await?;
        for (organization_id, number) in batch {
            report.workplaces_asked += 1;
            let Some(standing) = said.get(number).copied().and_then(standing_of) else {
                report.businesses_unknown += 1;
                continue;
            };
            if keep(&mut tx, number, standing).await? {
                report.businesses_changed += 1;
                news.insert(*organization_id);
            }
        }
        commit(tx).await?;
    }
    let asked: BTreeSet<Uuid> = workplaces.into_iter().map(|(id, _)| id).collect();
    report.businesses_asked = asked.len().try_into()?;
    // What its workplaces come to: whether it is suspended, or goes on under a number nobody claimed.
    let businesses: Vec<(Uuid, bool, bool)> = sqlx::query_as(
        "SELECT s.organization_id, s.standing = 'paused', \
                s.standing <> 'closed' AND EXISTS (SELECT FROM member.workplace_current w \
                     WHERE w.organization_id = s.organization_id AND w.standing = 'merged') \
                AND NOT EXISTS (SELECT FROM member.workplace_current w \
                     WHERE w.organization_id = s.organization_id AND w.standing = 'open') \
         FROM member.organization_standing s WHERE s.organization_id = ANY ($1)",
    )
    .bind(asked.into_iter().collect::<Vec<_>>())
    .fetch_all(&mut *store)
    .await?;
    let mut changed = BTreeMap::new();
    let mut tx = store.begin().await?;
    for (organization_id, paused, merged) in businesses {
        report.businesses_paused += u64::from(paused);
        report.businesses_merged += u64::from(merged);
        if paused && news.contains(&organization_id) {
            changed.insert(organization_id, Why::Paused);
        }
        if merged {
            tell_merged(&mut tx, organization_id).await?;
            changed.insert(organization_id, Why::Merged);
        }
    }
    commit(tx).await?;
    Ok((changed, unanswered))
}

/// Tells everyone in the business that its number was closed into its head office's, by which to join again: once, on
/// whichever day they are first in it.
async fn tell_merged(tx: &mut PgConnection, organization_id: Uuid) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id) \
         SELECT md5($1::uuid || ':merged:' || m.member_id)::uuid, m.member_id, 'business_number_merged', 'business', $1::uuid::text \
         FROM member.membership_current m JOIN member.acting_member a USING (member_id) \
         WHERE m.organization_id = $1::uuid \
           AND NOT EXISTS (SELECT FROM member.synthetic_member s WHERE s.member_id = m.member_id) \
         ON CONFLICT DO NOTHING",
    )
    .bind(organization_id)
    .execute(tx)
    .await
    .map(|_| ())
}

/// The standing the tax office's word means; none when it does not know the number, which says nothing of it.
const fn standing_of(said: Registered) -> Option<WorkplaceStanding> {
    match said {
        Registered::Open => Some(WorkplaceStanding::Open),
        Registered::Suspended => Some(WorkplaceStanding::Paused),
        Registered::Closed => Some(WorkplaceStanding::Closed),
        Registered::Merged => Some(WorkplaceStanding::Merged),
        Registered::NoMatch => None,
    }
}

/// Keeps what the tax office said of a workplace when it changed: whether it did.
async fn keep(
    tx: &mut PgConnection,
    registration_number: &str,
    standing: WorkplaceStanding,
) -> sqlx::Result<bool> {
    let kept = sqlx::query(
        "INSERT INTO member.workplace_standing (registration_number, standing, checked_at) \
         SELECT $1, $2, clock_timestamp() WHERE $2 IS DISTINCT FROM ( \
             SELECT standing FROM member.workplace_standing WHERE registration_number = $1 \
             ORDER BY checked_at DESC LIMIT 1)",
    )
    .bind(registration_number)
    .bind(standing)
    .execute(&mut *tx)
    .await?;
    Ok(kept.rows_affected() > 0)
}

/// How a business stands as the tax office says now of its `workplaces`, asked when a member lists for it, and kept.
///
/// None when it does not answer in time or cannot be asked: the standing kept before stands, and the member waits no
/// longer than the ask. A closed one's places are ended by the daily run.
///
/// # Errors
/// The store failed.
pub(crate) async fn ask_now(
    state: &AppState,
    organization_id: Uuid,
    workplaces: &[Workplace],
) -> anyhow::Result<Option<Standing>> {
    let Some(registry) = &state.standing else {
        return Ok(None);
    };
    let numbers: Vec<String> = workplaces
        .iter()
        .map(|one| one.registration_number.clone())
        .collect();
    let said = match registry.statuses_now(&numbers).await {
        Ok(said) => said,
        // The registry's errors name no key.
        Err(error) => {
            tracing::warn!(%organization_id, %error, "the tax office did not answer a listing's ask");
            return Ok(None);
        }
    };
    let mut tx = state.pool.begin().await?;
    for (number, said) in said {
        if let Some(standing) = standing_of(said) {
            keep(&mut tx, &number, standing).await?;
        }
    }
    let standing = sqlx::query_scalar(
        "SELECT standing FROM member.organization_standing WHERE organization_id = $1",
    )
    .bind(organization_id)
    .fetch_optional(&mut *tx)
    .await?;
    commit(tx).await?;
    Ok(standing)
}
