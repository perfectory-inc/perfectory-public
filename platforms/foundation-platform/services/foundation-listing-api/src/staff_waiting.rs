//! How much waits for staff of the listings: the store says what does (`listing.staff_waiting`), and the lists read the
//! same.

use axum::extract::State as Shared;
use chrono::{DateTime, Utc};
use serde::Serialize;
use service_shell::{Caller, Json, Staff};
use sqlx::FromRow;
use utoipa::ToSchema;

use crate::{Answer, AppState};

/// 직원을 기다리는 매물 일의 목록.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum StaffQueue {
    /// 심사를 기다리는 매물.
    ListingReview,
    /// 결정하지 않은 매물 신고.
    ListingReport,
}

/// 목록 하나에서 기다리는 것.
#[derive(Clone, Copy, Debug, Serialize, ToSchema, FromRow)]
pub struct WaitingQueue {
    /// 목록.
    pub queue: StaffQueue,
    /// 기다리는 수. 그 목록을 끝까지 넘긴 줄의 수와 같다.
    pub waiting: i64,
    /// 가장 오래 기다린 것이 기다리기 시작한 때. 기다리는 것이 없으면 null.
    #[schema(required = true)]
    pub since: Option<DateTime<Utc>>,
}

/// 직원을 기다리는 매물 일의 수.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StaffWaiting {
    /// 이 직원이 열 수 있는 목록들. 열 수 있는 것이 없으면 비었다.
    pub queues: Vec<WaitingQueue>,
}

/// 직원을 기다리는 매물의 일이 목록마다 몇 건이고 언제부터인지. 이 직원이 열 수 있는 목록만 답한다.
#[utoipa::path(
    get,
    path = "/v1/staff/waiting/listings",
    operation_id = "staffListingsWaiting",
    responses((status = 200, description = "목록마다의 수.", body = StaffWaiting))
)]
pub async fn count(
    Shared(state): Shared<AppState>,
    caller: Caller<Staff>,
) -> Answer<Json<StaffWaiting>> {
    // Both lists are the reviewers'.
    if state.contract.reviewers.is_disjoint(&caller.roles) {
        return Ok(Json(StaffWaiting { queues: Vec::new() }));
    }
    let mut queues: Vec<WaitingQueue> =
        sqlx::query_as("SELECT queue, waiting, since FROM listing.staff_waiting_counts()")
            .fetch_all(&state.pool)
            .await?;
    queues.sort_unstable_by_key(|one| one.queue);
    Ok(Json(StaffWaiting { queues }))
}
