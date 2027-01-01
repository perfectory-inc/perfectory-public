//! Whether a business hears from the brokerage that writes to it for its buyers: said in any such conversation or in the
//! business's own settings, for all of them at once.

use axum::extract::State;
use foundation_shared_kernel::{ConversationId, OrganizationId};
use serde::{Deserialize, Serialize};
use service_shell::{commit, Caller, Json, Member, MemberEvenSuspended};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{alias::business_of, store, visit, Reader};
use crate::{deal, refusal::Reason, Answer, AppState};

/// 나의 사업자가 매수자를 대신한 중개법인의 연락을 받는가.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct BrokerageContact {
    /// 중개법인의 이름. 아직 정해지지 않았으면 null.
    #[schema(required = true)]
    pub brokerage: Option<String>,
    /// 그만 받기로 했다.
    pub refused: bool,
}

/// 고칠 것.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewBrokerageContact {
    /// 그만 받는다. false 면 다시 받는다.
    pub refused: bool,
}

/// What `organization_id`, a business, said of `brokerage_id` last: `refused` when it is new, with which the requests that
/// left a listing of it to that brokerage hear of it, and what `who`, who said it, was to meet of it is called off.
async fn refuse(
    tx: &mut PgConnection,
    who: Reader<'_>,
    (organization_id, brokerage_id): (OrganizationId, OrganizationId),
    refused: bool,
) -> sqlx::Result<()> {
    // Two of one business who press at once are one after another.
    sqlx::query(
        "SELECT pg_advisory_xact_lock(hashtextextended('brokerage_refusal:' || $1::text, 0))",
    )
    .bind(organization_id)
    .execute(&mut *tx)
    .await?;
    // By the clock and not the transaction's beginning, which may be before that of who came first.
    let said = sqlx::query(
        "INSERT INTO member.brokerage_refusal (refusal_id, organization_id, brokerage_id, refused, recorded_at) \
         SELECT $1, $2, $3, $4, clock_timestamp() WHERE $4 <> EXISTS \
             (SELECT FROM member.refused_brokerage WHERE organization_id = $2 AND brokerage_id = $3)",
    )
    .bind(Uuid::now_v7())
    .bind(organization_id)
    .bind(brokerage_id)
    .bind(refused)
    .execute(&mut *tx)
    .await?;
    if refused && said.rows_affected() > 0 {
        deal::store::stopped(tx, organization_id, brokerage_id).await?;
        let to_meet: Vec<ConversationId> = sqlx::query_scalar(
            "SELECT c.conversation_id FROM member.conversation c WHERE c.for_request_id IS NOT NULL \
               AND c.holder_organization_id = $1 AND c.seeker_organization_id = $2 \
               AND EXISTS (SELECT FROM member.conversation_visit v WHERE v.conversation_id = c.conversation_id \
                   AND v.state IN ('proposed', 'agreed') AND v.starts_at > now()) ORDER BY c.conversation_id",
        )
        .bind(organization_id)
        .bind(brokerage_id)
        .fetch_all(&mut *tx)
        .await?;
        for conversation_id in to_meet {
            store::hold(tx, conversation_id).await?;
            if let Some(row) = store::one(tx, who, conversation_id).await? {
                visit::call_off(tx, who, &row, None).await?;
            }
        }
    }
    Ok(())
}

/// The same, of the two sides of `conversation_id`, one for a buyer.
pub(super) async fn refuse_of(
    tx: &mut PgConnection,
    who: Reader<'_>,
    conversation_id: ConversationId,
    refused: bool,
) -> sqlx::Result<()> {
    let sides = sqlx::query_as(
        "SELECT holder_organization_id, seeker_organization_id FROM member.conversation \
         WHERE conversation_id = $1 AND for_request_id IS NOT NULL",
    )
    .bind(conversation_id)
    .fetch_one(&mut *tx)
    .await?;
    refuse(tx, who, sides, refused).await
}

/// What `business` said of the brokerage that takes requests, with that brokerage.
async fn standing(
    reads: &mut PgConnection,
    business: Option<OrganizationId>,
) -> sqlx::Result<(Option<OrganizationId>, BrokerageContact)> {
    let now: Option<(OrganizationId, Option<String>, bool)> = sqlx::query_as(
        "SELECT b.organization_id, (SELECT g.name FROM member.organization_standing g WHERE g.organization_id = b.organization_id), \
                EXISTS (SELECT FROM member.refused_brokerage r WHERE r.organization_id = $1 AND r.brokerage_id = b.organization_id) \
         FROM member.deal_brokerage b",
    )
    .bind(business)
    .fetch_optional(reads)
    .await?;
    Ok(now.map_or(
        (
            None,
            BrokerageContact {
                brokerage: None,
                refused: false,
            },
        ),
        |(brokerage_id, brokerage, refused)| {
            (Some(brokerage_id), BrokerageContact { brokerage, refused })
        },
    ))
}

/// 나의 사업자가 매수자를 대신한 중개법인의 연락을 받는가. 막은 대화가 없어져도 여기서 다시 풀 수 있다.
#[utoipa::path(
    get,
    path = "/v1/me/brokerage-contact",
    operation_id = "myBrokerageContact",
    responses((status = 200, description = "지금 받는지. 사업자에 소속되지 않았으면 `refused` 는 false 다.", body = BrokerageContact))
)]
pub(crate) async fn mine(
    State(state): State<AppState>,
    caller: Caller<MemberEvenSuspended>,
) -> Answer<Json<BrokerageContact>> {
    let mut reads = state.pool.acquire().await?;
    let business = business_of(&mut reads, caller.member_id).await?;
    Ok(Json(standing(&mut reads, business).await?.1))
}

/// 매수자를 대신한 중개법인의 연락을 그만 받거나 다시 받는다. 대화에서 차단하고 푸는 것과 같다.
#[utoipa::path(
    put,
    path = "/v1/me/brokerage-contact",
    operation_id = "changeBrokerageContact",
    request_body = NewBrokerageContact,
    responses(
        (status = 200, description = "고친 뒤.", body = BrokerageContact),
        (status = 409, description = "아직 의뢰를 받는 중개법인이 없다(`deals_unready`)."),
        (status = 422, description = "영업 중인 사업자에 소속되지 않았다."),
    )
)]
pub(crate) async fn change(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Json(new): Json<NewBrokerageContact>,
) -> Answer<Json<BrokerageContact>> {
    let mut tx = state.pool.begin().await?;
    let business = business_of(&mut tx, caller.member_id)
        .await?
        .ok_or(Reason::ValuesInvalid)?;
    let brokerage = standing(&mut tx, Some(business))
        .await?
        .0
        .ok_or(Reason::DealsUnready)?;
    let who = Reader::Member(caller.member_id);
    refuse(&mut tx, who, (business, brokerage), new.refused).await?;
    let now = standing(&mut tx, Some(business)).await?.1;
    commit(tx).await?;
    Ok(Json(now))
}
