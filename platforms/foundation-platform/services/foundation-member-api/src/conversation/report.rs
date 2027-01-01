//! A member's report of a message the other side wrote them, and staff's look at it and decision.
//!
//! The roles that suspend a member decide one. They see the reported message, with its photos, even one taken back since
//! while it is kept, and the few around it, never the rest of the conversation; every look is on record. The other side is
//! not told, by anything here, that they were reported.

use std::collections::BTreeSet;

use axum::{extract::State, http::HeaderName};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use service_shell::{Caller, Json, Member, Page, PageQuery, Path, Query, Staff};
use sqlx::PgConnection;
use utoipa::ToSchema;
use uuid::Uuid;

use super::{
    all_told,
    photo::{self, PhotoQuery, PhotoSize},
    store, theirs, ConversationMessage, Reader, Side,
};
use crate::{audit, contract, refusal::Reason, staff::looked, Answer, AppState};

/// How many messages before a reported one, and how many after it, staff see with it.
const AROUND: i32 = 5;
/// How many reports a member may file in a day: far past what a person does by hand.
const FILED_A_DAY: i64 = 200;
/// The most characters of what a report says beside its reason, as of a listing's.
pub(super) const MOST_OF_MEMO: usize = 1000;
/// The vault's column of it.
const MEMO: &str = "conversation_report_memo";

/// 신고하는 까닭.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum ConversationReportReason {
    /// 사기 의심.
    Fraud,
    /// 욕설.
    Abuse,
    /// 광고.
    Advertising,
    /// 다른 사람의 개인정보.
    PersonalData,
    /// 다른 문제.
    Other,
}

/// 직원의 결정.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum ConversationReportVerdict {
    /// 조치함. 회원의 정지는 정지하는 길로 따로 한다.
    Acted,
    /// 문제없음.
    NoProblem,
}

/// 신고에 적는 것.
// No `Debug`: a person's words.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewConversationReport {
    /// 까닭.
    reason: ConversationReportReason,
    /// 덧붙이는 말. 직원만 본다.
    #[schema(max_length = 1000)]
    memo: Option<String>,
}

/// 받은 신고.
#[derive(Clone, Copy, Debug, Serialize, ToSchema)]
pub(crate) struct FiledConversationReport {
    /// 신고.
    report_id: Uuid,
}

/// 결정하는 직원이 보내는 것.
#[derive(Clone, Copy, Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub(crate) struct NewConversationReportDecision {
    /// 결정.
    decision: ConversationReportVerdict,
}

/// 내려진 결정.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct ConversationReportDecision {
    /// 결정.
    pub decision: ConversationReportVerdict,
    /// 결정한 직원.
    pub decided_by: String,
    /// 결정한 때.
    pub decided_at: DateTime<Utc>,
}

/// 대화의 글 하나를 신고한 것. 글은 싣지 않는다.
#[derive(Clone, Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct ConversationReport {
    /// 신고.
    pub report_id: Uuid,
    /// 신고된 글의 순번.
    pub number: i32,
    /// 까닭.
    pub reason: ConversationReportReason,
    /// 신고한 회원.
    pub reporter_member_id: Uuid,
    /// 신고된 글을 쓴 회원. 담당자가 썼으면 null.
    #[schema(required = true)]
    pub writer_member_id: Option<Uuid>,
    /// 신고된 글을 쓴 담당자. 회원이 썼으면 null.
    #[schema(required = true)]
    pub writer_staff_id: Option<String>,
    /// 신고된 글을 쓴 사람이 지금까지 받은 신고의 수. 이것도 센다.
    pub reports_of_writer: i64,
    /// 신고한 때.
    pub reported_at: DateTime<Utc>,
    /// 결정. 아직 없으면 null.
    #[schema(required = true, value_type = Option<ConversationReportDecision>)]
    #[sqlx(json(nullable))]
    pub decision: Option<ConversationReportDecision>,
}

/// 신고 하나와, 신고된 글과 그 앞뒤의 글.
// No `Debug`: persons' words.
#[derive(Serialize, ToSchema)]
pub(crate) struct ConversationReportCase {
    /// 신고.
    report: ConversationReport,
    /// 신고한 사람이 덧붙인 말. 적지 않았거나 그 사람이 탈퇴해 지워졌으면 null.
    #[schema(required = true)]
    memo: Option<String>,
    /// 신고된 글과 앞뒤 다섯까지, 순번 차례로. `mine` 은 신고한 쪽이, `by_me` 는 신고한 사람이 썼다는 뜻이다. 신고된 글은 보낸 사람이 지웠어도(`unsent`) 30일 동안, 결정하기 전이면 결정할 때까지 나온다. 이미 없어졌으면 그 순번이 없다.
    messages: Vec<ConversationMessage>,
}

