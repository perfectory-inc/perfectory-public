//! What a reviewer has before them: a listing's case, which is its newest version, what is known of its lister, the
//! reports of it and what may be decided, all read by [`read`]. The screen shows it and a decision is checked with it,
//! by the same functions; a decision names the case it was made on by its fingerprint, so none is made on facts that
//! changed meanwhile.

use std::collections::BTreeSet;

use axum::{
    extract::State as Shared,
    http::header::CACHE_CONTROL,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, TimeDelta, Utc};
use foundation_shared_kernel::Sha256Hex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use service_shell::{Caller, Json, Page, PageQuery, Path, Problem, Query, Refused as _, Staff};
use sqlx::{types::Json as Stored, PgConnection, QueryBuilder};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{
    audit::{audit_object, looked, Actor},
    fields::{Contract, Fields},
    listing::{
        rules::{self, By, Facts},
        state::{Ending, Publication, Revision, Step, Way},
        store::{self, commit_in, Listing, Write},
        view::{self, ListingView, ToMend},
        write::OWNER_CHECKED,
    },
    members::{self, OwnershipPapers},
    openapi,
    ownership::{self, Owner},
    photo,
    place::values::{self, LeftOut},
    refusal::Reason,
    report::rules::{Effect, OTHER},
    restore::{self, Before, RemovalRecord, Restored, TakenBack},
    Answer, AppState,
};

/// The longest reason or note: what the review screens let one type.
const MOST_CHARS: usize = 2000;

/// 심사를 기다리는 매물 하나. 목록이 보이는 것만 있고, 나머지는 `staffListingCase` 가 답한다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct WaitingListing {
    /// 매물을 부르는 칸.
    #[schema(value_type = openapi::ListingHead)]
    pub listing: Value,
    /// 맨 앞 필지의 주소, 법정동 이름과 지번. 아직 읽지 않았으면 null.
    #[schema(required = true)]
    pub address: Option<String>,
    /// 맨 앞 필지의 번호.
    pub pnu: String,
    /// 필지의 수.
    pub parcels: i32,
}

/// A row of the waiting list, its body cut to [`openapi::HEAD`].
#[derive(sqlx::FromRow)]
struct WaitingRow {
    listing_id: Uuid,
    updated_at: DateTime<Utc>,
    head: Stored<Fields>,
    address: Option<String>,
    pnu: String,
    parcels: i32,
}

/// 심사를 기다리는 매물. 오래 기다린 것부터.
#[utoipa::path(
    get,
    path = "/v1/staff/listings",
    operation_id = "staffListings",
    params(PageQuery),
    responses((status = 200, description = "한 쪽.", body = Page<WaitingListing>))
)]
pub async fn waiting_listings(
    Shared(state): Shared<AppState>,
    caller: Caller<Staff>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<WaitingListing>>> {
    // An address is of the land the row was read for: a version that moves the listing has none yet.
    let mut sql = QueryBuilder::new(
        "SELECT l.listing_id, l.updated_at, \
           (SELECT jsonb_object_agg(said.key, said.value) FROM jsonb_each(v.body) said WHERE said.key = ANY(",
    );
    sql.push_bind(openapi::HEAD).push(
        ")) AS head, CASE WHEN v.body #>> '{parcels,0,place_id}' IS NOT DISTINCT FROM l.place_id THEN l.address END \
           AS address, coalesce(v.body #>> '{parcels,0,pnu}', '') AS pnu, coalesce(jsonb_array_length(v.body->'parcels'), 0) AS parcels \
         FROM listing.listing l JOIN listing.listing_version v USING (listing_id, version) \
         JOIN (SELECT w.item::uuid AS listing_id, w.since FROM listing.staff_waiting w WHERE w.queue = 'listing_review') waits \
             ON waits.listing_id = l.listing_id",
    );
    if let Some(after) = page.after()? {
        // Of the row the page before ended at, which may have been decided on since.
        sql.push(" WHERE (waits.since, l.listing_id) > (SELECT s.since, s.listing_id FROM listing.sent_to_review s WHERE s.listing_id = ")
            .push_bind(after)
            .push(")");
    }
    sql.push(" ORDER BY waits.since, l.listing_id LIMIT ")
        .push_bind(page.read());
    let rows: Vec<WaitingRow> = sql.build_query_as().fetch_all(&state.pool).await?;
    let Page {
        items,
        next_page_token,
    } = page.page(rows, |row| row.listing_id);
    let ids: Vec<Uuid> = items.iter().map(|row| row.listing_id).collect();
    looked(&state.pool, &caller.staff_id, "listing.review_read", &ids).await?;
    let items = items
        .into_iter()
        .map(|row| {
            let mut head = row.head.0;
            head.insert("listing_id".to_owned(), json!(row.listing_id));
            head.insert("updated_at".to_owned(), json!(row.updated_at));
            WaitingListing {
                listing: Value::Object(head),
                address: row.address,
                pnu: row.pnu,
                parcels: row.parcels,
            }
        })
        .collect();
    Ok(Json(Page {
        items,
        next_page_token,
    }))
}

/// 매물의 신고 하나.
#[allow(clippy::struct_field_names)] // The answer's names, as the screens read them.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Report {
    /// 신고.
    pub report_id: Uuid,
    /// 신고받은 매물.
    pub listing_id: Uuid,
    /// 신고한 사람이 본 판.
    pub listing_version: i32,
    /// 신고한 회원.
    pub reporter_member_id: Uuid,
    /// 그때 매물을 담당하던 회원.
    #[schema(required = true)]
    pub owner_member_id: Option<Uuid>,
    /// 그때 매물을 올린 사무소나 사업자.
    #[schema(required = true)]
    pub organization_id: Option<Uuid>,
    /// 까닭.
    #[schema(value_type = openapi::ReportReason)]
    pub reason: String,
    /// 덧붙인 말.
    #[schema(required = true)]
    pub memo: Option<String>,
    /// 신고한 때.
    pub reported_at: DateTime<Utc>,
    /// 이 매물이 받은 신고의 수. 이것도 센다.
    pub reports_of_listing: i64,
    /// 결정. 기다리는 중이면 null.
    #[schema(required = true)]
    pub decision: Option<Decided>,
}

