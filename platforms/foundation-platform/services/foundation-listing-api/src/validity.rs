//! Whether a listing is offered still: its lister says so, or the daily run asks, and one nobody answers for is shown no
//! more until they do ([`crate::visible`]).
//!
//! A listing holds the day it is asked next (`ask_on`), since when a question waits (`asked_at`) and the last day it is
//! shown without an answer (`lapses_on`). [`Contract::starts_anew`] is what of a version begins them again; an answer does
//! too, with no version: nothing the listing says changed.

use axum::extract::State as Shared;
use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::json;
use service_shell::{commit, Caller, Duty, Json, Member, Path, Violation};
use sqlx::{types::Json as Stored, Acquire, PgConnection, Postgres};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    audit::{audit_object, Actor},
    fields::{Contract, Fields},
    listing::{
        state::{Publication, Revision, Way},
        store::Listing,
        write::theirs,
    },
    members::{OrganizationKind, Seat},
    photo,
    refusal::Reason,
    Answer, AppState,
};

/// When a listing is asked and how long it is shown unanswered (`x-listing.validity`).
#[derive(Clone, Debug, Deserialize)]
pub struct Validity {
    first_ask_days: FirstAsk,
    /// From one answer to the next question.
    ask_again_days: i32,
    /// The furthest a lister may put it off.
    ask_again_at_most_days: i32,
    /// How long a question waits before the listing says it needs an answer.
    pub needs_answer_after_days: i64,
    /// How long it waits before the listing is shown no more.
    lapses_after_days: i32,
    /// The day those begin to count: unset, nothing is hidden.
    pub lapses_from: Option<NaiveDate>,
}

#[derive(Clone, Copy, Debug, Deserialize)]
struct FirstAsk {
    direct: i32,
    brokerage: i32,
}

impl Contract {
    /// In how many days `now` is asked, when what `action` made of `before` begins the asking anew: none leaves it as it is.
    ///
    /// It begins when a listing goes out, when who has it changes and when one who has it gives out what they changed,
    /// unless an office's lacks what it must say yet: that one is not answered for. A reviewer's word, another in charge
    /// and an agreement to share say nothing of whether it is offered still.
    #[must_use]
    pub fn starts_anew(
        &self,
        action: &str,
        before: Option<&Listing>,
        now: &Listing,
    ) -> Option<i32> {
        let asks = &self.validity;
        if now.state.publication != Publication::Published {
            return None;
        }
        if before.is_none_or(|before| before.state.publication != Publication::Published) {
            return Some(match now.way() {
                Way::Direct => asks.first_ask_days.direct,
                Way::Brokered => asks.first_ask_days.brokerage,
            });
        }
        match action {
            "release" => Some(0),
            "entrust" | "submit" | "publish" => Some(asks.ask_again_days),
            "edit" if now.state.revision != Revision::Draft => {
                let says_it = now.way() == Way::Direct || self.missing(&now.standing).is_empty();
                says_it.then_some(asks.ask_again_days)
            }
            _ => None,
        }
    }
}

/// The day it is, where the listings are.
async fn today(reads: &mut PgConnection) -> sqlx::Result<NaiveDate> {
    sqlx::query_scalar("SELECT listing.today()")
        .fetch_one(reads)
        .await
}

/// 네, 아직 내놓고 있어요.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct StillOffered {
    /// 다음에 물을 날. 내일부터 90일 뒤까지. 보내지 않으면 30일 뒤.
    ask_next_on: Option<NaiveDate>,
}

/// 답을 받은 뒤.
#[derive(Clone, Copy, Debug, Serialize, ToSchema)]
pub struct Answered {
    /// 다음에 물을 날.
    ask_next_on: NaiveDate,
    /// 직거래 매매 매물이면, 의뢰를 받는 중개법인의 담당자가 통화한 매수자 가운데 조건이 맞는 분이 있나. 누구인지, 몇 분인지는 말하지 않는다. 다른 매물은 null.
    #[schema(required = true)]
    buyer_matched: Option<bool>,
}

/// 사무소의 매물 여럿에 한 번에 답하기.
#[derive(Clone, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct AllStillOffered {
    /// 답할 매물들. 보내지 않으면 이 사무소의 공개된 매물 모두.
    listing_ids: Option<Vec<Uuid>>,
}

/// 여럿에 답한 뒤.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct AllAnswered {
    /// 답을 받은 매물의 수.
    answered: usize,
    /// 다음에 물을 날.
    ask_next_on: NaiveDate,
    /// 꼭 있어야 하는 항목이 빠져 답을 받지 못한 매물들.
    unfinished: Vec<Unfinished>,
}

/// 먼저 채워야 하는 매물.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Unfinished {
    /// 매물.
    listing_id: Uuid,
    /// 빠졌거나 맞지 않는 항목들.
    violations: Vec<Violation>,
}

