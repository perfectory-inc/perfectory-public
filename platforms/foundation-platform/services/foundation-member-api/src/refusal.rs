//! Every refusal of the service, its status and its word: the one place they are chosen.

use std::borrow::Cow;

use axum::http::StatusCode;
use service_shell::{Problem, Refused, Violation};

use crate::{business::BusinessRefusal, office::Refusal, sign_in::Turned, PersonalReadError};

/// Why a request the door let in is refused, where a claim ([`Refusal`], [`BusinessRefusal`]) or a sign-in ([`Turned`])
/// does not say it itself.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reason {
    /// The sign-in has no member who may act now: the word of a member's door, for a route that lets anyone signed in.
    NotAMember,
    /// The sign-in has a member already.
    AlreadyMember,
    /// Another member holds the verification: the sign-in's logins are theirs now.
    Linked,
    /// The member who holds the verification left, and what they kept is not erased yet.
    Leaving,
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
    /// The member's claims were refused too often in the last day.
    TooManyFailures,
    /// Another claim of the member's is being answered.
    StillAnswering,
    /// The office is in the live register and not in the roster yet.
    OfficeNotInRoster,
    /// The caller does not represent the office.
    NotRepresentative,
    /// Not a role a representative gives.
    RoleNotGiven,
    /// No such member, or they left.
    NoSuchMember,
    /// No such office.
    NoSuchBrokerage,
    /// No such business.
    NoSuchBusiness,
    /// The member holds no place there.
    NoSuchMembership,
    /// No claim of that id waits for staff.
    NoSuchRequest,
    /// No such paper, or none that can be painted now.
    NoSuchPaper,
    /// No such document, or its member left.
    NoSuchDocument,
    /// Another staff member is painting the paper.
    PaperBusy,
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
    PhoneInvalid,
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
    /// The document names no listing of the member's.
    DocumentListing,
    /// The member uploaded as many as they may in a day.
    TooManyUploads,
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
            Self::Leaving => (
                CONFLICT,
                "leaving",
                "탈퇴한 회원입니다. 지난 정보를 모두 지운 뒤에 다시 가입할 수 있습니다.",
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
            Self::OfficeNotInRoster => (
                CONFLICT,
                "office_not_in_roster",
                "아직 명부에 오르지 않은 사무소입니다. 하루 이틀 뒤 다시 해 주세요.",
            ),
            Self::NotRepresentative => (
                FORBIDDEN,
                "not_representative",
                "이 사무소의 대표만 할 수 있습니다.",
            ),
            Self::RoleNotGiven => (INVALID, "role_not_given", "대표가 줄 수 없는 직위입니다."),
            Self::NoSuchMember => (
                MISSING,
                "no_such_member",
                "그런 회원이 없거나 탈퇴했습니다.",
            ),
            Self::NoSuchBrokerage => (MISSING, "no_such_brokerage", "그런 중개사무소가 없습니다."),
            Self::NoSuchBusiness => (MISSING, "no_such_business", "그런 사업자가 없습니다."),
            Self::NoSuchMembership => (
                MISSING,
                "no_such_membership",
                "그 회원은 그곳에 소속되어 있지 않습니다.",
            ),
            Self::NoSuchRequest => (
                MISSING,
                "no_such_request",
                "직원 확인을 기다리는 신청이 아닙니다.",
            ),
            Self::NoSuchPaper => (MISSING, "no_such_paper", "가릴 수 있는 서류가 아닙니다."),
            Self::NoSuchDocument => (MISSING, "no_such_document", "그런 서류가 없습니다."),
            Self::PaperBusy => (
                CONFLICT,
                "paper_busy",
                "다른 직원이 지금 이 서류를 가리고 있습니다.",
            ),
            Self::PaperBoxes => (
                INVALID,
                "paper_boxes",
                "상자가 서류의 쪽 안에 있지 않습니다.",
            ),
            Self::PaperUnpainted => (
                CONFLICT,
                "paper_unpainted",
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
            Self::PhoneInvalid => (INVALID, "phone_invalid", "전화번호에 숫자가 없습니다."),
            Self::PhotoEmpty => (INVALID, "empty", "빈 파일입니다."),
            Self::PhotoUnreadable => (INVALID, "unreadable", "읽을 수 없는 파일입니다."),
            Self::TooManyPages => (INVALID, "too_many_pages", "쪽이 너무 많아요."),
            Self::PhotoType => (
                StatusCode::UNSUPPORTED_MEDIA_TYPE,
                "photo_type",
                "JPEG·PNG·PDF 만 올릴 수 있습니다.",
            ),
            Self::DocumentKind => (INVALID, "kind", "올릴 수 있는 서류가 아닙니다."),
            Self::DocumentListing => (INVALID, "listing", "내 매물이 아닙니다."),
            Self::TooManyUploads => (
                TOO_MANY,
                "too_many_uploads",
                "오늘은 더 올릴 수 없습니다. 내일 다시 해 주세요.",
            ),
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

impl Refused for Refusal {
    fn status(&self) -> StatusCode {
        StatusCode::UNPROCESSABLE_ENTITY
    }

    fn code(&self) -> &'static str {
        self.outcome()
    }

    fn detail(&self) -> Cow<'static, str> {
        match self {
            Self::Invalid => "등록번호와 이름을 다시 확인해 주세요.",
            Self::NameMismatch => {
                "적은 이름이 본인인증한 이름과 다릅니다. 이름을 바꿨으면 본인인증을 다시 해 주세요."
            }
            Self::NoMatch(_) => "명부의 그 사무소에 본인인증한 이름이 없습니다.",
            Self::OfficeNotOpen => "명부에 영업중인 사무소가 아닙니다.",
            Self::NotRepresentative => {
                "명부에 대표로 올라 있지 않습니다. 대표에게 초대 코드를 받아 주세요."
            }
            Self::UnknownInvite => "지금 쓰는 초대 코드가 아닙니다.",
            Self::InBusiness => "사업자에 소속된 회원은 사무소에 들 수 없습니다.",
        }
        .into()
    }
}