/// 신고에 내린 결정.
#[allow(clippy::struct_field_names)] // The answer's names, as the screens read them.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Decided {
    /// 결정.
    #[schema(value_type = openapi::ReportDecision)]
    pub decision: String,
    /// 직원끼리의 메모.
    #[schema(required = true)]
    pub note: Option<String>,
    /// 올리기를 막은 끝 날. 막았을 때만.
    #[schema(required = true)]
    pub restrict_until: Option<DateTime<Utc>>,
    /// 올리기를 막으며 직원이 고른, 회원에게 보이는 까닭의 코드. 막지 않았거나 직원이 고르기 전의 결정이면 null.
    #[schema(required = true, value_type = Option<Vec<openapi::ReportReason>>)]
    pub reasons: Option<Vec<String>>,
    /// 올리기를 막으며 직원이 회원에게 적은 이유, 적은 그대로. 적지 않았으면 null.
    #[schema(required = true)]
    pub told: Option<String>,
    /// 결정한 직원의 로그인 번호.
    pub decided_by: String,
    /// 결정한 때.
    pub decided_at: DateTime<Utc>,
    /// 직원이 이 결정을 거둔 일. 거두지 않았으면 null. 거두면 내린 매물은 돌아오고 올리기 제한은 풀린다.
    #[schema(required = true)]
    pub undone: Option<TakenBack>,
}

impl Decided {
    /// Whether it keeps its lister from listing now.
    fn restricts(&self) -> bool {
        self.undone.is_none() && self.restrict_until.is_some_and(|until| until > Utc::now())
    }
}

#[derive(sqlx::FromRow)]
struct ReportRow {
    report_id: Uuid,
    listing_id: Uuid,
    listing_version: i32,
    reporter_member_id: Uuid,
    owner_member_id: Option<Uuid>,
    organization_id: Option<Uuid>,
    reason: String,
    memo: Option<String>,
    reported_at: DateTime<Utc>,
    reports_of_listing: i64,
    decision: Option<String>,
    note: Option<String>,
    restrict_until: Option<DateTime<Utc>>,
    reasons: Option<Vec<String>>,
    told: Option<String>,
    decided_by: Option<String>,
    decided_at: Option<DateTime<Utc>>,
    undone_reason: Option<String>,
    undone_by: Option<String>,
    undone_at: Option<DateTime<Utc>>,
}

impl From<ReportRow> for Report {
    fn from(row: ReportRow) -> Self {
        let undone = row.undone_reason.zip(row.undone_by).zip(row.undone_at).map(
            |((reason, undone_by), undone_at)| TakenBack {
                reason,
                undone_by,
                undone_at,
            },
        );
        Self {
            report_id: row.report_id,
            listing_id: row.listing_id,
            listing_version: row.listing_version,
            reporter_member_id: row.reporter_member_id,
            owner_member_id: row.owner_member_id,
            organization_id: row.organization_id,
            reason: row.reason,
            memo: row.memo,
            reported_at: row.reported_at,
            reports_of_listing: row.reports_of_listing,
            decision: row.decision.zip(row.decided_by).zip(row.decided_at).map(
                |((decision, decided_by), decided_at)| Decided {
                    decision,
                    note: row.note,
                    restrict_until: row.restrict_until,
                    reasons: row.reasons,
                    told: row.told,
                    decided_by,
                    decided_at,
                    undone,
                },
            ),
        }
    }
}