/// Writes that `listing_id` is offered still, to be asked again on `ask_next_on`.
async fn answer(
    tx: &mut PgConnection,
    listing_id: Uuid,
    ask_next_on: NaiveDate,
    actor: Actor<'_>,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO listing.validity_answer (answer_id, listing_id, ask_next_on) VALUES ($1, $2, $3)",
    )
    .bind(Uuid::now_v7())
    .bind(listing_id)
    .bind(ask_next_on)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE listing.listing SET ask_on = $2, asked_at = NULL, lapses_on = NULL WHERE listing_id = $1")
        .bind(listing_id)
        .bind(ask_next_on)
        .execute(&mut *tx)
        .await?;
    audit_object(
        tx,
        "listing",
        "listing.still_offered",
        actor,
        &listing_id.to_string(),
        None,
        &json!({ "ask_next_on": ask_next_on }),
    )
    .await
}

/// Whether a buyer the brokerage's agent spoke with looks for `listing_id`: each thing they said fits what is known of it.
async fn wanted(reads: &mut PgConnection, listing_id: Uuid) -> sqlx::Result<bool> {
    // A value they ask for and the listing does not have is no match: the owner is told only of one that is.
    let within = |column: &str, least: &str, most: &str| {
        format!(
            "(w.conditions->>'{least}' IS NULL OR {column} >= (w.conditions->>'{least}')::float8) \
             AND (w.conditions->>'{most}' IS NULL OR {column} <= (w.conditions->>'{most}')::float8)"
        )
    };
    sqlx::query_scalar(&format!(
        "SELECT EXISTS (SELECT FROM listing.listing l CROSS JOIN member.buyer_wants w WHERE l.listing_id = $1 \
           AND (w.conditions->'regions' = '[]' OR w.conditions->'regions' ? left(l.pnu, 5)) \
           AND (w.conditions->'categories' = '[]' OR w.conditions->'categories' ? (l.filterable->>'category')) \
           AND {} AND {} AND {})",
        within("l.price_krw", "price_min_krw", "price_max_krw"),
        within("l.area_m2", "land_area_min_m2", "land_area_max_m2"),
        within(
            "l.floor_area_m2",
            "building_area_min_m2",
            "building_area_max_m2"
        ),
    ))
    .bind(listing_id)
    .fetch_one(reads)
    .await
}

/// 공개된 매물을 아직 내놓고 있다고 답한다. 답이 없어 안 보이던 매물은 바로 다시 보인다. 묻기 전에 답해도 된다. 중개 매물에 꼭 적어야 하는 것이 빠졌으면 답을 받지 않고 무엇이 빠졌는지 돌려준다(`missing`). 그것을 채워 고치면 그 고침이 답이 된다.
#[utoipa::path(
    post,
    path = "/v1/listings/{listing_id}/still-offered",
    operation_id = "listingStillOffered",
    params(("listing_id" = Uuid, Path, description = "매물.")),
    request_body = StillOffered,
    responses((status = 200, description = "답을 받았다.", body = Answered))
)]
pub(crate) async fn still(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(listing_id): Path<Uuid>,
    Json(StillOffered { ask_next_on }): Json<StillOffered>,
) -> Answer<Json<Answered>> {
    let validity = &state.contract.validity;
    let mut tx = state.pool.begin().await?;
    let today = today(&mut tx).await?;
    let in_days = |days: i32| today + Duration::days(days.into());
    let ask_next_on = ask_next_on.unwrap_or_else(|| in_days(validity.ask_again_days));
    if ask_next_on <= today || ask_next_on > in_days(validity.ask_again_at_most_days) {
        return Err(Reason::BadAskDay(validity.ask_again_at_most_days).into());
    }
    let (listing, _) = theirs(
        &mut tx,
        listing_id,
        caller.member_id.as_uuid(),
        Duty::WriteListings,
    )
    .await?;
    if listing.state.publication != Publication::Published {
        return Err(Reason::NotShown.into());
    }
    if listing.way() == Way::Brokered {
        let violations = state.contract.violations(&listing.standing);
        if !violations.is_empty() {
            return Err(Reason::BadFields(violations).into());
        }
        Reason::unless_said(state.contract.missing(&listing.standing))?;
    }
    answer(
        &mut tx,
        listing_id,
        ask_next_on,
        Actor::Member(&caller.subject),
    )
    .await?;
    let for_sale = listing.standing.get("deal_type") == Some(&json!("sale"));
    let buyer_matched = if listing.way() == Way::Direct && for_sale {
        Some(wanted(&mut tx, listing_id).await?)
    } else {
        None
    };
    commit(tx).await?;
    photo::mark_one(&state, listing_id).await;
    Ok(Json(Answered {
        ask_next_on,
        buyer_matched,
    }))
}

