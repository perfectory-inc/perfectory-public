//! What a member is told, and the one statement that tells them.
//!
//! [`News`] is the one table: whom each piece of news goes to, what it says, and what it is about. A piece of news is told by
//! [`News::sql`] alone, so one without its line there does not compile, and the published document reads the same lines.
//! Its words and where a tap leads are the screen's, which holds a line for each `kind` of that document. No news hurries a
//! member or counts down a deadline to them.

use foundation_shared_kernel::MemberId;
use sqlx::PgConnection;
use utoipa::{
    openapi::{schema::Schema, ObjectBuilder, RefOr, Type},
    PartialSchema,
};
use uuid::Uuid;

/// When the same news of the same thing is told again.
#[derive(Clone, Copy, Eq, PartialEq)]
enum Again {
    /// Each time it happens.
    Each,
    /// Once they have read the last: ten messages in a row are one piece of news.
    OnceRead,
}

/// A line of the table.
struct Line {
    kind: &'static str,
    /// What it is about (`Notification.target_kind`), as SQL over `told`.
    target: &'static str,
    again: Again,
    to: &'static str,
    says: &'static str,
}

macro_rules! news {
    ($($name:ident $kind:literal of $target:literal, $again:ident: $to:literal, $says:literal;)*) => {
        /// What a member is told of.
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum News {
            $(#[doc = $says] $name,)*
        }

        impl News {
            /// All of it.
            const ALL: &[Self] = &[$(Self::$name),*];

            const fn line(self) -> Line {
                match self {
                    $(Self::$name => Line { kind: $kind, target: $target, again: Again::$again, to: $to, says: $says },)*
                }
            }
        }
    };
}

news! {
    ListingApproved "listing_approved" of "'listing'", Each:
        "매물을 담당하는 회원", "매물 심사가 승인됨";
    ListingRejected "listing_rejected" of "'listing'", Each:
        "매물을 담당하는 회원", "매물 심사가 반려됨";
    ListingReportDecided "listing_report_decided" of "'listing'", Each:
        "신고한 회원", "신고의 결정이 나옴";
    ListingTakenDown "listing_taken_down" of "'listing'", Each:
        "매물을 담당하는 회원", "신고로 매물이 내려감";
    ListingWarned "listing_warned" of "'listing'", Each:
        "매물을 담당하는 회원", "신고로 경고받음";
    PostingRestricted "posting_restricted" of "'listing'", Each:
        "매물을 담당하는 회원과 그 사업자의 구성원 모두", "신고로 게시가 막힘";
    PostingRestrictionLifted "posting_restriction_lifted" of "'listing'", Each:
        "막혔던 구성원 모두", "신고로 막힌 게시를 직원이 풀어 줌";
    ListingRemoved "listing_removed" of "'listing'", Each:
        "매물을 담당하는 회원", "직원이 매물을 내림";
    ListingRestored "listing_restored" of "'listing'", Each:
        "매물을 담당하는 회원", "직원이 내린 것을 거두어 매물이 돌아옴";
    ListingEntrusted "listing_entrusted" of "'listing'", Each:
        "중개를 맡긴 매물을 담당하는 회원", "계약대로 중개법인이 매물을 맡음";
    ListingGivenBack "listing_given_back" of "'listing'", Each:
        "중개를 맡겼던 매물을 담당하는 회원", "맡겼던 매물이 내 매물로 돌아옴";
    ListingAsked "listing_asked" of "CASE WHEN told.detail ? 'count' THEN 'brokerage' ELSE 'listing' END", Each:
        "직거래는 매물을 담당하는 회원에게 매물마다, 중개 매물은 그 사무소의 구성원에게 하루에 하나", "공개된 매물을 아직 내놓고 있는지 물음";
    ListingLapsed "listing_lapsed" of "CASE WHEN told.detail ? 'count' THEN 'brokerage' ELSE 'listing' END", Each:
        "listing_asked 와 같음", "물었는데 오래 답이 없어 매물이 안 보이게 됨";
    BusinessTakenOver "business_taken_over" of "'business'", Each:
        "소속이 끝난 앞 대표", "다른 사람이 국세청이나 직원의 확인으로 사업자를 이어받아 내가 빠짐";
    BusinessNumberMerged "business_number_merged" of "'business'", Each:
        "그 사업자의 구성원 모두, 한 번만", "국세청 기록에서 사업자번호가 본점 번호로 합쳐져 본점 번호로 다시 인증해야 함. 소속과 매물은 그대로다";
    BusinessClaimApproved "business_claim_approved" of "'business_claim'", Each:
        "인증을 신청한 회원", "직원이나 명부, 국세청이 신청을 받음";
    BusinessClaimRefused "business_claim_refused" of "'business_claim'", Each:
        "인증을 신청한 회원", "신청을 거절함";
    MembershipChanged "membership_changed"
        of "(SELECT o.kind FROM member.organization o WHERE o.organization_id::text = told.target_id)", Each:
        "소속이 바뀐 회원", "내 소속을 다른 사람이나 매일의 확인이 바꿈";
    DealRequestReceived "deal_request_received" of "'deal_request'", OnceRead:
        "의뢰한 회원", "의뢰가 접수됨";
    DealRequestNew "deal_request_new" of "'deal_request'", OnceRead:
        "의뢰를 받는 중개법인의 구성원", "새 의뢰가 들어옴";
    DealListingSent "deal_listing_sent" of "'deal_request'", OnceRead:
        "의뢰한 회원", "담당자가 매물을 보냄";
    DealAnswered "deal_answered" of "'deal_request'", OnceRead:
        "의뢰를 받는 중개법인의 구성원", "의뢰한 회원이 받은 매물에 답함";
    DealMustAgreeAgain "deal_must_agree_again" of "'deal_request'", Each:
        "의뢰한 회원, 안내문과 약관의 판마다 한 번", "의뢰를 맡을 중개법인이나 거기에 넘기는 것이 바뀌어 다시 동의해야 함";
    DealStillLooking "deal_still_looking" of "'deal_request'", Each:
        "의뢰한 회원, 답할 때까지 한 번", "공장을 아직 찾는지 물음";
    DealSellerRefused "deal_seller_refused" of "'deal_request'", OnceRead:
        "맡긴 회원과 중개법인의 구성원", "중개를 맡긴 매물을 올린 사업자가 그 중개법인의 연락을 그만 받기로 함";
    DealSellerWithdrew "deal_seller_withdrew" of "'deal_request'", Each:
        "중개법인의 구성원", "계약이 남은 매도자가 의뢰를 그만둠";
    DealProposed "deal_proposed" of "'deal_request'", OnceRead:
        "중개법인의 구성원", "지역 중개사무소가 의뢰에 매물을 제안함";
    DealLeadNew "deal_lead_new" of "'deal_lead'", Each:
        "활동지역이 맞는 중개사무소의 구성원", "활동지역에 새 매수 의뢰가 있음";
    DealProposalSent "deal_proposal_sent" of "'deal_lead'", OnceRead:
        "매물을 제안한 사무소의 구성원", "제안한 매물을 담당자가 매수자에게 보냄";
    ConversationMessage "conversation_message" of "'conversation'", OnceRead:
        "상대 쪽에서 답하는 회원", "나누는 대화에 새 글이 옴";
    VisitInADay "visit_in_a_day" of "'conversation'", Each:
        "양쪽, 한 번씩", "정해진 방문 약속이 하루 남음";
    VisitInAnHour "visit_in_an_hour" of "'conversation'", Each:
        "양쪽, 한 번씩", "정해진 방문 약속이 한 시간 남음";
}

impl News {
    /// The news of that `kind` (`Notification.kind`).
    pub fn named(kind: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .copied()
            .find(|news| news.line().kind == kind)
    }

    /// The statement that tells it to those `told` selects: the notification's id or null for a new one, the member, the
    /// target's id, and what was decided or null. One who left hears nothing, and an id told once is not told again.
    pub fn sql(self, told: &str) -> String {
        let Line {
            kind,
            target,
            again,
            ..
        } = self.line();
        let heard = if again == Again::OnceRead {
            format!(
                "WHERE NOT EXISTS (SELECT FROM member.notification had WHERE had.member_id = told.member_id \
                     AND had.kind = '{kind}' AND had.target_id = told.target_id AND had.read_at IS NULL)"
            )
        } else {
            String::new()
        };
        format!(
            "INSERT INTO member.notification (notification_id, member_id, kind, target_kind, target_id, detail) \
             SELECT coalesce(told.id, gen_random_uuid()), told.member_id, '{kind}', {target}, told.target_id, \
                    jsonb_strip_nulls(told.detail) \
             FROM (SELECT id::uuid, member_id, target_id::text, detail::jsonb FROM ({told}) AS whom (id, member_id, target_id, detail)) AS told \
             JOIN member.member m ON m.member_id = told.member_id AND m.left_at IS NULL {heard} ON CONFLICT DO NOTHING"
        )
    }

    /// Tells it to `member_id` alone, of `target_id`.
    ///
    /// # Errors
    /// The store cannot be written.
    pub async fn tell(
        self,
        tx: &mut PgConnection,
        member_id: MemberId,
        target_id: Uuid,
        detail: Option<serde_json::Value>,
    ) -> sqlx::Result<()> {
        sqlx::query(&self.sql("SELECT $1, $2, $3, $4"))
            .bind(Uuid::now_v7())
            .bind(member_id)
            .bind(target_id)
            .bind(detail)
            .execute(tx)
            .await
            .map(|_| ())
    }
}

impl PartialSchema for News {
    fn schema() -> RefOr<Schema> {
        let lines = Self::ALL.iter().map(|news| {
            let Line { kind, to, says, .. } = news.line();
            format!("`{kind}`: {says} ({to})")
        });
        ObjectBuilder::new()
            .schema_type(Type::String)
            .enum_values(Some(Self::ALL.iter().map(|news| news.line().kind)))
            .description(Some(format!(
                "알림 종류: 무엇을 알리나 (누구에게).\n\n{}",
                lines.collect::<Vec<_>>().join("\n")
            )))
            .into()
    }
}
