//! How much waits for staff: the store says what does (`member.staff_waiting`), and the lists read the same.

use std::collections::BTreeSet;

use axum::extract::State;
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::{json, Value};
use service_shell::{Caller, Json, Staff};
use sqlx::FromRow;
use utoipa::ToSchema;

use crate::{enumerated, Answer, AppState, Queries};

/// 직원을 기다리는 일의 목록.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum StaffQueue {
    /// 직원이 서류를 보는 신청.
    Claim,
    /// 결정하지 않은 대화 신고.
    ConversationReport,
    /// 직원이 번호를 가려야 하거나, 기다리는 신청이나 심사 중인 매물에 붙었는데 다 읽지 못한 서류.
    Document,
    /// 맡은 사람이 없는 의뢰.
    DealRequest,
    /// 끝내지 않은 문의 메일.
    Inquiry,
}

/// The lists, and the roles `contract` opens each to: its route's.
///
/// # Errors
/// The contract names no roles for one.
pub(crate) fn queues(contract: &Value) -> anyhow::Result<Vec<(StaffQueue, Vec<String>)>> {
    [
        (StaffQueue::Claim, "office_staff"),
        (StaffQueue::ConversationReport, "suspension_staff"),
        (StaffQueue::Document, "office_staff"),
        (StaffQueue::DealRequest, "deal_staff"),
        (StaffQueue::Inquiry, "inquiry_staff"),
    ]
    .into_iter()
    .map(|(queue, staff)| Ok((queue, enumerated(contract, &format!("/x-member/{staff}"))?)))
    .collect()
}

impl Queries {
    /// The lists who holds `roles` may open.
    fn opened_by(&self, roles: &BTreeSet<String>) -> Vec<StaffQueue> {
        self.staff_queues
            .iter()
            .filter(|(_, open_to)| open_to.iter().any(|role| roles.contains(role)))
            .map(|(queue, _)| *queue)
            .collect()
    }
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

/// 직원을 기다리는 일의 수.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct StaffWaiting {
    /// 이 직원이 열 수 있는 목록들. 열 수 있는 것이 없으면 비었다.
    pub queues: Vec<WaitingQueue>,
}

/// 직원을 기다리는 회원의 일이 목록마다 몇 건이고 언제부터인지. 이 직원이 열 수 있는 목록만 답한다.
#[utoipa::path(
    get,
    path = "/v1/staff/waiting/members",
    operation_id = "staffMembersWaiting",
    responses((status = 200, description = "목록마다의 수.", body = StaffWaiting))
)]
pub(crate) async fn count(
    State(state): State<AppState>,
    caller: Caller<Staff>,
) -> Answer<Json<StaffWaiting>> {
    let mut opens = state.queries.opened_by(&caller.roles);
    let mailbox = state
        .mailbox
        .as_deref()
        .filter(|_| opens.contains(&StaffQueue::Inquiry));
    let mails = match mailbox {
        Some(mailbox) => mailbox.list().await?,
        None => {
            opens.retain(|queue| *queue != StaffQueue::Inquiry);
            Vec::new()
        }
    };
    if opens.is_empty() {
        return Ok(Json(StaffWaiting { queues: Vec::new() }));
    }
    let mails: Value = mails
        .into_iter()
        .map(|(at, id)| json!({ "id": id, "at": at }))
        .collect();
    let mut queues: Vec<WaitingQueue> =
        sqlx::query_as("SELECT queue, waiting, since FROM member.staff_waiting_counts($1)")
            .bind(mails)
            .fetch_all(&state.pool)
            .await?;
    queues.retain(|one| opens.contains(&one.queue));
    queues.sort_unstable_by_key(|one| one.queue);
    Ok(Json(StaffWaiting { queues }))
}