/// The columns of a [`ReportRow`].
const REPORT: &str = "SELECT r.report_id, r.listing_id, r.listing_version, r.reporter_member_id, r.owner_member_id, \
     r.organization_id, r.reason, r.memo, r.reported_at, \
     (SELECT count(*) FROM listing.listing_report o WHERE o.listing_id = r.listing_id) AS reports_of_listing, \
     d.decision, d.note, d.restrict_until, d.reasons, d.told, d.decided_by, d.decided_at, \
     u.reason AS undone_reason, u.undone_by, u.undone_at \
     FROM listing.listing_report r LEFT JOIN listing.listing_report_decision d USING (report_id) \
     LEFT JOIN listing.listing_report_undone u USING (report_id) ";

/// 결정을 기다리는 신고. 오래된 것부터.
#[utoipa::path(
    get,
    path = "/v1/staff/reports",
    operation_id = "staffReports",
    params(PageQuery),
    responses((status = 200, description = "한 쪽.", body = Page<Report>))
)]
pub async fn waiting_reports(
    Shared(state): Shared<AppState>,
    caller: Caller<Staff>,
    Query(page): Query<PageQuery>,
) -> Answer<Json<Page<Report>>> {
    let mut sql = QueryBuilder::new(REPORT);
    sql.push(
        "WHERE r.report_id IN (SELECT w.item::uuid FROM listing.staff_waiting w WHERE w.queue = 'listing_report')",
    );
    if let Some(after) = page.after()? {
        sql.push(" AND (r.reported_at, r.report_id) > (SELECT a.reported_at, a.report_id FROM listing.listing_report a WHERE a.report_id = ")
            .push_bind(after)
            .push(")");
    }
    sql.push(" ORDER BY r.reported_at, r.report_id LIMIT ")
        .push_bind(page.read());
    let rows: Vec<ReportRow> = sql.build_query_as().fetch_all(&state.pool).await?;
    let page = page.page(
        rows.into_iter().map(Report::from).collect(),
        |row: &Report| row.report_id,
    );
    let ids: Vec<Uuid> = page.items.iter().map(|row| row.report_id).collect();
    looked(
        &state.pool,
        &caller.staff_id,
        "listing_report.review_read",
        &ids,
    )
    .await?;
    Ok(Json(page))
}

/// 매물 하나를 두고 직원이 보는 것과 할 수 있는 일.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ListingCase {
    /// 매물의 가장 새 판. 보관이 끝나 지워졌고 신고만 남았으면 null.
    #[schema(required = true)]
    pub listing: Option<ListingView>,
    /// 건물이 함께 서 있는 필지 가운데 내놓지 않는 것(`listing.excluded_place_ids`). 없으면 비어 있다.
    pub left_out: Vec<LeftOut>,
    /// 올린 쪽에 대해 아는 것.
    pub facts: CaseFacts,
    /// 이 매물의 신고. 오래된 것부터.
    pub reports: Vec<Report>,
    /// 직원이 이 매물을 내린 일과 되돌린 일. 오래된 것부터. 신고가 보관을 마쳐 지워져도 남는다.
    pub removals: Vec<RemovalRecord>,
    /// 결정할 수 있는 일과, 지금 못 하면 그 까닭.
    pub actions: Vec<CaseAction>,
    /// 지금 보고 있는 것의 지문. 결정할 때 그대로 돌려보낸다. 그 사이 바뀌었으면 결정이 거절된다.
    pub fingerprint: String,
}

/// 올린 쪽에 대해 아는 것.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CaseFacts {
    /// 사무소나 사업자가 영업 중이고, 거기 매물을 담당할 수 있는 회원이 있다.
    pub organization_open: bool,
    /// 담당 회원의 이용이 정지되어 있다.
    pub lister_suspended: bool,
    /// 신고 결정으로 올리기가 막힌 끝 날.
    #[schema(required = true)]
    pub restricted_until: Option<DateTime<Utc>>,
    /// 이 올린 쪽이 지금까지 받은 올리기 제한. 직원이 거둔 것은 빠진다.
    pub restrictions: Vec<Restriction>,
    /// 이번 심사에서 열어 본 서류. 심사 중인 직거래 매물에만 있다.
    #[schema(required = true)]
    pub papers: Option<OwnershipPapers>,
}

/// 신고 결정으로 올리기를 막은 일.
#[derive(Clone, Debug, Serialize, ToSchema, sqlx::FromRow)]
pub struct Restriction {
    /// 그 신고.
    pub report_id: Uuid,
    /// 막은 끝 날.
    pub until: DateTime<Utc>,
}

/// 결정할 수 있는 일 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct CaseAction {
    /// 일.
    pub action: ActionName,
    /// 지금 못 하는 까닭. 할 수 있으면 null.
    #[schema(required = true)]
    pub refused: Option<ActionRefusal>,
}

