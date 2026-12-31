//! Every refusal of the service, its status and its word: the one place they are chosen.

use std::borrow::Cow;

use axum::http::StatusCode;
use service_shell::{Problem, Refused};

use crate::{membership::rules::JoinRefusal, sign_in::Turned, PersonalReadError};

/// Why a request the door let in is refused, where a sign-in ([`Turned`]) does not say it itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    /// The sign-in has no member who may act now: the word of a member's door, for a route that lets anyone signed in.
    NotAMember,
    /// The sign-in has a member already.
    AlreadyMember,
    /// Another member holds the verification: the sign-in's logins are theirs now.
    Linked,
    /// The sign-in's member left: they come back, and join no second time.
    Leaving,
    /// Another member holds the verification, and left: they come back as that one, or wait for its erasure.
    OtherLeft,
    /// The member's erasing began: they come back no more.
    Erasing,
    /// The suspension would be over already.
    SuspensionOver,
    /// The verification agency refused the token.
    IdentityRefused,
    /// The member holds another person's verification.
    IdentityMismatch,
    /// The verification would send the person back to a page that is not ours.
    ReturnUrlRefused,
    /// The member has no identity verification, or none that kept a name to compare with.
    NotVerified,
    /// A version the action asks for is not consented to.
    ConsentRequired,
    /// A consent names no version in force.
    ConsentNotCurrent,
    /// A required kind of terms has no version in force yet.
    ConsentUnpublished,
    /// Only leaving ends the consent.
    ConsentEndsByLeaving,
    /// No such action.
    NoSuchAction,
    /// The terms version is not one a draft can hold.
    TermsInvalid,
    /// The draft, or its version's id, is past the decision asked.
    TermsConflict(&'static str),
    /// The version is not ready to be published.
    TermsNotReady(&'static str),
    /// No such draft.
    NoSuchDraft,
    /// No such published terms version.
    NoSuchTerms,
    /// The member's claims were refused too often in the last day.
    TooManyFailures,
    /// Another claim of the member's is being answered.
    StillAnswering,
    /// The caller does not represent the office.
    NotRepresentative,
    /// Only a broker of the office does it, not an assistant.
    BrokersOnly,
    /// Not a role a representative gives.
    RoleNotGiven,
    /// No such member, or they left.
    NoSuchMember,
    /// The member holds no place there.
    NoSuchMembership,
    /// No such paper, or none that can be painted now.
    NoSuchPaper,
    /// No such document, or its member left.
    NoSuchDocument,
    /// Another staff member is painting the paper, or the machine is reading it.
    PaperBusy,
    /// The paper waits to be read, or is being read, already.
    BeingRead,
    /// Staff had the paper, or every paper together, read again as often as they may in a day.
    TooManyReadings,
    /// The boxes are not on the paper's pages.
    PaperBoxes,
    /// A paper the decision is on is not painted yet.
    PaperUnpainted,
    /// Nothing an interest can be in.
    NoSuchTarget,
    /// No such kind of target or notification.
    NoSuchKind,
    /// Not one of the member's notifications.
    NoSuchNotification,
    /// No such mail, or its retention ended.
    NoSuchInquiry,
    /// The memo or the reason is empty or too long.
    EvidenceInvalid,
    /// A placement names no office, business or role that could be.
    PlacementInvalid,
    /// The phone number has no digit.
    ContactInvalid,
    /// Not the shape of an e-mail address.
    EmailInvalid,
    /// The new password is not one the members' policy takes.
    PasswordWeak,
    /// The new password is one of the most used, or only our own name.
    PasswordCommon,
    /// Another member holds the e-mail.
    EmailTaken,
    /// The body holds nothing.
    PhotoEmpty,
    /// The reader cannot read the photo.
    PhotoUnreadable,
    /// The paper has more pages than we take.
    TooManyPages,
    /// The photo is not of a type we take.
    PhotoType,
    /// Not a kind of document we take.
    DocumentKind,
    /// A 위임장 or an 인감증명서 without its member's word that it is genuine, or another paper with one.
    PaperStatement,
    /// The document names no listing of the member's.
    DocumentListing,
    /// The member uploaded as many as they may in a day.
    TooManyUploads,
    /// No office's current invite code is this one.
    UnknownInvite,
    /// The member is in an organization of the other kind.
    InOtherKind,
    /// The organization is closed, or paused and no staff put them in.
    OrganizationNotOpen,
    /// The member is suspended, or left since.
    MemberSuspended,
    /// A claim's or a join's values are not ones there could be.
    ValuesInvalid,
    /// A corporation's 사업자등록번호 comes without its 법인등록번호.
    CorporateNumberMissing,
    /// A paper named is not the member's, or not of its kind.
    PaperNotTheirs,
    /// The claim is not one whose papers may be sent again.
    PapersNotReplaceable,
    /// No such claim.
    NoSuchClaim,
    /// No such brokerage.
    NoSuchBrokerage,
    /// The claim does not wait for staff.
    ClaimNotWaiting,
    /// The claim was decided already: its member takes it back no more.
    ClaimDecided,
    /// The tax office answered nothing of the claim, and it came without the certificate that would stand for it.
    CertificateMissing,
    /// What staff saw changed since.
    ClaimChanged,
    /// An earlier representative the tax office has not denied is ended without a reason.
    EndReasonMissing,
    /// No request for help buying is taken yet: its fee, its brokerage or its terms are not set.
    DealsUnready,
    /// The fee or the words the member read are not the ones in force.
    NoticeChanged,
    /// No such request, or another member's.
    NoSuchDeal,
    /// The request ended.
    DealEnded,
    /// Not a listing sent for the request, or one that may not be sent now.
    NotOffered,
    /// The listing is not out, so no brokerage takes it over yet.
    NotPublished,
    /// Another request, of someone else, sells the listing already.
    AlreadyEntrusted,
    /// Not what may be done to a request that stands so.
    WrongStage,
    /// The member did not leave the listing to the brokerage.
    NotAsked,
    /// Who lists it takes nothing from the brokerage, only from buyers themselves.
    DirectOnly,
    /// Who lists it did not agree that their number be given.
    SellerNotConsented,
    /// The agent was given as many owners' numbers as they may be in a day.
    TooManySellers,
    /// The agent has not called on three days.
    CalledTooFew,
    /// No such conversation, or one they are on no side of.
    NoSuchConversation,
    /// Not a listing they may open now.
    NoSuchListing,
    /// The listing is theirs.
    OwnListing,
    /// Of an office, which begins no conversation.
    BrokerBeginsNone,
    /// They began as many conversations as they may in a day.
    TooManyConversations,
    /// As many screens are open as a server keeps (`live`).
    TooManyScreens,
    /// The message is empty or too long.
    MessageInvalid,
    /// More photos than a message takes.
    TooManyPhotos,
    /// Not a photo they uploaded to this conversation and may still send.
    PhotoNotReady,
    /// The file does not open as a photo.
    NotAPhoto,
    /// No such photo was sent in the conversation.
    NoSuchPhoto,
    /// Another message was written with the same key.
    MessageDiffers,
    /// No such message in the conversation, or not one the caller wrote.
    NoSuchMessage,
    /// The message is more than a day old.
    UnsendTooLate,
    /// The message is of the caller's own side.
    OwnMessage,
    /// They reported as many messages as they may in a day.
    TooManyReports,
    /// No such report.
    NoSuchReport,
    /// The report has its decision.
    ReportDecided,
    /// The report is of a message the staff member wrote.
    ReportOfOwnMessage,
    /// Not a listing of the caller's side, or one the other may not open now.
    ListingNotShown,
    /// The time to meet is past or far, or the place empty or too long.
    VisitInvalid,
    /// No such visit was proposed in the conversation.
    NoSuchVisit,
    /// The visit was called off or another took its place, or its time is past.
    VisitOver,
    /// The visit was proposed by the caller's own side.
    OwnVisit,
    /// The conversation is closed.
    ConversationClosed,
    /// A side blocked the other.
    ConversationBlocked,
    /// A side may not act now.
    ConversationPaused,
    /// The write names no version of what it changes.
    VersionUnnamed,
    /// The version it names is no longer the newest.
    VersionChanged,
    /// The write carries no id of its own.
    BadIdempotencyKey,
}

impl Reason {
    // One table: splitting it would only scatter the words.
    #[allow(clippy::too_many_lines)]
    const fn told(self) -> (StatusCode, &'static str, &'static str) {
        const CONFLICT: StatusCode = StatusCode::CONFLICT;
        const INVALID: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;
        const MISSING: StatusCode = StatusCode::NOT_FOUND;
        const FORBIDDEN: StatusCode = StatusCode::FORBIDDEN;
        const TOO_MANY: StatusCode = StatusCode::TOO_MANY_REQUESTS;
        match self {
            Self::NotAMember => (MISSING, "not_a_member", "이 로그인의 회원이 없습니다."),
            Self::AlreadyMember => (CONFLICT, "already_member", "이미 가입한 로그인입니다."),
            Self::Linked => (
                CONFLICT,
                "linked",
                "이미 가입한 회원이라 이 로그인을 그 회원에 이었습니다. 다시 로그인해 주세요.",
            ),
            Self::OtherLeft => (
                CONFLICT,
                "other_left",
                "같은 분의 다른 계정이 탈퇴해 있습니다. 그 계정으로 로그인하면 돌아올 수 있고, 30일이 지나 지워진 뒤에는 이 계정으로 할 수 있습니다.",
            ),
            Self::Erasing => (
                CONFLICT,
                "erasing",
                "지난 정보를 지우기 시작해서 돌아올 수 없습니다. 다 지운 뒤에 새로 가입할 수 있습니다.",
            ),
            Self::SuspensionOver => (
                INVALID,
                "suspension_over",
                "정지가 끝나는 때가 이미 지났습니다.",
            ),
            Self::Leaving => (
                CONFLICT,
                "leaving",
                "탈퇴한 회원입니다. 본인확인을 하고 돌아올 수 있습니다.",
            ),
            Self::IdentityRefused => (
                INVALID,
                "identity_refused",
                "본인인증을 확인하지 못했습니다. 다시 인증해 주세요.",
            ),
            Self::IdentityMismatch => (
                INVALID,
                "identity_mismatch",
                "이 회원의 본인인증이 아닙니다.",
            ),
            Self::ReturnUrlRefused => (
                INVALID,
                "return_url_refused",
                "돌아갈 주소가 우리 화면이 아닙니다.",
            ),
            Self::NotVerified => (FORBIDDEN, "not_verified", "본인인증을 먼저 해 주세요."),
            Self::ConsentRequired => (FORBIDDEN, "consent_required", "필수 약관에 동의해 주세요."),
            Self::ConsentNotCurrent => (
                INVALID,
                "consent_not_current",
                "지금의 약관이 아닙니다. 약관을 다시 확인해 주세요.",
            ),
            Self::ConsentUnpublished => (
                StatusCode::SERVICE_UNAVAILABLE,
                "consent_unpublished",
                "아직 가입을 받지 않습니다.",
            ),
            Self::ConsentEndsByLeaving => (
                CONFLICT,
                "consent_ends_by_leaving",
                "이 동의는 탈퇴로만 끝납니다.",
            ),
            Self::NoSuchAction => (MISSING, "no_such_action", "그런 행동이 없습니다."),
            Self::TermsInvalid => (INVALID, "terms_invalid", "약관의 모양이 아닙니다."),
            Self::TermsConflict(why) => (CONFLICT, "terms_conflict", why),
            Self::TermsNotReady(why) => (INVALID, "terms_not_ready", why),
            Self::NoSuchDraft => (MISSING, "no_such_draft", "그런 초안이 없습니다."),
            Self::NoSuchTerms => (MISSING, "no_such_terms", "그런 약관이 없습니다."),
            Self::TooManyFailures => (
                TOO_MANY,
                "too_many_failures",
                "오늘은 더 확인할 수 없습니다. 내일 다시 해 주세요.",
            ),
            Self::StillAnswering => (
                TOO_MANY,
                "still_answering",
                "방금 한 신청을 확인하고 있습니다. 끝난 뒤 다시 해 주세요.",
            ),
            Self::NotRepresentative => (
                FORBIDDEN,
                "not_representative",
                "이 사무소의 대표만 할 수 있습니다.",
            ),
            Self::BrokersOnly => (
                FORBIDDEN,
                "brokers_only",
                "대표와 소속 공인중개사만 할 수 있습니다.",
            ),
            Self::RoleNotGiven => (INVALID, "role_not_given", "대표가 줄 수 없는 직위입니다."),
            Self::NoSuchMember => (
                MISSING,
                "no_such_member",
                "그런 회원이 없거나 탈퇴했습니다.",
            ),
            Self::NoSuchMembership => (
                MISSING,
                "no_such_membership",
                "그 회원은 그곳에 소속되어 있지 않습니다.",
            ),
            Self::NoSuchPaper => (MISSING, "no_such_paper", "가릴 수 있는 서류가 아닙니다."),
            Self::NoSuchDocument => (MISSING, "no_such_document", "그런 서류가 없습니다."),
            Self::PaperBusy => (
                CONFLICT,
                "paper_busy",
                "다른 직원이 지금 이 서류를 가리고 있거나 읽는 중입니다.",
            ),
            Self::BeingRead => (
                CONFLICT,
                "being_read",
                "이미 읽기를 기다리거나 읽는 중입니다.",
            ),
            Self::TooManyReadings => (
                TOO_MANY,
                "too_many_readings",
                "오늘은 더 다시 읽을 수 없습니다. 내일 다시 해 주세요.",
            ),
            Self::PaperBoxes => (
                INVALID,
                "paper_boxes",
                "상자가 서류의 쪽 안에 있지 않습니다.",
            ),
            Self::PaperUnpainted => (
                CONFLICT,
                "masking_waits",
                "주민등록번호를 아직 다 가리지 않은 서류가 있습니다. 먼저 가려 주세요.",
            ),
            Self::NoSuchTarget => (MISSING, "no_such_target", "그런 대상이 없습니다."),
            Self::NoSuchKind => (INVALID, "no_such_kind", "그런 종류가 없습니다."),
            Self::NoSuchNotification => (MISSING, "no_such_notification", "그런 알림이 없습니다."),
            Self::NoSuchInquiry => (
                MISSING,
                "no_such_inquiry",
                "그런 메일이 없거나 보관 기간이 지났습니다.",
            ),
            Self::EvidenceInvalid => (
                INVALID,
                "evidence_invalid",
                "근거를 1자에서 2000자로 적어 주세요.",
            ),
            Self::PlacementInvalid => (
                INVALID,
                "placement_invalid",
                "번호와 직위를 다시 확인해 주세요.",
            ),
            Self::ContactInvalid => (INVALID, "contact_invalid", "이메일이나 휴대폰 번호를 적어 주세요."),
            Self::EmailInvalid => (INVALID, "email_invalid", "이메일을 다시 확인해 주세요."),
            Self::PasswordWeak => (
                INVALID,
                "password_weak",
                "비밀번호는 영문과 숫자를 섞어 8자 이상으로 정해 주세요.",
            ),
            Self::PasswordCommon => (
                INVALID,
                "password_common",
                "많이 쓰이거나 서비스 이름으로 된 비밀번호라 남이 쉽게 맞힐 수 있어요. 다른 비밀번호로 정해 주세요.",
            ),
            Self::EmailTaken => (
                CONFLICT,
                "email_taken",
                "이 이메일로 만든 계정이 있습니다. 비밀번호를 알면 로그인하고, 모르면 문의해 주세요. 다른 이메일을 적어도 됩니다.",
            ),
            Self::PhotoEmpty => (INVALID, "empty", "빈 파일입니다."),
            Self::PhotoUnreadable => (INVALID, "unreadable", "읽을 수 없는 파일입니다."),
            Self::TooManyPages => (INVALID, "too_many_pages", "쪽이 너무 많아요."),
            Self::PhotoType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "photo_type",
                "JPEG·PNG·PDF 만 올릴 수 있습니다.",
            ),
            Self::DocumentKind => (INVALID, "kind", "올릴 수 있는 서류가 아닙니다."),
            Self::PaperStatement => (
                INVALID,
                "paper_statement",
                "진짜 서류이고 권한이 있음을 확인해야 받을 수 있습니다.",
            ),
            Self::DocumentListing => (INVALID, "listing", "내 매물이 아닙니다."),
            Self::TooManyUploads => (
                TOO_MANY,
                "too_many_uploads",
                "오늘은 더 올릴 수 없습니다. 내일 다시 해 주세요.",
            ),
            Self::UnknownInvite => (
                INVALID,
                "unknown_invite",
                "지금 쓰는 초대 코드가 아닙니다.",
            ),
            Self::InOtherKind => (
                CONFLICT,
                "in_other_kind",
                "중개사무소와 사업자에 함께 소속될 수 없습니다. 지금 소속에서 먼저 나가 주세요.",
            ),
            Self::OrganizationNotOpen => (
                CONFLICT,
                "organization_not_open",
                "영업 중인 곳이 아닙니다.",
            ),
            Self::MemberSuspended => (
                CONFLICT,
                "member_suspended",
                "이용이 정지되었거나 탈퇴한 회원입니다.",
            ),
            Self::ValuesInvalid => (
                INVALID,
                "values_invalid",
                "적은 값을 다시 확인해 주세요.",
            ),
            Self::CorporateNumberMissing => (
                INVALID,
                "corporate_number_missing",
                "사업자등록증의 법인등록번호 13자리를 적어 주세요.",
            ),
            Self::PaperNotTheirs => (INVALID, "paper_not_theirs", "올린 서류가 아닙니다."),
            Self::PapersNotReplaceable => (
                CONFLICT,
                "papers_not_replaceable",
                "서류를 바꿔 낼 수 있는 신청이 아닙니다.",
            ),
            Self::NoSuchClaim => (MISSING, "no_such_claim", "그런 신청이 없습니다."),
            Self::NoSuchBrokerage => (
                MISSING,
                "no_such_brokerage",
                "그런 중개사무소가 없습니다.",
            ),
            Self::ClaimNotWaiting => (
                CONFLICT,
                "not_waiting",
                "직원 확인을 기다리는 신청이 아닙니다.",
            ),
            Self::ClaimChanged => (
                CONFLICT,
                "changed",
                "그 사이 바뀌었습니다. 다시 열어 확인해 주세요.",
            ),
            Self::ClaimDecided => (CONFLICT, "already_decided", "이미 정해진 신청입니다."),
            Self::CertificateMissing => (
                INVALID,
                "certificate_missing",
                "국세청이 답하지 않은 신청은 등록증이 있어야 받을 수 있습니다.",
            ),
            Self::EndReasonMissing => (
                INVALID,
                "end_reason_missing",
                "앞 대표를 끝내는 까닭을 골라 주세요.",
            ),
            Self::DealsUnready => (
                CONFLICT,
                "deals_unready",
                "아직 준비하고 있습니다. 준비되면 여기에서 신청할 수 있습니다.",
            ),
            Self::NoticeChanged => (
                CONFLICT,
                "notice_changed",
                "수수료 안내가 바뀌었습니다. 새 안내를 확인하고 다시 보내 주세요.",
            ),
            Self::NoSuchDeal => (MISSING, "no_such_request", "그런 요청이 없습니다."),
            Self::DealEnded => (CONFLICT, "request_ended", "이미 끝난 요청입니다."),
            Self::NotOffered => (CONFLICT, "not_offered", "지금은 볼 수 없는 매물입니다."),
            Self::NotPublished => (
                CONFLICT,
                "not_published",
                "공개된 매물만 맡길 수 있습니다. 공개된 뒤에 다시 맡겨 주세요.",
            ),
            Self::AlreadyEntrusted => (
                CONFLICT,
                "already_entrusted",
                "다른 의뢰로 이미 맡긴 매물입니다.",
            ),
            Self::WrongStage => (
                CONFLICT,
                "wrong_stage",
                "의뢰의 지금 상태에서는 할 수 없는 일입니다.",
            ),
            Self::NotAsked => (
                CONFLICT,
                "not_asked",
                "회원이 중개를 맡긴 매물이 아닙니다.",
            ),
            Self::DirectOnly => (
                CONFLICT,
                "direct_only",
                "파는 분이 직접 연락만 받습니다.",
            ),
            Self::SellerNotConsented => (
                CONFLICT,
                "seller_not_consented",
                "매물을 올린 분이 번호를 넘기는 데 동의하지 않았습니다. 대화로 연락해 주세요.",
            ),
            Self::TooManySellers => (
                TOO_MANY,
                "too_many_sellers",
                "오늘 볼 수 있는 연락처를 모두 보았습니다. 내일 다시 볼 수 있고, 지금은 대화로 연락할 수 있습니다.",
            ),
            Self::CalledTooFew => (
                CONFLICT,
                "called_too_few",
                "서로 다른 날 세 번 전화한 뒤에 끝낼 수 있습니다.",
            ),
            Self::NoSuchConversation => (
                MISSING,
                "no_such_conversation",
                "그런 대화가 없습니다.",
            ),
            Self::NoSuchListing => (MISSING, "no_such_listing", "지금 볼 수 있는 매물이 아닙니다."),
            Self::OwnListing => (CONFLICT, "own_listing", "내가 올린 매물입니다."),
            Self::BrokerBeginsNone => (
                FORBIDDEN,
                "broker_begins_none",
                "중개사무소에서는 대화를 먼저 시작할 수 없습니다. 매물에 적힌 사무소 전화로 연락해 주세요.",
            ),
            Self::TooManyScreens => (
                TOO_MANY,
                "too_many_screens",
                "지금 이어진 화면이 많습니다. 새 글은 조금 늦게 보일 수 있습니다.",
            ),
            Self::TooManyConversations => (
                TOO_MANY,
                "too_many_conversations",
                "오늘 새로 시작할 수 있는 대화 200건을 모두 시작했습니다. 내일 다시 할 수 있고, 급하면 문의하기로 알려 주세요.",
            ),
            Self::MessageInvalid => (
                INVALID,
                "message_invalid",
                "글을 1자에서 5000자로 적어 주세요.",
            ),
            Self::TooManyPhotos => (
                INVALID,
                "too_many_photos",
                "사진은 한 번에 30장까지 보낼 수 있습니다.",
            ),
            Self::PhotoNotReady => (
                INVALID,
                "photo_not_ready",
                "보낼 수 없는 사진이 있습니다. 사진을 다시 올려 주세요.",
            ),
            Self::NotAPhoto => (
                INVALID,
                "not_a_photo",
                "사진으로 열리지 않는 파일입니다. JPG·PNG·WebP 사진을 골라 주세요.",
            ),
            Self::NoSuchPhoto => (MISSING, "no_such_photo", "그런 사진이 없습니다."),
            Self::MessageDiffers => (
                CONFLICT,
                "message_differs",
                "이미 다른 글을 보냈습니다. 새로 고쳐 확인해 주세요.",
            ),
            Self::NoSuchMessage => (MISSING, "no_such_message", "그런 글이 없습니다."),
            Self::UnsendTooLate => (
                CONFLICT,
                "unsend_too_late",
                "보낸 지 24시간이 지난 글은 지울 수 없습니다.",
            ),
            Self::OwnMessage => (INVALID, "own_message", "상대가 쓴 글만 신고할 수 있습니다."),
            Self::TooManyReports => (
                TOO_MANY,
                "too_many_reports",
                "오늘 신고할 수 있는 200건을 모두 신고했습니다. 급하면 문의하기로 알려 주세요.",
            ),
            Self::NoSuchReport => (MISSING, "no_such_report", "그런 신고가 없습니다."),
            Self::ReportDecided => (CONFLICT, "report_decided", "이미 결정한 신고입니다."),
            Self::ReportOfOwnMessage => (
                CONFLICT,
                "report_of_own_message",
                "내가 쓴 글이라 다른 직원이 결정해야 합니다.",
            ),
            Self::ListingNotShown => (
                INVALID,
                "listing_not_shown",
                "우리 매물이 아니거나 상대가 지금 볼 수 없는 매물입니다.",
            ),
            Self::VisitInvalid => (
                INVALID,
                "visit_invalid",
                "만날 때는 지금부터 1년 안으로, 만날 곳은 200자 안으로 적어 주세요.",
            ),
            Self::NoSuchVisit => (MISSING, "no_such_visit", "그런 약속이 없습니다."),
            Self::VisitOver => (
                CONFLICT,
                "visit_over",
                "취소되었거나 바뀌었거나 시간이 지난 약속입니다. 새로 고쳐 확인해 주세요.",
            ),
            Self::OwnVisit => (INVALID, "own_visit", "상대의 답을 기다리는 약속입니다."),
            Self::ConversationClosed => (CONFLICT, "conversation_closed", "닫힌 대화입니다."),
            Self::ConversationBlocked => (
                CONFLICT,
                "conversation_blocked",
                "차단되어 글을 보낼 수 없습니다.",
            ),
            Self::ConversationPaused => (
                CONFLICT,
                "conversation_paused",
                "상대가 지금 답할 수 없어 글을 보낼 수 없습니다.",
            ),
            Self::BadIdempotencyKey => (
                StatusCode::BAD_REQUEST,
                "bad_idempotency_key",
                "Idempotency-Key 에 UUID 를 보내 주세요.",
            ),
            Self::VersionUnnamed => (
                StatusCode::PRECONDITION_REQUIRED,
                "version_unnamed",
                "어느 판을 고치는지 적지 않았습니다.",
            ),
            Self::VersionChanged => (
                StatusCode::PRECONDITION_FAILED,
                "version_changed",
                "그 사이 바뀌었습니다. 다시 열어 확인해 주세요.",
            ),
        }
    }
}