/// The columns of a [`ConversationReport`]. A message has one writer, a member or staff: the other count is 0, and each
/// is read from an index of its own.
const REPORT: &str = "SELECT r.report_id, r.number, r.reason, r.reporter_member_id, r.writer_member_id, r.writer_staff_id, \
         (SELECT count(*) FROM member.conversation_report o WHERE o.writer_member_id = r.writer_member_id) \
             + (SELECT count(*) FROM member.conversation_report o WHERE o.writer_staff_id = r.writer_staff_id) \
             AS reports_of_writer, r.reported_at, \
         CASE WHEN d.report_id IS NOT NULL THEN jsonb_build_object('decision', d.decision, 'decided_by', d.decided_by, \
             'decided_at', d.decided_at) END AS decision \
     FROM member.conversation_report r LEFT JOIN member.conversation_report_decision d USING (report_id)";

/// The report `report_id`.
async fn one(reads: &mut PgConnection, report_id: Uuid) -> Answer<ConversationReport> {
    Ok(sqlx::query_as(&format!("{REPORT} WHERE r.report_id = $1"))
        .bind(report_id)
        .fetch_optional(reads)
        .await?
        .ok_or(Reason::NoSuchReport)?)
}

/// 상대가 쓴 글을 사진까지 함께 신고한다. 지운 글도 된다. 직원이 그 글과 앞뒤 글을 보고, 상대에게는 알리지 않는다. 이미 신고한 글이면 처음 신고가 온다.
#[utoipa::path(
    post,
    path = "/v1/me/conversations/{conversation_id}/messages/{number}/report",
    operation_id = "reportMessage",
    params(
        ("conversation_id" = Uuid, Path, description = "대화."),
        ("number" = i32, Path, description = "글의 순번."),
    ),
    request_body = NewConversationReport,
    responses(
        (status = 200, description = "받았다.", body = FiledConversationReport),
        (status = 404, description = "나의 대화가 아니거나(`no_such_conversation`), 그런 글이 없다(`no_such_message`)."),
        (status = 422, description = "우리 쪽이 쓴 글이거나(`own_message`), 덧붙이는 말이 1000자를 넘는다."),
        (status = 429, description = "하루에 신고할 수 있는 200건을 넘었다(`too_many_reports`)."),
    )
)]
pub(crate) async fn file(
    State(state): State<AppState>,
    caller: Caller<Member>,
    Path((conversation_id, number)): Path<(Uuid, i32)>,
    Json(NewConversationReport { reason, memo }): Json<NewConversationReport>,
) -> Answer<Json<FiledConversationReport>> {
    let member_id = caller.member_id;
    let report_id = Uuid::now_v7();
    let memo = match memo.as_deref().map(str::trim) {
        None | Some("") => None,
        Some(memo) if memo.chars().count() > MOST_OF_MEMO => {
            return Err(Reason::ValuesInvalid.into())
        }
        Some(memo) => Some(state.vault.seal(member_id, MEMO, report_id, memo).await?),
    };
    let mut tx = state.pool.begin().await?;
    let row = theirs(&mut tx, Reader::Member(member_id), conversation_id).await?;
    let (message_id, side): (Uuid, Side) = sqlx::query_as(
        "SELECT message_id, side FROM member.conversation_message \
         WHERE conversation_id = $1 AND number = $2 AND visit_step IS NULL",
    )
    .bind(conversation_id)
    .bind(number)
    .fetch_optional(&mut *tx)
    .await?
    .ok_or(Reason::NoSuchMessage)?;
    if side == row.side {
        return Err(Reason::OwnMessage.into());
    }
    let filed = sqlx::query(
        "INSERT INTO member.conversation_report \
             (report_id, conversation_id, message_id, number, reason, reporter_member_id, side, writer_member_id, writer_staff_id) \
         SELECT $1, m.conversation_id, m.message_id, m.number, $3, $4, $5, m.member_id, m.staff_id \
         FROM member.conversation_message m WHERE m.message_id = $2 AND (SELECT count(*) FROM member.conversation_report \
             WHERE reporter_member_id = $4 AND reported_at > now() - interval '1 day') < $6 \
         ON CONFLICT ON CONSTRAINT reported_once DO NOTHING",
    )
    .bind(report_id)
    .bind(message_id)
    .bind(reason)
    .bind(member_id)
    .bind(row.side)
    .bind(FILED_A_DAY)
    .execute(&mut *tx)
    .await?;
    if let Some(memo) = memo.filter(|_| filed.rows_affected() > 0) {
        sqlx::query("INSERT INTO member.conversation_report_memo (report_id, member_id, memo) VALUES ($1, $2, $3)")
            .bind(report_id)
            .bind(member_id)
            .bind(memo)
            .execute(&mut *tx)
            .await?;
    }
    let report_id: Option<Uuid> = sqlx::query_scalar(
        "SELECT report_id FROM member.conversation_report WHERE message_id = $1 AND reporter_member_id = $2",
    )
    .bind(message_id)
    .bind(member_id)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let report_id = report_id.ok_or(Reason::TooManyReports)?;
    Ok(Json(FiledConversationReport { report_id }))
}

