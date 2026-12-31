//! A member's claim to be of an organization, and what it comes to.

pub(crate) mod attempt;
mod compare;
pub mod decide;
pub mod file;
pub mod http;
pub(crate) mod office;
pub mod rules;
mod staff;
pub mod store;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::{document, papers::Takes};

/// 신청하는 사람. `brokerage_representative` 중개사무소의 대표, `business_representative` 사업자의 대표, `business_agent` 사업자의 대표를 대신하는 직원.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Claimant {
    /// 중개사무소의 대표.
    BrokerageRepresentative,
    /// 사업자의 대표.
    BusinessRepresentative,
    /// 사업자의 대표를 대신하는 직원.
    BusinessAgent,
}

/// 신청에 내는 서류 하나.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema)]
pub struct PaperAsked {
    /// 갈래.
    pub kind: document::Kind,
    /// 없으면 신청하지 못한다. false 면 내지 않고 값을 직접 적어도 된다.
    pub required: bool,
    /// 올리는 날부터 이 달수 안에 뗀 것이어야 한다. 정해 둔 것이 없으면 null.
    #[schema(required = true)]
    pub issued_within_months: Option<u32>,
}

/// 신청하는 사람마다 내는 서류.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ClaimantPapers {
    /// 신청하는 사람.
    pub claimant: Claimant,
    /// 내는 서류들. 빈 배열이면 서류 없이 등록번호와 이름으로 신청한다.
    pub papers: Vec<PaperAsked>,
}

/// 사업자나 중개사무소를 인증하는 신청에 내는 서류.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ClaimPapers {
    /// 신청하는 사람마다.
    pub by_claimant: Vec<ClaimantPapers>,
    /// 파일 하나의 가장 큰 크기.
    pub max_bytes: usize,
    /// 받는 파일의 `Content-Type` 들.
    pub media_types: Vec<String>,
}

impl ClaimPapers {
    /// What every claim is asked for, in files as `takes` says.
    #[must_use]
    pub fn asked(takes: &Takes) -> Self {
        Self {
            by_claimant: [
                Claimant::BrokerageRepresentative,
                Claimant::BusinessRepresentative,
                Claimant::BusinessAgent,
            ]
            .map(|claimant| ClaimantPapers {
                claimant,
                papers: rules::papers(claimant).to_vec(),
            })
            .into(),
            max_bytes: takes.max_bytes,
            media_types: takes.media_types.clone(),
        }
    }
}

/// 신청의 상태. 회원에게는 이 넷만 보인다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = ClaimState)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// 저절로 정해지기를 기다린다. 사업자는 국세청이 맞다고 했고 주소를 장소로 놓는 중이거나(몇 분) 국세청이 아직 답하지 않아 다시 묻는 중이고(`tax_office_silent`), 중개사무소는 아직 명부에 없는 번호라 명부에 오르기를 기다린다(하루 이틀, 길어야 30일).
    Checking,
    /// 직원이 서류를 본다.
    Waiting,
    /// 소속이 됐다.
    Joined,
    /// 받지 않았다. 다음에 할 일은 `next_step`.
    Refused,
}

/// 받지 않은 신청에 대해 회원이 다음에 할 일. 화면의 글과 단추가 이것 하나로 정해진다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[schema(as = ClaimNextStep)]
#[serde(rename_all = "snake_case")]
pub enum NextStep {
    /// 등록증을 다시 찍어 올린다.
    RetakeCertificate,
    /// 신청한 사업자의 등록증을 올린다.
    UseItsCertificate,
    /// 위임장만 다시 올린다.
    ReplacePowerOfAttorney,
    /// 인감증명서만 다시 올린다.
    ReplaceSealCertificate,
    /// 중개사무소로 신청한다.
    ClaimBrokerage,
    /// 적은 값을 등록증과 맞춰 본다.
    CheckValues,
    /// 대표 이름이 모두 나온 등록증을 올린다.
    ShowAllRepresentatives,
    /// 사무소의 대표에게 초대 링크를 받는다.
    AskForInvite,
    /// 영업을 다시 시작한 뒤에 신청한다.
    WaitUntilOpen,
    /// 본점 사업자등록번호로 신청한다.
    ClaimHeadOffice,
    /// 이름을 맞춰 보고, 이름을 바꿨으면 본인인증을 다시 한다.
    VerifyAgain,
    /// 지금 있는 소속에서 먼저 나간다.
    LeaveFirst,
    /// 문의한다. 까닭은 말하지 않는다.
    ContactUs,
}

/// 신청을 받지 않은 까닭. 직원에게만 보인다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = ClaimRefusalReason)]
#[serde(rename_all = "snake_case")]
pub enum RefusalReason {
    /// 등록증이 흐려 읽을 수 없다.
    CertificateUnreadable,
    /// 다른 사업자의 등록증이다.
    AnotherCertificate,
    /// 위임장이 맞지 않다.
    PowerOfAttorneyWrong,
    /// 인감증명서가 맞지 않다.
    SealCertificateWrong,
    /// 중개사무소다.
    BrokerOffice,
    /// 국세청이나 명부의 값과 다르다.
    ValuesDiffer,
    /// 등록증에 공동대표의 이름이 다 없다.
    RepresentativesNotShown,
    /// 명부가 그 사람을 대표로 두지 않는다.
    NotRepresentative,
    /// 휴업·업무정지·폐업이다.
    NotOpen,
    /// 본점 번호로 합쳐지며 닫힌 번호다(사업자단위과세 전환). 사업은 본점 번호로 계속한다.
    HeadOfficeNumber,
    /// 적은 대표자 이름이 본인인증한 이름과 다르다.
    NameDiffers,
    /// 다른 갈래의 조직에 소속이 있다.
    InOtherKind,
    /// 다른 대표가 맞다.
    OtherRepresentative,
    /// 남의 이름이나 서류로 보인다.
    SuspectedFraud,
    /// 회원이 스스로 거뒀다. 직원이 고르는 까닭이 아니고, 회원의 목록에도 더는 없다.
    Withdrawn,
    /// 그 밖.
    Other,
}