/// 일의 이름. 결정의 `action` 과 같다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActionName {
    /// 심사를 통과시켜 공개한다.
    Approve,
    /// 까닭을 적어 돌려보낸다.
    Reject,
    /// 공개된 매물을 내린다.
    Close,
    /// 기다리는 신고에 결정한다.
    DecideReport,
    /// 직원이 내린 매물을 내리기 앞의 모습으로 돌려놓는다. 이 매물의 신고로 건 올리기 제한도 풀린다.
    Restore,
    /// 신고로 건 올리기 제한만 푼다.
    LiftRestriction,
}

/// 일을 지금 못 하는 까닭.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ActionRefusal {
    /// 가르는 말.
    #[schema(value_type = String)]
    pub code: &'static str,
    /// 사람에게 보이는 말.
    pub detail: String,
}

impl From<Reason> for ActionRefusal {
    fn from(reason: Reason) -> Self {
        Self {
            code: reason.code(),
            detail: reason.detail().into_owned(),
        }
    }
}

/// What a case holds beside the papers, which the reviewer changes by opening them.
struct Case {
    listing: Option<Listing>,
    /// What staff took down and may bring back.
    before: Option<Before>,
    facts: Facts,
    restrictions: Vec<Restriction>,
    reports: Vec<Report>,
}

/// The case of `listing_id`, or none when neither the listing nor a report of it is left.
async fn read(
    reads: &mut PgConnection,
    listing_id: Uuid,
    listing: Option<Listing>,
) -> Answer<Option<Case>> {
    let mut sql = QueryBuilder::new(REPORT);
    sql.push("WHERE r.listing_id = ")
        .push_bind(listing_id)
        .push(" ORDER BY r.reported_at, r.report_id");
    let rows: Vec<ReportRow> = sql.build_query_as().fetch_all(&mut *reads).await?;
    let reports: Vec<Report> = rows.into_iter().map(Report::from).collect();
    let (organization, owner) = match (&listing, reports.last()) {
        (Some(listing), _) => (listing.organization_id(), listing.owner),
        (None, Some(report)) => (report.organization_id, report.owner_member_id),
        (None, None) => return Ok(None),
    };
    let before = match &listing {
        Some(listing) if matches!(listing.state.publication, Publication::Closed(_)) => {
            Before::of(reads, listing_id).await?
        }
        _ => None,
    };
    Ok(Some(Case {
        before,
        facts: members::facts(reads, organization, owner, None).await?,
        restrictions: sqlx::query_as(
            "SELECT report_id, until FROM listing.posting_restriction \
             WHERE owner_member_id = member.in_charge($2, $1) OR organization_id = $2 ORDER BY until, report_id",
        )
        .bind(owner)
        .bind(organization)
        .fetch_all(reads)
        .await?,
        listing,
        reports,
    }))
}

impl Case {
    /// What names this case: another write of the listing, a report or a decision, or a change of its lister's standing
    /// makes another.
    fn fingerprint(&self) -> String {
        let said = json!([
            self.listing.as_ref().map(|listing| listing.version),
            self.facts.organization_open,
            self.facts.lister_suspended,
            self.facts.restricted_until,
            self.reports
                .iter()
                .map(|report| {
                    let undone = report.decision.as_ref().map(|one| one.undone.is_some());
                    (report.report_id, undone)
                })
                .collect::<Vec<_>>(),
        ]);
        Sha256Hex::of(said.to_string().as_bytes())
            .as_str()
            .to_owned()
    }

    /// Where `step` by a reviewer takes the listing.
    fn step(&self, step: Step) -> Result<(Publication, Revision), Reason> {
        let listing = self.listing.as_ref().ok_or(Reason::NoSuchListing)?;
        let from = (listing.state.publication, listing.state.revision);
        Ok(rules::step(
            from,
            listing.way(),
            By::Reviewer,
            step,
            &self.facts,
        )?)
    }

    /// The listing as it was before staff took it down.
    fn restored(&self, contract: &Contract) -> Result<Restored, Reason> {
        let listing = self.listing.as_ref().ok_or(Reason::NoSuchListing)?;
        let (publication, revision) = (listing.state.publication, listing.state.revision);
        let before = self
            .before
            .as_ref()
            .ok_or(rules::Refusal::NoSuchStep(publication, revision))?;
        Ok(before.restored(contract, listing, &self.facts)?)
    }