/// 결정을 기다리는 대화 신고. 오래된 것부터.
#[utoipa::path(
    get,
    path = "/v1/staff/conversation-reports",
    operation_id = "staffConversationReports",
    params(PageQuery),
    responses((status = 200, description = "한 쪽.", body = Page<ConversationReport>))
)]
pub(crate) async fn waiting(
    State(state): State<AppState>,
    _: Caller<Staff>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<ConversationReport>>> {
    let rows: Vec<ConversationReport> = sqlx::query_as(&format!(
        "{REPORT} WHERE r.report_id IN (SELECT w.item::uuid FROM member.staff_waiting w \
             WHERE w.queue = 'conversation_report') AND ($1::uuid IS NULL OR (r.reported_at, r.report_id) > \
             (SELECT a.reported_at, a.report_id FROM member.conversation_report a WHERE a.report_id = $1)) \
         ORDER BY r.reported_at, r.report_id LIMIT $2"
    ))
    .bind(page.after()?)
    .bind(page.read())
    .fetch_all(&state.pool)
    .await?;
    Ok(Json(page.page(rows, |report| report.report_id)))
}

/// 대화 신고 하나. 신고된 글과 그 앞뒤만 보이고, 볼 때마다 감사 기록이 남는다.
#[utoipa::path(
    get,
    path = "/v1/staff/conversation-reports/{report_id}",
    operation_id = "staffConversationReport",
    params(("report_id" = Uuid, Path, description = "신고.")),
    responses(
        (status = 200, description = "신고와 글.", body = ConversationReportCase),
        (status = 404, description = "그런 신고가 없다(`no_such_report`)."),
    )
)]
pub(crate) async fn case(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(report_id): Path<Uuid>,
) -> Answer<Json<ConversationReportCase>> {
    let mut reads = state.pool.acquire().await?;
    let report = one(&mut reads, report_id).await?;
    let (side, rows) = store::reported(&mut reads, report_id, AROUND).await?;
    let sealed: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT memo FROM member.conversation_report_memo WHERE report_id = $1")
            .bind(report_id)
            .fetch_optional(&mut *reads)
            .await?;
    // Opening asks S3 and KMS: no connection waits with it.
    drop(reads);
    // A staff id is no uuid.
    let writers = rows.iter().filter_map(|row| row.writer.parse().ok());
    let members: BTreeSet<Uuid> = writers.chain([report.reporter_member_id]).collect();
    let messages = all_told(
        state.vault.as_ref(),
        (side, Reader::Member(report.reporter_member_id)),
        rows,
    )
    .await?;
    let memo = match sealed {
        Some(sealed) => {
            let reporter = report.reporter_member_id;
            Some(state.vault.open(reporter, MEMO, report_id, &sealed).await?)
        }
        None => None,
    };
    let seen = json!({
        "reporter_member_id": report.reporter_member_id,
        "member_id": report.writer_member_id,
        "member_ids": members,
    });
    look(&state, &caller, report_id, &seen).await?;
    Ok(Json(ConversationReportCase {
        report,
        memo,
        messages,
    }))
}