impl RefusalReason {
    /// What the member is told to do next: the one table, for staff's refusals and the machine's alike.
    #[must_use]
    pub const fn next_step(self) -> NextStep {
        match self {
            Self::CertificateUnreadable => NextStep::RetakeCertificate,
            Self::AnotherCertificate => NextStep::UseItsCertificate,
            Self::PowerOfAttorneyWrong => NextStep::ReplacePowerOfAttorney,
            Self::SealCertificateWrong => NextStep::ReplaceSealCertificate,
            Self::BrokerOffice => NextStep::ClaimBrokerage,
            Self::ValuesDiffer => NextStep::CheckValues,
            Self::RepresentativesNotShown => NextStep::ShowAllRepresentatives,
            Self::NotRepresentative => NextStep::AskForInvite,
            Self::NotOpen => NextStep::WaitUntilOpen,
            Self::HeadOfficeNumber => NextStep::ClaimHeadOffice,
            Self::NameDiffers => NextStep::VerifyAgain,
            Self::InOtherKind => NextStep::LeaveFirst,
            // The member is not told these.
            Self::OtherRepresentative | Self::SuspectedFraud | Self::Withdrawn | Self::Other => {
                NextStep::ContactUs
            }
        }
    }
}

/// 신청이 직원을 기다리는 까닭. 직원에게만 보인다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = ClaimWaitReason)]
#[serde(rename_all = "snake_case")]
pub enum WaitReason {
    /// 앞 대표가 있고, 국세청이 그 대표에 대해 답을 하지 못했다.
    OtherRepresentative,
    /// 국세청은 다른 대표 이름으로 맞다고 했고, 신청한 사람도 등록증의 대표자 칸에 있다.
    CoRepresentative,
    /// 대표를 대신하는 직원이 위임장과 인감증명서를 냈다.
    Delegated,
    /// 주소를 장소로 놓지 못했는데 상호나 명부가 중개사무소라 한다.
    AddressUnchecked,
    /// 같은 건물 중개사무소의 명부 대표가 이 사람이다.
    NamedInBuilding,
    /// 지점 번호의 대표가 본점의 대표이기도 한지 국세청에서 확인되지 않았다. 들어오려는 사람이거나, 본점보다 먼저 지점 번호로 들어와 있는 사람이다.
    HeadOffice,
    /// 국세청이 맞다고 하지 않은 칸이 있고, 등록증 사진에서도 그 칸을 신청대로 읽지 못했다.
    Unconfirmed,
    /// 국세청이 하루 동안 답하지 않았다. 계속 묻고 있고, 직원이 정하기 전에 답이 오면 그 답으로 정해진다.
    TaxOfficeSilent,
}

/// 직원이 확인하고 있는 것. 회원에게 보인다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[schema(as = ClaimBeingChecked)]
#[serde(rename_all = "snake_case")]
pub enum BeingChecked {
    /// 이 회사의 대표인지.
    Authority,
    /// 위임장과 인감증명서.
    Papers,
    /// 사업장 주소.
    Address,
    /// 올린 등록증.
    Certificate,
}

impl WaitReason {
    /// What the member is told is being checked: never that another member, or an office of their building, is why.
    #[must_use]
    pub const fn being_checked(self) -> BeingChecked {
        match self {
            Self::OtherRepresentative
            | Self::CoRepresentative
            | Self::HeadOffice
            | Self::TaxOfficeSilent => BeingChecked::Authority,
            Self::Delegated => BeingChecked::Papers,
            Self::AddressUnchecked | Self::NamedInBuilding => BeingChecked::Address,
            Self::Unconfirmed => BeingChecked::Certificate,
        }
    }
}

/// 앞 대표가 여전히 대표인지 국세청에 다시 물은 답.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum StillRepresents {
    /// 맞다고 했다.
    Yes,
    /// 아니라고 했다.
    No,
    /// 답이 없었다.
    NoAnswer,
    /// 이름을 저희가 몰라 물을 수 없다(옛 공짱에서 온 대표).
    CannotAsk,
    /// 지점 번호로 먼저 들어온 대표인데, 본점 번호로는 대표라는 답이 없었다. 본점 신청이 받아지면 그 사람의 소속을 직원이 본다.
    NotAtHeadOffice,
}

/// 국세청이 아니라고 하지 않은 앞 대표를 직원이 끝내는 까닭.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    /// 등록증에 앞 대표가 없다.
    NotOnCertificate,
    /// 앞 대표가 물러났다고 확인했다.
    Confirmed,
    /// 그 밖.
    Other,
}

#[cfg(test)]
mod tests {
    use super::{NextStep, RefusalReason};

    #[test]
    fn what_a_member_must_not_be_told_is_only_contact_us() {
        for reason in [
            RefusalReason::OtherRepresentative,
            RefusalReason::SuspectedFraud,
            RefusalReason::Other,
        ] {
            assert_eq!(reason.next_step(), NextStep::ContactUs);
        }
    }
}