    /// What may be decided, and why not when it may not. `papers` are the listing's, while it is in review.
    fn actions(&self, contract: &Contract, papers: Option<&OwnershipPapers>) -> Vec<CaseAction> {
        let painted = || match papers {
            Some(papers) if papers.unpainted => Err(Reason::PaperUnpainted),
            _ => Ok(()),
        };
        let opened = || match papers {
            Some(papers) if !papers.title_deed => Err(Reason::TitleDeedUnopened),
            _ => Ok(()),
        };
        let mut actions = Vec::new();
        let mut may = |action, refused: Result<(), Reason>| {
            // One the listing has no such step for is no button at all.
            if !matches!(
                refused,
                Err(Reason::NoSuchListing
                    | Reason::Rule(rules::Refusal::NoSuchStep(..) | rules::Refusal::TakenDown))
            ) {
                actions.push(CaseAction {
                    action,
                    refused: refused.err().map(ActionRefusal::from),
                });
            }
        };
        may(
            ActionName::Approve,
            self.step(Step::Approve)
                .and_then(|_| painted())
                .and_then(|()| opened()),
        );
        may(
            ActionName::Reject,
            self.step(Step::Reject).and_then(|_| painted()),
        );
        may(
            ActionName::Close,
            self.step(Step::Close(Ending::Withdrawn)).map(|_| ()),
        );
        if self.reports.iter().any(|report| report.decision.is_none()) {
            may(ActionName::DecideReport, Ok(()));
        }
        may(ActionName::Restore, self.restored(contract).map(|_| ()));
        let mut decisions = self.reports.iter().filter_map(|one| one.decision.as_ref());
        if decisions.any(Decided::restricts) {
            may(ActionName::LiftRestriction, Ok(()));
        }
        actions
    }
}

/// The papers staff opened of `listing` in this review, while a direct one is in one.
async fn papers(state: &AppState, listing: Option<&Listing>) -> Answer<Option<OwnershipPapers>> {
    let Some(listing) = listing.filter(|listing| {
        listing.state.revision == Revision::InReview && listing.way() == Way::Direct
    }) else {
        return Ok(None);
    };
    let papers = state
        .members
        .ownership_papers(listing.listing_id, listing.updated_at)
        .await
        .map_err(Problem::unavailable)?;
    Ok(Some(papers))
}

/// The case as it is answered; that `staff` looked at it is on record first.
async fn answer(state: &AppState, staff: &str, listing_id: Uuid) -> Answer<Response> {
    let mut reads = state.pool.acquire().await?;
    let listing = store::load(&mut reads, listing_id).await?;
    let case = read(&mut reads, listing_id, listing)
        .await?
        .ok_or(Reason::NoSuchListing)?;
    let removals = restore::records(&mut reads, listing_id).await?;
    drop(reads);
    let left_out = async {
        match &case.listing {
            Some(listing) => values::left_out(state.places.as_deref(), &listing.body).await,
            None => Vec::new(),
        }
    };
    let (papers, left_out) = tokio::join!(papers(state, case.listing.as_ref()), left_out);
    let papers = papers?;
    let listing = match &case.listing {
        Some(_) => {
            let row = view::own(&state.pool, listing_id, None).await?;
            Some(row.view_for_staff(state).await?)
        }
        None => None,
    };
    looked(&state.pool, staff, "listing.review_read", &[listing_id]).await?;
    let said = ListingCase {
        listing,
        left_out,
        actions: case.actions(&state.contract, papers.as_ref()),
        fingerprint: case.fingerprint(),
        facts: CaseFacts {
            organization_open: case.facts.organization_open,
            lister_suspended: case.facts.lister_suspended,
            restricted_until: case.facts.restricted_until,
            restrictions: case.restrictions,
            papers,
        },
        reports: case.reports,
        removals,
    };
    Ok(([(CACHE_CONTROL, "private, no-store")], Json(said)).into_response())
}

/// 매물 하나를 두고 결정할 때 보는 모든 것.
#[utoipa::path(
    get,
    path = "/v1/staff/cases/listing/{listing_id}",
    operation_id = "staffListingCase",
    params(("listing_id" = Uuid, Path, description = "매물.")),
    responses((status = 200, description = "지금.", body = ListingCase))
)]
pub async fn case(
    Shared(state): Shared<AppState>,
    caller: Caller<Staff>,
    Path(listing_id): Path<Uuid>,
) -> Answer<Response> {
    answer(&state, &caller.staff_id, listing_id).await
}

/// 매물에 내리는 결정 하나.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewDecision {
    /// 보고 결정한 것의 지문(`ListingCase.fingerprint`).
    fingerprint: String,
    /// 결정.
    decision: Decision,
    /// 직원끼리의 메모. 회원에게 가지 않는다. 기각 말고 신고의 결정에는 꼭 있어야 한다.
    #[schema(max_length = 2000)]
    note: Option<String>,
}

