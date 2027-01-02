//! Why the service refuses: the code a caller tells it by, and what the person is told.

use std::borrow::Cow;

use axum::http::StatusCode;
use chrono::{DateTime, FixedOffset, Utc};
use service_shell::{Refused, Violation};

use crate::listing::rules;

/// Why a request is refused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Reason {
    /// There is no such listing, or it is not one the caller sees.
    NoSuchListing,
    /// There is no such report, or it has its decision.
    NoSuchReport,
    /// What is a member's alone was asked by one who is none, or may not act.
    NotAMember,
    /// The caller is not of the organization they name.
    NotTheirOrganization,
    /// The caller is of the organization and is not its representative.
    NotItsRepresentative,
    /// The caller is of the office and may not do what its 대표 and brokers do: a 중개보조원.
    BrokersOnly,
    /// A hand-over that names neither whose listings nor which, or both, or too many.
    BadHandOver,
    /// The one to take the listings over is not of the organization.
    TakerElsewhere,
    /// The one to take the listings over is a 중개보조원.
    TakerAnAssistant,
    /// The one to take the listings over may not act.
    TakerSuspended,
    /// A day to be asked again that is today or before, or further off than these days.
    BadAskDay(i32),
    /// The fields are not a listing's, and where.
    BadFields(Vec<Violation>),
    /// What an office must advertise ([`crate::fields::Contract::missing`]) is not said, and where.
    Missing(Vec<Violation>),
    /// A maker's name for a new listing that is empty or too long.
    BadIdempotencyKey,
    /// A write that names no version.
    VersionUnnamed,
    /// The version it names is no longer the newest.
    VersionChanged,
    /// What staff decide on changed since they read it.
    CaseChanged,
    /// [`rules`]' word.
    Rule(rules::Refusal),
    /// Staff opened no title deed of the listing in this review.
    TitleDeedUnopened,
    /// An owner of the title deed is neither the lister nor by papers of their own.
    OwnerUncovered,
    /// A paper of the listing is not painted yet.
    PaperUnpainted,
    /// A decision without the reason or the note it needs, or with one too long; and which.
    BadDecision(&'static str),
    /// A report the contract has no such reason or decision for.
    BadReport(&'static str),
    /// A decision that restricts no one now.
    NotRestricting,
    /// A member's report of their own listing.
    OwnListing,
    /// The member's report of the listing still waits.
    ReportWaits,
    /// More reports than one member files in a day.
    TooManyReports,
    /// A filter that does not read, and why.
    BadFilter(String),
    /// Whose place a parcel number is was not answered in time.
    LandUntold,
    /// A tile outside the map.
    NoSuchTile,
    /// A photo's type or size the contract does not take; what it takes.
    BadPhoto(&'static str, String),
    /// More photos than one member uploads in a day.
    TooManyPhotos(i64),
    /// Photos that are neither the caller's uploads nor the listing's; their places in it, from 1.
    PhotosNotReady(Vec<i64>),
    /// The owner's listing is not out.
    NotOut,
    /// A reviewer looks at it, or at a change of it, still.
    StillInReview,
    /// Its owner is changing it and has not given the change out.
    BeingChanged,
    /// A reviewer sent it, or a change of it, back to its owner.
    SentBack,
    /// The request to sell is over, or waits for its member to agree again.
    RequestEnded,
    /// The request to sell is of another listing, or its member answers for this one no longer.
    NotTheSellers,
    /// A contract that ends before it starts, starts after today or is over already.
    BadContract,
    /// Only an office shares a listing with the platform's brokerage.
    NotAnOffices,
    /// The platform's brokerage has the listing itself.
    TheBrokerages,
    /// A listing no one else may see is shared with no one.
    KeptPrivate,
    /// The listing is not out.
    NotShown,
    /// A buyer is proposed what is for sale.
    NotForSale,
    /// The listing's office was told of no such buyer.
    NoSuchLead,
    /// The buyer looks no more.
    LeadOver,
    /// The upload was not put, or is gone.
    NoSuchUpload,
    /// The upload is not what its PUT signed.
    UploadUnlike,
    /// The erasure run is deleting the same photo, which no one had any more.
    PhotoLeaving,
}

impl From<rules::Refusal> for Reason {
    fn from(refusal: rules::Refusal) -> Self {
        Self::Rule(refusal)
    }
}

impl From<rules::Refusal> for service_shell::Problem {
    fn from(refusal: rules::Refusal) -> Self {
        Reason::Rule(refusal).into()
    }
}

impl Reason {
    /// Refuses when something is `missing` of what an office must advertise.
    ///
    /// # Errors
    /// Something is.
    pub fn unless_said(missing: Vec<Violation>) -> Result<(), Self> {
        if missing.is_empty() {
            Ok(())
        } else {
            Err(Self::Missing(missing))
        }
    }

    #[allow(clippy::too_many_lines)] // One table of codes and words.
    fn told(&self) -> (StatusCode, &'static str, Cow<'static, str>) {
        use StatusCode as S;
        let (status, code, detail) = match self {
            Self::NoSuchListing => (
                S::NOT_FOUND,
                "no_such_listing",
                "매물이 없거나 볼 수 없습니다.",
            ),
            Self::NoSuchReport => (
                S::NOT_FOUND,
                "no_such_report",
                "신고가 없거나 이미 결정했습니다.",
            ),
            Self::NotAMember => (
                S::FORBIDDEN,
                "not_a_member",
                "가입한 회원만 할 수 있습니다.",
            ),
            Self::NotTheirOrganization => (
                S::FORBIDDEN,
                "not_their_organization",
                "이 사무소나 사업자에 속해 있지 않습니다.",
            ),
            Self::NotItsRepresentative => (
                S::FORBIDDEN,
                "not_its_representative",
                "대표만 할 수 있습니다. 대표에게 부탁해 주세요.",
            ),
            Self::BrokersOnly => (
                S::FORBIDDEN,
                "brokers_only",
                "대표와 소속 공인중개사만 할 수 있습니다. 사무소의 대표나 소속 공인중개사에게 부탁해 주세요.",
            ),
            Self::BadHandOver => (
                S::UNPROCESSABLE_ENTITY,
                "bad_hand_over",
                "누구의 매물을 모두 넘길지, 어느 매물을 넘길지 가운데 하나만 골라 주세요. 매물은 한 번에 500개까지 고를 수 있습니다.",
            ),
            Self::TakerElsewhere => (
                S::CONFLICT,
                "taker_elsewhere",
                "받을 분이 지금 이 사무소나 사업자에 속해 있지 않습니다. 먼저 구성원으로 초대하거나 다른 분을 골라 주세요.",
            ),
            Self::TakerAnAssistant => (
                S::CONFLICT,
                "taker_an_assistant",
                "중개보조원은 매물을 담당할 수 없습니다. 대표나 소속 공인중개사를 골라 주세요.",
            ),
            Self::TakerSuspended => (
                S::CONFLICT,
                "taker_suspended",
                "받을 분의 이용이 정지되어 있습니다. 다른 분을 골라 주세요.",
            ),
            Self::BadFields(_) => (
                S::UNPROCESSABLE_ENTITY,
                "bad_fields",
                "매물에 적은 값을 확인해 주세요.",
            ),
            Self::Missing(_) => (
                S::UNPROCESSABLE_ENTITY,
                "missing",
                "중개 매물에 꼭 적어야 하는 것이 빠졌습니다. 매물에 적으면 할 수 있습니다.",
            ),
            Self::BadIdempotencyKey => (
                S::BAD_REQUEST,
                "bad_idempotency_key",
                "Idempotency-Key 는 1자에서 200자까지입니다.",
            ),
            Self::VersionUnnamed => (
                S::PRECONDITION_REQUIRED,
                "version_unnamed",
                "어느 판을 고치는지 적지 않았습니다.",
            ),
            Self::VersionChanged => (
                S::PRECONDITION_FAILED,
                "version_changed",
                "그 사이 매물이 바뀌었습니다. 다시 열어 확인해 주세요.",
            ),
            Self::CaseChanged => (
                S::CONFLICT,
                "case_changed",
                "보고 있는 동안 내용이 바뀌었습니다. 다시 열어 확인해 주세요.",
            ),
            Self::Rule(refusal) => return ruled(*refusal),
            Self::TitleDeedUnopened => (
                S::CONFLICT,
                "title_deed_unopened",
                "이번 심사에서 등기부를 열어 보지 않았습니다.",
            ),
            Self::OwnerUncovered => (
                S::CONFLICT,
                "owner_uncovered",
                "등기부의 소유자마다 본인이거나 위임장과 인감증명서가 있어야 합니다.",
            ),
            Self::PaperUnpainted => (
                S::CONFLICT,
                "paper_unpainted",
                "아직 가리지 않은 서류가 있습니다.",
            ),
            Self::BadDecision(detail) => (S::UNPROCESSABLE_ENTITY, "bad_decision", *detail),
            Self::BadReport(detail) => (S::UNPROCESSABLE_ENTITY, "bad_report", *detail),
            Self::NotRestricting => (
                S::CONFLICT,
                "not_restricting",
                "이미 풀었거나 기간이 끝난 제한입니다.",
            ),
            Self::OwnListing => (S::FORBIDDEN, "own_listing", "내 매물은 신고할 수 없습니다."),
            Self::ReportWaits => (
                S::CONFLICT,
                "report_waits",
                "이 매물에 낸 신고를 아직 확인하고 있습니다.",
            ),
            Self::TooManyReports => (
                S::TOO_MANY_REQUESTS,
                "too_many_reports",
                "오늘은 신고를 더 받을 수 없습니다. 내일 다시 해 주세요.",
            ),
            Self::BadFilter(detail) => {
                return (S::BAD_REQUEST, "bad_filter", detail.clone().into())
            }
            Self::LandUntold => (
                S::SERVICE_UNAVAILABLE,
                "land_untold",
                "지금은 땅의 번호를 확인하지 못합니다. 잠시 뒤에 다시 해 주세요.",
            ),
            Self::NoSuchTile => (S::NOT_FOUND, "no_such_tile", "그런 지도 칸이 없습니다."),
            Self::BadPhoto(code, detail) => {
                return (S::UNPROCESSABLE_ENTITY, *code, detail.clone().into())
            }
            Self::TooManyPhotos(most) => {
                return (
                    S::TOO_MANY_REQUESTS,
                    "photos_a_day",
                    format!("사진은 하루에 {most}장까지 올릴 수 있습니다.").into(),
                )
            }
            Self::PhotosNotReady(places) => {
                let places: Vec<String> = places.iter().map(i64::to_string).collect();
                let places = places.join(", ");
                return (
                    S::UNPROCESSABLE_ENTITY,
                    "photo_not_ready",
                    format!("{places}번째 사진을 쓸 수 없습니다. 지우고 다시 올려 주세요.").into(),
                );
            }
            Self::NotOut => (
                S::CONFLICT,
                "not_published",
                "공개되어 있지 않은 매물입니다. 파는 분이 매물을 공개하면 맡을 수 있습니다.",
            ),
            Self::StillInReview => (
                S::CONFLICT,
                "in_review",
                "직원이 매물을 확인하고 있습니다. 확인이 끝나면 맡을 수 있습니다.",
            ),
            Self::BeingChanged => (
                S::CONFLICT,
                "being_changed",
                "파는 분이 고치던 내용이 있습니다. 파는 분이 마저 저장하거나 지우면 맡을 수 있습니다.",
            ),
            Self::SentBack => (
                S::CONFLICT,
                "sent_back",
                "직원이 돌려보낸 매물입니다. 파는 분이 고칠 곳을 고치면 맡을 수 있습니다.",
            ),
            Self::RequestEnded => (
                S::CONFLICT,
                "request_ended",
                "끝났거나 회원이 다시 동의해야 하는 의뢰입니다. 의뢰를 다시 열어 확인해 주세요.",
            ),
            Self::NotTheSellers => (
                S::CONFLICT,
                "not_the_sellers",
                "의뢰한 분이 지금 이 매물을 맡고 있지 않습니다. 의뢰에 적힌 매물인지 확인해 주세요.",
            ),
            Self::BadContract => (
                S::UNPROCESSABLE_ENTITY,
                "bad_contract",
                "계약의 시작일은 오늘이나 그 전, 끝나는 날은 오늘이나 그 뒤여야 합니다.",
            ),
            Self::NotAnOffices => (
                S::CONFLICT,
                "not_an_offices",
                "공동중개는 중개사무소의 매물만 할 수 있습니다.",
            ),
            Self::TheBrokerages => (
                S::CONFLICT,
                "the_brokerages",
                "공동중개의 상대인 중개법인이 맡은 매물입니다.",
            ),
            Self::KeptPrivate => (
                S::CONFLICT,
                "kept_private",
                "비공개 매물은 공동중개할 수 없습니다. 공개 범위를 바꾼 뒤에 다시 해 주세요.",
            ),
            Self::BadAskDay(most) => {
                return (
                    S::UNPROCESSABLE_ENTITY,
                    "bad_ask_day",
                    format!("내일부터 {most}일 뒤까지의 날을 골라 주세요.").into(),
                )
            }
            Self::NotShown => (
                S::CONFLICT,
                "not_published",
                "공개된 매물만 할 수 있습니다. 매물을 공개한 뒤에 다시 해 주세요.",
            ),
            Self::NotForSale => (
                S::CONFLICT,
                "not_for_sale",
                "살 곳을 찾는 분입니다. 매매 매물을 골라 주세요.",
            ),
            Self::NoSuchLead => (
                S::NOT_FOUND,
                "no_such_lead",
                "이 매물의 사무소가 받은 의뢰가 아닙니다.",
            ),
            Self::LeadOver => (
                S::CONFLICT,
                "request_ended",
                "끝난 의뢰입니다. 제안을 받지 않습니다.",
            ),
            Self::NoSuchUpload => (
                S::NOT_FOUND,
                "no_such_upload",
                "올린 사진을 찾지 못했습니다. 다시 올려 주세요.",
            ),
            Self::UploadUnlike => (
                S::UNPROCESSABLE_ENTITY,
                "upload_unlike",
                "올린 사진이 처음 고른 파일과 다릅니다. 다시 올려 주세요.",
            ),
            Self::PhotoLeaving => (
                S::CONFLICT,
                "photo_leaving",
                "전에 쓰던 같은 사진을 지우는 중입니다. 몇 분 뒤에 다시 올려 주세요.",
            ),
        };
        (status, code, detail.into())
    }
}

fn ruled(refusal: rules::Refusal) -> (StatusCode, &'static str, Cow<'static, str>) {
    use rules::Refusal;
    use StatusCode as S;
    let (status, code, detail) = match refusal {
        Refusal::NotTheirs => (S::FORBIDDEN, "not_theirs", "이 일을 할 수 없는 분입니다."),
        Refusal::TakenDown => (S::CONFLICT, "taken_down", "신고로 내려간 매물입니다."),
        Refusal::NoSuchStep(..) => (
            S::CONFLICT,
            "no_such_step",
            "지금 이 매물에는 할 수 없는 일입니다. 다시 열어 확인해 주세요.",
        ),
        Refusal::OrganizationNotOpen => (
            S::FORBIDDEN,
            "organization_not_open",
            "사무소나 사업자가 영업 중이 아니거나, 사무소에 매물을 담당할 대표나 소속 공인중개사가 없어 매물을 올릴 수 없습니다.",
        ),
        Refusal::ListerSuspended => (
            S::FORBIDDEN,
            "lister_suspended",
            "매물을 올린 분의 이용이 정지되어 있습니다.",
        ),
        Refusal::Restricted(until) => {
            return (
                S::FORBIDDEN,
                "posting_restricted",
                format!("{}까지 매물을 올릴 수 없습니다.", korean_time(until)).into(),
            )
        }
    };
    (status, code, detail.into())
}

/// `at` as a person in Korea reads it.
fn korean_time(at: DateTime<Utc>) -> String {
    let korea = FixedOffset::east_opt(9 * 3600).map(|korea| at.with_timezone(&korea).naive_local());
    korea
        .unwrap_or_else(|| at.naive_utc())
        .format("%Y년 %-m월 %-d일 %-H시")
        .to_string()
}

impl Refused for Reason {
    fn code(&self) -> &'static str {
        self.told().1
    }

    fn status(&self) -> StatusCode {
        self.told().0
    }

    fn detail(&self) -> Cow<'static, str> {
        self.told().2
    }

    fn violations(&self) -> Vec<Violation> {
        match self {
            Self::BadFields(violations) | Self::Missing(violations) => violations.clone(),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone as _, Utc};
    use service_shell::Refused as _;

    use super::Reason;
    use crate::listing::rules::Refusal;

    #[test]
    fn a_restriction_says_until_when_in_korea() -> Result<(), &'static str> {
        let until = Utc
            .with_ymd_and_hms(2026, 12, 31, 15, 30, 0)
            .single()
            .ok_or("no such time")?;
        let refused = Reason::Rule(Refusal::Restricted(until));
        assert_eq!(refused.code(), "posting_restricted");
        assert_eq!(
            refused.detail(),
            "2027년 1월 1일 0시까지 매물을 올릴 수 없습니다."
        );
        Ok(())
    }
}