/// Puts `staff`'s look at what `report_id` shows on record.
async fn look(
    state: &AppState,
    staff: &Caller<Staff>,
    report_id: Uuid,
    seen: &serde_json::Value,
) -> anyhow::Result<()> {
    looked(
        &state.pool,
        &staff.staff_id,
        "staff.conversation_report_read",
        &report_id.to_string(),
        seen,
    )
    .await
}

/// 신고된 글과 그 앞뒤의 글에 붙은 사진 한 장. 큰 것을 볼 때마다 감사 기록이 남는다(작은 것은 신고를 본 기록에 든다).
#[utoipa::path(
    get,
    path = "/v1/staff/conversation-reports/{report_id}/photos/{photo_id}",
    operation_id = "staffConversationReportPhoto",
    params(
        ("report_id" = Uuid, Path, description = "신고."),
        ("photo_id" = Uuid, Path, description = "사진."),
        PhotoQuery,
    ),
    responses(
        (status = 200, description = "그림.", body = inline(contract::Photo), content_type = "image/jpeg"),
        (status = 404, description = "그 신고에서 보이는 사진이 아니다(`no_such_photo`)."),
    )
)]
pub(crate) async fn picture(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path((report_id, photo_id)): Path<(Uuid, Uuid)>,
    Query(PhotoQuery { size }): Query<PhotoQuery>,
) -> Answer<([(HeaderName, &'static str); 1], Vec<u8>)> {
    let owner: Option<Uuid> = sqlx::query_scalar(
        "SELECT coalesce(p.member_id, c.seeker_member_id) FROM member.conversation_report r \
         JOIN member.conversation c USING (conversation_id) JOIN member.conversation_message m USING (conversation_id) \
         JOIN member.conversation_photo p ON p.message_id = m.message_id \
         WHERE r.report_id = $1 AND p.photo_id = $2 AND abs(m.number - r.number) <= $3 \
           AND (m.unsent_at IS NULL OR m.message_id = r.message_id)",
    )
    .bind(report_id)
    .bind(photo_id)
    .bind(AROUND)
    .fetch_optional(&state.pool)
    .await?;
    let picture = photo::file(&state, owner, photo_id, size).await?;
    if size == PhotoSize::Large {
        let seen = json!({ "member_id": owner, "photo_id": photo_id });
        look(&state, &caller, report_id, &seen).await?;
    }
    Ok(picture)
}

/// 대화 신고에 결정을 적는다. 신고된 글을 쓴 직원은 결정하지 못한다. 한 번만 되고, 신고한 사람에게도 상대에게도 알리지 않는다.
#[utoipa::path(
    post,
    path = "/v1/staff/conversation-reports/{report_id}/decision",
    operation_id = "staffDecideConversationReport",
    params(("report_id" = Uuid, Path, description = "신고.")),
    request_body = NewConversationReportDecision,
    responses(
        (status = 200, description = "결정된 신고.", body = ConversationReport),
        (status = 404, description = "그런 신고가 없다(`no_such_report`)."),
        (status = 409, description = "이미 결정했거나(`report_decided`), 신고된 글을 자기가 썼다(`report_of_own_message`). 자기 글의 신고는 열린 채로 남고 다른 직원이 결정한다."),
    )
)]
pub(crate) async fn decide(
    State(state): State<AppState>,
    caller: Caller<Staff>,
    Path(report_id): Path<Uuid>,
    Json(NewConversationReportDecision { decision }): Json<NewConversationReportDecision>,
) -> Answer<Json<ConversationReport>> {
    let mut tx = state.pool.begin().await?;
    let report = one(&mut tx, report_id).await?;
    if report.writer_staff_id.as_ref() == Some(&caller.staff_id) {
        return Err(Reason::ReportOfOwnMessage.into());
    }
    let decided = sqlx::query(
        "INSERT INTO member.conversation_report_decision (report_id, decision, decided_by) VALUES ($1, $2, $3) \
         ON CONFLICT DO NOTHING",
    )
    .bind(report_id)
    .bind(decision)
    .bind(&caller.staff_id)
    .execute(&mut *tx)
    .await?;
    if decided.rows_affected() == 0 {
        return Err(Reason::ReportDecided.into());
    }
    audit(
        &mut tx,
        "staff.conversation_report_decide",
        &format!("staff:{}", caller.staff_id),
        &report_id.to_string(),
        &json!({ "decision": decision }),
    )
    .await?;
    let report = one(&mut tx, report_id).await?;
    tx.commit().await?;
    Ok(Json(report))
}