/// 결정.
#[derive(Debug, Deserialize, ToSchema)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum Decision {
    /// 심사를 통과시켜 공개한다.
    Approve {
        /// 직거래 매물이면 등기부의 소유자마다 하나.
        #[serde(default)]
        #[schema(max_items = 100)]
        owners: Vec<Owner>,
        /// 등기부에서 읽은 소유자 수보다 적게 적었거나 읽지 못했을 때, 그래도 맞는 까닭.
        #[schema(max_length = 2000)]
        correction: Option<String>,
    },
    /// 돌려보낸다.
    Reject {
        /// 회원에게 보이는 까닭.
        #[schema(min_length = 1, max_length = 2000)]
        reason: String,
        /// 고칠 곳. 회원의 화면이 그 줄을 짚어 준다.
        #[serde(default)]
        to_mend: BTreeSet<ToMend>,
    },
    /// 공개된 매물을 내린다.
    Close {
        /// 회원에게 보이는 까닭. 알림과 매물에 그대로 실린다.
        #[schema(min_length = 1, max_length = 2000)]
        reason: String,
    },
    /// 신고에 결정한다.
    DecideReport {
        /// 신고.
        report_id: Uuid,
        /// 결정.
        #[schema(value_type = openapi::ReportDecision)]
        decision: String,
        /// 올리기를 막는 날수. 막는 결정에만.
        #[schema(value_type = Option<openapi::RestrictDays>)]
        days: Option<i64>,
        /// 회원에게 보이는 까닭. 막는 결정에만, 하나 이상. 신고한 사람이 고른 것이 아니라 직원이 확인한 것을 적는다.
        #[serde(default)]
        #[schema(value_type = BTreeSet<openapi::ReportReason>)]
        reasons: BTreeSet<String>,
        /// 회원에게 보일 이유. 알림과 막힌 화면에 그대로 실린다. 까닭에 `other` 가 있으면 꼭, 그때만 적는다.
        #[schema(max_length = 2000)]
        told: Option<String>,
    },
    /// 직원이 내린 매물을 내리기 바로 앞의 모습으로 돌려놓는다. 심사를 다시 받지 않는다. 그사이 중개 계약이 끝났고 파는 곳이 바뀌었으면 심사를 거쳐 보인다. 이 매물의 신고로 건 올리기 제한도 함께 풀린다.
    Restore {
        /// 거두는 까닭. 직원끼리 본다.
        #[schema(min_length = 1, max_length = 2000)]
        reason: String,
    },
    /// 신고로 건 올리기 제한을 푼다. 매물은 그대로다.
    LiftRestriction {
        /// 제한을 건 신고.
        report_id: Uuid,
        /// 거두는 까닭. 직원끼리 본다.
        #[schema(min_length = 1, max_length = 2000)]
        reason: String,
    },
}

/// `text` without its edges, none when nothing is left.
fn trimmed(text: Option<&str>) -> Result<Option<&str>, Reason> {
    let text = text.map(str::trim).filter(|text| !text.is_empty());
    if text.is_some_and(|text| text.chars().count() > MOST_CHARS) {
        return Err(Reason::BadDecision(
            "까닭과 메모는 2,000자까지 적을 수 있습니다.",
        ));
    }
    Ok(text)
}