impl From<JoinRefusal> for Reason {
    fn from(refusal: JoinRefusal) -> Self {
        match refusal {
            JoinRefusal::NotActing => Self::MemberSuspended,
            JoinRefusal::NotOpen => Self::OrganizationNotOpen,
            JoinRefusal::InOtherKind => Self::InOtherKind,
        }
    }
}

impl Refused for Reason {
    fn status(&self) -> StatusCode {
        self.told().0
    }

    fn code(&self) -> &'static str {
        self.told().1
    }

    fn detail(&self) -> Cow<'static, str> {
        self.told().2.into()
    }
}

impl Refused for Turned {
    fn status(&self) -> StatusCode {
        match self {
            Self::Gone => StatusCode::NOT_FOUND,
            Self::Refused => StatusCode::FORBIDDEN,
            // Not 401: that is the caller's own secret.
            Self::Wrong => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Locked => StatusCode::LOCKED,
            Self::Resting | Self::RestingToday => StatusCode::TOO_MANY_REQUESTS,
            Self::NotOpen => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::Gone => "gone",
            Self::Refused => "refused",
            Self::Wrong => "wrong",
            Self::Locked => "locked",
            Self::Resting => "resting",
            Self::RestingToday => "resting_today",
            Self::NotOpen => "not_open",
        }
    }

