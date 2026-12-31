//! A member's place in an organization.

pub mod http;
mod invite;
pub mod roster;
pub mod rules;
pub mod store;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// 조직에서의 역할. 사업자에는 대표만 있다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = MembershipRole)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    /// 대표(중개사무소는 대표 공인중개사).
    Representative,
    /// 소속 공인중개사.
    Broker,
    /// 중개보조원.
    Assistant,
}

/// 조직에서 할 수 있는 일. `manage_people` 초대 코드를 만들고, 함께하는 사람의 역할을 정하고, 내보낸다. `write_listings` 매물을 적고 고친다. `take_charge` 매물의 담당이 된다: 없으면 그 사람이 적은 매물은 다른 사람이 담당한다. `answer` 손님과의 대화에 답한다: 없으면 읽기만 한다. `offer` 받은 의뢰에 매물을 제안하고 활동지역을 정한다.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Duty {
    /// 함께하는 사람을 들이고, 역할을 정하고, 내보낸다.
    ManagePeople,
    /// 매물을 적고 고친다.
    WriteListings,
    /// 매물의 담당이 된다.
    TakeCharge,
    /// 손님과의 대화에 답한다.
    Answer,
    /// 의뢰에 제안하고 활동지역을 정한다.
    Offer,
}

/// 무엇으로 확인하고 들어왔나.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[serde(rename_all = "snake_case")]
pub enum VerifiedThrough {
    /// 중개사 명부.
    Roster,
    /// 국세청 진위확인.
    Nts,
    /// 대표의 초대 코드.
    Invite,
    /// 직원의 서류 확인.
    Staff,
    /// 옛 공짱에서 옮김.
    Import,
}

/// 소속이 끝난 까닭.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = MembershipEndedReason)]
#[serde(rename_all = "snake_case")]
pub enum EndedReason {
    /// 대표나 직원이 내보냈다.
    Removed,
    /// 스스로 나갔다.
    Resigned,
    /// 새 대표가 확인돼 끝났다.
    Replaced,
    /// 회원이 탈퇴했다.
    MemberLeft,
    /// 조직이 폐업했다.
    OrganizationClosed,
}