/// 보고 있는 것에 결정한다. 그 사이 매물이나 신고, 올린 쪽의 상태가 바뀌었으면 409 `case_changed` 다.
#[utoipa::path(
    post,
    path = "/v1/staff/cases/listing/{listing_id}",
    operation_id = "decideListingCase",
    params(("listing_id" = Uuid, Path, description = "매물.")),
    request_body = NewDecision,
    responses((status = 200, description = "결정한 뒤.", body = ListingCase))
)]
pub async fn decide(
    Shared(state): Shared<AppState>,
    caller: Caller<Staff>,
    Path(listing_id): Path<Uuid>,
    Json(new): Json<NewDecision>,
) -> Answer<Response> {
    let note = trimmed(new.note.as_deref())?;
    let papers = match &new.decision {
        Decision::Approve { .. } | Decision::Reject { .. } => {
            let mut reads = state.pool.acquire().await?;
            let listing = store::load(&mut reads, listing_id).await?;
            drop(reads);
            papers(&state, listing.as_ref()).await?
        }
        _ => None,
    };
    let mut tx = state.pool.begin().await?;
    let listing = store::load_to_write(&mut tx, listing_id).await?;
    let case = read(&mut tx, listing_id, listing)
        .await?
        .ok_or(Reason::NoSuchListing)?;
    if case.fingerprint() != new.fingerprint {
        return Err(Reason::CaseChanged.into());
    }
    if papers.as_ref().is_some_and(|papers| papers.unpainted) {
        return Err(Reason::PaperUnpainted.into());
    }
    let mut deciding = Deciding {
        state: &state,
        tx: &mut tx,
        staff: &caller.staff_id,
        case: &case,
        note,
    };
    match &new.decision {
        Decision::Approve { owners, correction } => {
            let correction = trimmed(correction.as_deref())?;
            deciding
                .approve(owners, correction, papers.as_ref())
                .await?;
        }
        Decision::Reject { reason, to_mend } => {
            let reason = trimmed(Some(reason))?
                .ok_or(Reason::BadDecision("돌려보내는 까닭을 적어 주세요."))?;
            let beside = Map::from_iter([("to_mend".to_owned(), json!(to_mend))]);
            deciding
                .take(Step::Reject, "reject", Some(reason), beside)
                .await?;
        }
        Decision::Close { reason } => {
            let reason =
                trimmed(Some(reason))?.ok_or(Reason::BadDecision("내리는 까닭을 적어 주세요."))?;
            deciding
                .take(
                    Step::Close(Ending::Withdrawn),
                    "close",
                    Some(reason),
                    Map::new(),
                )
                .await?;
        }
        Decision::DecideReport {
            report_id,
            decision,
            days,
            reasons,
            told,
        } => {
            let told = trimmed(told.as_deref())?;
            deciding
                .report(*report_id, decision, *days, reasons, told)
                .await?;
        }
        Decision::Restore { reason } => {
            let reason = trimmed(Some(reason))?
                .ok_or(Reason::BadDecision("되돌리는 까닭을 적어 주세요."))?;
            deciding.restore(reason).await?;
        }
        Decision::LiftRestriction { report_id, reason } => {
            let reason = trimmed(Some(reason))?
                .ok_or(Reason::BadDecision("제한을 푸는 까닭을 적어 주세요."))?;
            deciding.lift(*report_id, reason).await?;
        }
    }
    tx.commit().await?;
    photo::mark_one(&state, listing_id).await;
    values::read_soon(&state, listing_id);
    answer(&state, &caller.staff_id, listing_id).await
}

/// One decision being written.
struct Deciding<'a> {
    state: &'a AppState,
    tx: &'a mut PgConnection,
    staff: &'a str,
    case: &'a Case,
    note: Option<&'a str>,
}