impl Refused for BusinessRefusal {
    fn status(&self) -> StatusCode {
        StatusCode::UNPROCESSABLE_ENTITY
    }

    fn code(&self) -> &'static str {
        self.outcome()
    }

    fn detail(&self) -> Cow<'static, str> {
        match self {
            Self::Invalid => "사업자번호·개업일·상호·주소·대표자명을 다시 확인해 주세요.",
            Self::NameMismatch => {
                "적은 대표자명이 본인인증한 이름과 다릅니다. 대표가 아니면 담당자로 신청하고, 이름을 바꿨으면 본인인증을 다시 해 주세요."
            }
            Self::NoMatch(_) => "국세청 기록과 맞지 않습니다. 등록증에 적힌 그대로 적어 주세요.",
            Self::AnotherCertificate => "올린 등록증의 사업자번호가 적은 번호와 다릅니다.",
            Self::Suspended => "휴업 중인 사업자입니다.",
            Self::Closed => "폐업한 사업자입니다.",
            Self::InOffice => "중개사무소에 소속된 회원은 사업자로 인증할 수 없습니다.",
        }
        .into()
    }

    fn violations(&self) -> Vec<Violation> {
        let Self::NoMatch(fields) = self else {
            return Vec::new();
        };
        let several = fields.contains(&"business_no");
        fields
            .iter()
            .map(|field| Violation {
                field: (*field).to_owned(),
                detail: if several {
                    "번호·개업일·대표자명 가운데 하나가 국세청 기록과 다릅니다."
                } else {
                    "국세청 기록과 다릅니다."
                }
                .to_owned(),
            })
            .collect()
    }
}

impl Refused for Turned {
    fn status(&self) -> StatusCode {
        match self {
            Self::Gone => StatusCode::NOT_FOUND,
            Self::Refused | Self::Left => StatusCode::FORBIDDEN,
            // Not 401: that is the caller's own secret.
            Self::Wrong | Self::NeedsEmail => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Locked => StatusCode::LOCKED,
            Self::Resting => StatusCode::TOO_MANY_REQUESTS,
        }
    }

    fn code(&self) -> &'static str {
        match self {
            Self::Gone => "gone",
            Self::Refused => "refused",
            Self::Wrong => "wrong",
            Self::Locked => "locked",
            Self::Resting => "resting",
            Self::Left => "left",
            Self::NeedsEmail => "needs_email",
        }
    }

    fn detail(&self) -> Cow<'static, str> {
        match self {
            Self::Gone => "로그인 요청이 끝났습니다. 처음부터 다시 해 주세요.",
            Self::Refused => "여기서 로그인할 수 없습니다.",
            Self::Wrong => "로그인을 확인하지 못했습니다.",
            Self::Locked => "관리자가 잠근 계정입니다.",
            Self::Resting => "비밀번호를 여러 번 틀려 잠깐 쉽니다. 1분 뒤 다시 해 주세요.",
            Self::Left => "탈퇴한 계정입니다. 지난 정보를 모두 지운 뒤에 다시 가입할 수 있습니다.",
            Self::NeedsEmail => "로그인한 곳이 이메일을 주지 않아 가입할 수 없습니다.",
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
        }
    }
}