/// 사무소의 공개된 매물 여럿을 아직 내놓고 있다고 한 번에 답한다. 다음에 물을 날이 모두 같아진다. 꼭 있어야 하는 항목이 빠진 매물은 답을 받지 않고 무엇이 빠졌는지 돌려준다.
#[utoipa::path(
    post,
    path = "/v1/organizations/{organization_id}/still-offered",
    operation_id = "listingsStillOffered",
    params(("organization_id" = Uuid, Path, description = "부른 회원의 중개사무소.")),
    request_body = AllStillOffered,
    responses((status = 200, description = "답을 받았다.", body = AllAnswered))
)]
pub(crate) async fn all_still(
    Shared(state): Shared<AppState>,
    caller: Caller<Member>,
    Path(organization_id): Path<Uuid>,
    Json(AllStillOffered { listing_ids }): Json<AllStillOffered>,
) -> Answer<Json<AllAnswered>> {
    let mut tx = state.pool.begin().await?;
    let seat = Seat::of(
        &mut tx,
        caller.member_id.as_uuid(),
        organization_id,
        Duty::WriteListings,
    )
    .await?;
    if !seat.is_some_and(|seat| seat.kind == OrganizationKind::Brokerage) {
        return Err(Reason::NotTheirOrganization.into());
    }
    let listings: Vec<(Uuid, Stored<Fields>)> = sqlx::query_as(
        "SELECT listing_id, body FROM listing.listing WHERE organization_id = $1 AND publication = 'published' \
           AND ($2::uuid[] IS NULL OR listing_id = ANY ($2)) ORDER BY listing_id FOR UPDATE",
    )
    .bind(organization_id)
    .bind(listing_ids)
    .fetch_all(&mut *tx)
    .await?;
    let ask_next_on =
        today(&mut tx).await? + Duration::days(state.contract.validity.ask_again_days.into());
    let mut done = AllAnswered {
        answered: 0,
        ask_next_on,
        unfinished: Vec::new(),
    };
    for (listing_id, body) in listings {
        let mut violations = state.contract.violations(&body);
        violations.extend(state.contract.missing(&body));
        if violations.is_empty() {
            answer(
                &mut tx,
                listing_id,
                ask_next_on,
                Actor::Member(&caller.subject),
            )
            .await?;
            done.answered += 1;
        } else {
            done.unfinished.push(Unfinished {
                listing_id,
                violations,
            });
        }
    }
    commit(tx).await?;
    Ok(Json(done))
}

/// What a run did: the run prints it as one JSON line.
#[derive(Debug, Default, Eq, PartialEq, Serialize)]
pub struct Asked {
    /// The listings whose lister it asked.
    pub asked: u64,
    /// The listings it told are shown no more.
    pub lapsed: u64,
}

/// Asks of each listing whose day it is whether it is offered still, and tells of each that nobody answered for.
///
/// Whether one is shown is read each time, so a day without the run hides and shows as it should; the next asks and
/// tells what is due. The days are counted again from `lapses_from`: unset, all that were hidden are shown.
///
/// # Errors
/// The store refuses a read or a write.
pub async fn ask(
    store: impl Acquire<'_, Database = Postgres>,
    contract: &Contract,
) -> anyhow::Result<Asked> {
    let (after, from) = (
        contract.validity.lapses_after_days,
        contract.validity.lapses_from,
    );
    let mut tx = store.begin().await?;
    let asked = sqlx::query(
        "WITH due AS (UPDATE listing.listing SET asked_at = now() \
             WHERE publication = 'published' AND asked_at IS NULL AND ask_on <= listing.today() RETURNING listing_id) \
         INSERT INTO listing.validity_notice (listing_id, said) SELECT listing_id, 'asked' FROM due",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    sqlx::query(
        "UPDATE listing.listing l SET lapses_on = days.lapses_on FROM (SELECT listing_id, \
             CASE WHEN $1::date IS NOT NULL THEN greatest((asked_at AT TIME ZONE 'Asia/Seoul')::date, $1) + $2::int END AS lapses_on \
             FROM listing.listing WHERE asked_at IS NOT NULL) days \
         WHERE days.listing_id = l.listing_id AND l.asked_at IS NOT NULL AND l.lapses_on IS DISTINCT FROM days.lapses_on",
    )
    .bind(from)
    .bind(after)
    .execute(&mut *tx)
    .await?;
    let lapsed = sqlx::query(
        "INSERT INTO listing.validity_notice (listing_id, said) \
         SELECT l.listing_id, 'lapsed' FROM listing.listing l \
         WHERE l.publication = 'published' AND l.lapses_on < listing.today() AND NOT EXISTS (SELECT FROM listing.validity_notice told \
             WHERE told.listing_id = l.listing_id AND told.said = 'lapsed' AND told.said_at >= l.asked_at)",
    )
    .execute(&mut *tx)
    .await?
    .rows_affected();
    commit(tx).await?;
    Ok(Asked { asked, lapsed })
}