impl Deciding<'_> {
    async fn approve(
        &mut self,
        owners: &[Owner],
        correction: Option<&str>,
        papers: Option<&OwnershipPapers>,
    ) -> Answer<()> {
        let to = self.case.step(Step::Approve)?;
        let listing = self.case.listing.as_ref().ok_or(Reason::NoSuchListing)?;
        let mut next = listing.stepped(Step::Approve, to);
        let mut beside = Map::new();
        if let Some(papers) = papers {
            if let Some(refused) = ownership::refused(owners, papers, correction.is_some()) {
                return Err(refused.into());
            }
            beside.insert("owners".to_owned(), json!(owners));
            for body in [&mut next.body, &mut next.standing] {
                body.insert(OWNER_CHECKED.to_owned(), json!(true));
            }
        }
        self.write(listing, &next, "approve", correction, beside)
            .await
    }

    /// Takes a step that needs no more than the case.
    async fn take(
        &mut self,
        step: Step,
        action: &str,
        reason: Option<&str>,
        beside: Map<String, Value>,
    ) -> Answer<()> {
        let to = self.case.step(step)?;
        let listing = self.case.listing.as_ref().ok_or(Reason::NoSuchListing)?;
        let next = listing.stepped(step, to);
        self.write(listing, &next, action, reason, beside).await
    }

    /// Writes `next` as staff: `beside`, ids and codes, is said in the audit log too; the words only on the version.
    async fn write(
        &mut self,
        listing: &Listing,
        next: &Listing,
        action: &str,
        reason: Option<&str>,
        beside: Map<String, Value>,
    ) -> Answer<()> {
        let beside = Value::Object(beside);
        let write = Write {
            action,
            actor: Some(Actor::Staff(self.staff)),
            member: None,
            written_as: "staff",
            beside: Some(&beside),
        };
        let contract = &self.state.contract;
        commit_in(self.tx, contract, Some(listing), next, None, &write).await?;
        sqlx::query(
            "INSERT INTO listing.staff_act (listing_id, version, staff_id, reason, note, to_mend, report_reason, undoes) \
             VALUES ($1, $2, $3, $4, $5, $6->'to_mend', $6->>'report_reason', ($6->>'undoes')::integer)",
        )
        .bind(next.listing_id)
        .bind(next.version)
        .bind(self.staff)
        .bind(reason)
        .bind(self.note)
        .bind(&beside)
        .execute(&mut *self.tx)
        .await?;
        Ok(())
    }

    /// The listing back as it was before staff took it down, and with it the end of what the decisions on its reports
    /// brought: the one that took it down, and every restriction.
    async fn restore(&mut self, reason: &str) -> Answer<()> {
        let restored = self.case.restored(&self.state.contract)?;
        let listing = self.case.listing.as_ref().ok_or(Reason::NoSuchListing)?;
        let undoes = Map::from_iter([("undoes".to_owned(), json!(restored.undoes))]);
        self.write(listing, &restored.back, "restore", Some(reason), undoes)
            .await?;
        if let Some(changing) = &restored.changing {
            let to_mend = restored
                .to_mend
                .map(|places| ("to_mend".to_owned(), places));
            self.write(
                &restored.back,
                changing,
                "restore_draft",
                restored.sent_back.as_deref(),
                Map::from_iter(to_mend),
            )
            .await?;
        }
        let by_report = self.case.before.as_ref().is_some_and(|one| one.by_report);
        for report in &self.case.reports {
            let Some(decision) = report.decision.as_ref().filter(|one| one.undone.is_none()) else {
                continue;
            };
            let ended = match self.state.contract.report.effect(&decision.decision) {
                Some(Effect::Close) => by_report,
                Some(Effect::RestrictPosting) => true,
                _ => false,
            };
            if ended {
                self.undo(report.report_id, decision, reason).await?;
            }
        }
        Ok(())
    }

    /// The restriction `report_id` brought ended, the listing left as it is.
    async fn lift(&mut self, report_id: Uuid, reason: &str) -> Answer<()> {
        let decision = self
            .case
            .reports
            .iter()
            .find(|report| report.report_id == report_id)
            .and_then(|report| report.decision.as_ref())
            .filter(|decision| decision.restricts())
            .ok_or(Reason::NotRestricting)?;
        self.undo(report_id, decision, reason).await
    }

    async fn undo(&mut self, report_id: Uuid, decision: &Decided, reason: &str) -> Answer<()> {
        let brought =
            json!({ "decision": decision.decision, "restrict_until": decision.restrict_until });
        restore::undo(self.tx, report_id, &brought, self.staff, reason).await?;
        Ok(())
    }

    /// The one decision of `report_id`: with one that takes the listing down, what is out of it ends.
    async fn report(
        &mut self,
        report_id: Uuid,
        name: &str,
        days: Option<i64>,
        reasons: &BTreeSet<String>,
        told: Option<&str>,
    ) -> Answer<()> {
        let rules = &self.state.contract.report;
        let decision = rules
            .decision(name, days)
            .ok_or(Reason::BadReport("결정이나 막는 날수가 맞지 않습니다."))?;
        if decision.effect != Effect::None && self.note.is_none() {
            return Err(Reason::BadDecision("이 결정에는 메모가 있어야 합니다.").into());
        }
        let restricts = decision.effect == Effect::RestrictPosting;
        if restricts == reasons.is_empty() || !reasons.iter().all(|code| rules.has_reason(code)) {
            return Err(Reason::BadDecision(
                "회원에게 보이는 까닭은 올리기를 막을 때만, 신고 사유에서 하나 이상 골라 주세요.",
            )
            .into());
        }
        if reasons.contains(OTHER) != told.is_some() {
            return Err(Reason::BadDecision(
                "「기타」로 막을 때는 회원에게 보일 이유를 꼭 적고, 다른 때는 적지 않습니다.",
            )
            .into());
        }
        let reasons = restricts.then(|| Vec::from_iter(reasons));
        let filed = self
            .case
            .reports
            .iter()
            .find(|report| report.report_id == report_id && report.decision.is_none())
            .ok_or(Reason::NoSuchReport)?;
        let until = days.map(|days| Utc::now() + TimeDelta::days(days));
        let mut closed = false;
        if decision.effect == Effect::Close {
            if let (Some(listing), Ok(_)) = (&self.case.listing, self.case.step(Step::TakeDown)) {
                closed = listing.state.publication == Publication::Published;
                let told = Map::from_iter([
                    ("report_id".to_owned(), json!(report_id)),
                    ("report_reason".to_owned(), json!(filed.reason)),
                ]);
                self.take(Step::TakeDown, "take_down", None, told).await?;
            }
        }
        // The key lets no report have two.
        sqlx::query(
            "INSERT INTO listing.listing_report_decision (report_id, decision, note, restrict_until, decided_by, \
                 listing_closed, reasons, told) VALUES ($1, $2, $3, $4, $5, $6, $7, $8)",
        )
        .bind(report_id)
        .bind(&decision.decision)
        .bind(self.note)
        .bind(until)
        .bind(self.staff)
        .bind(closed)
        .bind(&reasons)
        .bind(told)
        .execute(&mut *self.tx)
        .await?;
        audit_object(
            self.tx,
            "listing_report",
            "listing_report.decide",
            Actor::Staff(self.staff),
            &report_id.to_string(),
            Some(&json!({ "decision": null })),
            &json!({ "decision": decision.decision, "restrict_until": until, "listing_closed": closed, "reasons": reasons }),
        )
        .await?;
        Ok(())
    }
}
