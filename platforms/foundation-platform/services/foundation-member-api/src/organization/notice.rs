//! What an advertisement of a brokerage's listing must say of the office by law, read from the roster.

use axum::extract::State;
use foundation_shared_kernel::OrganizationId;
use serde::Serialize;
use service_shell::{Json, Path};
use sqlx::{FromRow, PgConnection};
use utoipa::ToSchema;

use crate::{refusal::Reason, Answer, AppState};

/// 중개사무소의 법정 표시. 중개사 명부에서 읽고, 명부가 비워 둔 칸은 null.
#[derive(Clone, Debug, Serialize, ToSchema, FromRow)]
pub struct BrokerageNotice {
    /// 상호.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 개설등록번호.
    pub registration_number: String,
    /// 대표자 이름.
    #[schema(required = true)]
    pub representative_name: Option<String>,
    /// 소재지. 도로명주소, 없으면 지번주소.
    #[schema(required = true)]
    pub address: Option<String>,
    /// 전화번호.
    #[schema(required = true)]
    pub phone: Option<String>,
}

/// The notice of the brokerage `organization_id`; none for a business, whose holder's name is no one's to read.
///
/// # Errors
/// The store cannot be read.
pub async fn notice(
    reads: &mut PgConnection,
    organization_id: OrganizationId,
) -> sqlx::Result<Option<BrokerageNotice>> {
    // The office's row now, or its last one: a load that left its district out takes no notice off a listing.
    sqlx::query_as(
        "SELECT s.name, s.registration_number, f.representative_name, \
                coalesce(f.road_address, f.jibun_address) AS address, f.phone_number AS phone \
         FROM member.organization_standing s \
         LEFT JOIN LATERAL (SELECT * FROM member.real_estate_broker_office r \
             WHERE r.sigungu_code = s.sigungu_code AND r.registration_no = s.registration_number \
             ORDER BY r.retired_by_load_id DESC NULLS FIRST, r.id LIMIT 1) f ON true \
         WHERE s.organization_id = $1 AND s.kind = 'brokerage'",
    )
    .bind(organization_id)
    .fetch_optional(reads)
    .await
}

/// 중개사무소의 법정 표시: 중개 매물의 광고에 같이 보인다.
#[utoipa::path(
    get,
    path = "/v1/organizations/{organization_id}/notice",
    operation_id = "organizationNotice",
    params(("organization_id" = Uuid, Path)),
    responses(
        (status = 200, description = "명부가 지금 말하는 그 사무소.", body = BrokerageNotice),
        (status = 404, description = "그런 중개사무소가 없다(`no_such_brokerage`). 사업자도 이것이다."),
    )
)]
pub(crate) async fn read(
    State(state): State<AppState>,
    Path(organization_id): Path<OrganizationId>,
) -> Answer<Json<BrokerageNotice>> {
    let mut reads = state.pool.acquire().await?;
    Ok(Json(
        notice(&mut reads, organization_id)
            .await?
            .ok_or(Reason::NoSuchBrokerage)?,
    ))
}
