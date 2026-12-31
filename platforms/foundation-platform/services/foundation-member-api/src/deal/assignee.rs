//! The routes of the administrator who lets an agent go: how many open requests each has, and theirs given back to no one.

use axum::extract::State;
use serde::Serialize;
use service_shell::{Caller, Json, Path, Staff};
use utoipa::ToSchema;

use super::store;
use crate::{Answer, AppState};

/// 직원 한 사람이 맡은 의뢰의 수.
#[derive(Serialize, ToSchema, sqlx::FromRow)]
pub struct DealAssignee {
    /// 직원의 id.
    pub staff_id: String,
    /// 맡은 의뢰 가운데 끝나지 않은 것의 수. 쉬는 의뢰도 센다.
    pub open: i64,
}

/// 돌려놓은 결과.
#[derive(Serialize, ToSchema)]
pub struct DealsReleased {
    /// 맡은 사람을 비운 의뢰의 수. 이미 비어 있었으면 0.
    pub released: u64,
}

/// 끝나지 않은 의뢰를 맡은 직원마다 그 수. 맡은 것이 없는 직원은 없다.
#[utoipa::path(
    get,
    path = "/v1/staff/deal-requests/assignees",
    operation_id = "staffDealAssignees",
    responses((status = 200, description = "직원 id 의 차례.", body = [DealAssignee]))
)]
pub(crate) async fn list(
    State(state): State<AppState>,
    _: Caller<Staff>,
) -> Answer<Json<Vec<DealAssignee>>> {
    Ok(Json(store::assignees(&state.pool).await?))
}

/// 직원이 맡은 끝나지 않은 의뢰를 모두 맡은 사람 없음으로 돌려놓는다. 의뢰의 상태는 그대로고, 다른 담당자가 이어서 맡는다. 돌려놓은 관리자가 의뢰의 단계와 감사 기록에 남는다. 담당 권한을 빼거나 직원을 내보낸 뒤에 부르고, 다시 불러도 된다.
#[utoipa::path(
    post,
    path = "/v1/staff/deal-assignees/{staff_id}/release",
    operation_id = "releaseDealAssignee",
    params(("staff_id" = String, Path, description = "직원의 id.")),
    responses((status = 200, description = "돌려놓은 의뢰의 수.", body = DealsReleased))
)]
pub(crate) async fn release(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(staff_id): Path<String>,
) -> Answer<Json<DealsReleased>> {
    let released = store::release(&state.pool, &staff_id, &caller.staff_id).await?;
    Ok(Json(DealsReleased { released }))
}