    fn detail(&self) -> Cow<'static, str> {
        match self {
            Self::Gone => "로그인 요청이 끝났습니다. 처음부터 다시 해 주세요.",
            Self::Refused => "여기서 로그인할 수 없습니다.",
            Self::Wrong => "로그인을 확인하지 못했습니다.",
            Self::Locked => "관리자가 잠근 계정입니다.",
            Self::Resting => "이 이메일로 비밀번호가 여러 번 틀려 잠깐 쉽니다. 1분 뒤 다시 해 주세요.",
            Self::RestingToday => {
                "이 이메일로 비밀번호가 너무 여러 번 틀렸습니다. 비밀번호를 다시 정하면 바로 들어올 수 있습니다."
            }
            Self::NotOpen => "아직 가입을 받지 않습니다.",
        }
        .into()
    }
}

impl From<PersonalReadError> for Problem {
    fn from(error: PersonalReadError) -> Self {
        match error {
            PersonalReadError::Store(error) => error.into(),
            PersonalReadError::Audit(error) => Self::unavailable(
                anyhow::Error::new(error).context("the audit event could not be written"),
            ),
            PersonalReadError::Vault(error) => Self::unavailable(error.context("the vault")),
            PersonalReadError::Directory(error) => {
                Self::unavailable(error.context("the sign-in directory"))
            }
            PersonalReadError::Ledger(error) => Self::unavailable(error),
        }
    }
}
