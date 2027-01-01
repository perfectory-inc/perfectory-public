//! What an agent does with who lists a listing themselves, once a buyer left it to the brokerage: their name and number,
//! while they agreed to that.

use axum::extract::State;
use foundation_shared_kernel::{DealRequestId, ListingId};
use serde::Deserialize;
use serde_json::json;
use service_shell::{commit_so_far, Caller, Json, Path, Staff};
use utoipa::ToSchema;

use super::{
    staff::{told, DealContact},
    store, HandledBy, Said,
};
use crate::{audit, refusal::Reason, Answer, AppState};

/// 회원이 중개를 맡긴 직거래 매물.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EntrustedListing {
    /// 매물.
    #[schema(value_type = uuid::Uuid)]
    pub listing_id: ListingId,
}

/// The request `request_id`, its member held, which left `listing_id` to the brokerage and whose agent may act on it now.
pub(crate) async fn entrusted(
    tx: &mut sqlx::PgConnection,
    request_id: DealRequestId,
    listing_id: ListingId,
) -> Answer<store::Row> {
    let row = store::one_to_write(tx, request_id)
        .await?
        .ok_or(Reason::NoSuchDeal)?;
    if !row.at_work() {
        return Err(Reason::DealEnded.into());
    }
    if row.must_agree_again().is_some() {
        return Err(Reason::ConsentRequired.into());
    }
    if row.suspended {
        return Err(Reason::MemberSuspended.into());
    }
    if store::offered(tx, listing_id)
        .await?
        .is_none_or(|card| card.handled_by != HandledBy::Direct)
    {
        return Err(Reason::NotOffered.into());
    }
    if store::answered(tx, request_id, listing_id).await? != Some(Said::Broker) {
        return Err(Reason::NotAsked.into());
    }
    if store::direct_only(tx, listing_id).await? {
        return Err(Reason::DirectOnly.into());
    }
    Ok(row)
}

/// 직거래 매물을 올린 사람의 이름과 휴대폰 번호. 회원이 중개를 맡긴 매물만 되고, 올린 사람이 번호를 넘기는 데 동의했을 때만 나온다. 볼 때마다 감사 기록이 남는다.
#[utoipa::path(
    post,
    path = "/v1/staff/deal-requests/{request_id}/seller-contact",
    operation_id = "staffSellerContact",
    params(("request_id" = Uuid, Path, description = "의뢰.")),
    request_body = EntrustedListing,
    responses(
        (status = 200, description = "연락처.", body = DealContact),
        (status = 403, description = "회원이 아직 다시 동의하지 않았다(`consent_required`)."),
        (status = 404, description = "그런 의뢰가 없다."),
        (status = 409, description = "끝났거나 쉬는 의뢰거나(`request_ended`), 정지된 회원이거나(`member_suspended`), 지금 나와 있는 직거래 매물이 아니거나(`not_offered`), 회원이 중개를 맡기지 않았거나(`not_asked`), 올린 사람이 중개법인의 연락을 받지 않거나(`direct_only`), 올린 사람이 번호를 넘기는 데 동의하지 않았다(`seller_not_consented`: 화면은 대화로 연락하기를 보인다)."),
        (status = 429, description = "오늘 볼 수 있는 300명의 연락처를 다 보았다(`too_many_sellers`). 막힌 것도 감사 기록에 남는다."),
    )
)]
pub(crate) async fn contact(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(request_id): Path<DealRequestId>,
    Json(EntrustedListing { listing_id }): Json<EntrustedListing>,
) -> Answer<Json<DealContact>> {
    let staff_id = &*caller.staff_id;
    let mut tx = state.pool.begin().await?;
    entrusted(&mut tx, request_id, listing_id).await?;
    let seller_id = store::seller(&mut tx, listing_id)
        .await?
        .ok_or(Reason::SellerNotConsented)?;
    let sealed = store::contact(&mut tx, seller_id)
        .await?
        .ok_or(Reason::SellerNotConsented)?;
    let given = store::look(&mut tx, staff_id, (request_id, listing_id), seller_id).await?;
    if !given {
        audit(
            &mut tx,
            "staff.seller_contact_refused",
            &format!("staff:{staff_id}"),
            &request_id.to_string(),
            &json!({ "listing_id": listing_id, "member_id": seller_id }),
        )
        .await?;
    }
    // It says that they were looked at; sent again it looks again, if it still may.
    commit_so_far(tx).await?;
    if !given {
        return Err(Reason::TooManySellers.into());
    }
    let contact = told(state.vault.as_ref(), seller_id, sealed).await?;
    Ok(Json(contact))
}
