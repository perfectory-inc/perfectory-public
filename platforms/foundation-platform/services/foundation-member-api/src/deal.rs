//! A member's request that the platform's brokerage find them a place to buy, and what its agent does with it.
//!
//! The agent takes it, calls, sends listings and ends it. A listing sent opens to that member alone while the request is open
//! (`member.shown_listing`, which the listing service reads).

pub mod http;
pub mod rules;
pub mod seller;
pub mod staff;
pub mod store;

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// The action whose consents a request asks (`x-member.consents`).
pub const ACTION: &str = "deal_request";

/// 무엇에 쓸 곳을 찾나.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DealPurpose)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// 직접 쓸 공장.
    OwnUse,
    /// 월세 받을 공장.
    RentalIncome,
    /// 개발할 땅.
    Development,
    /// 아직 모르겠음.
    Undecided,
}

/// 찾는 매물의 분류.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema)]
#[schema(as = DealCategory)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// 공장.
    Factory,
    /// 창고.
    Warehouse,
    /// 토지.
    Land,
}

/// 찾는 조건. 적지 않은 것은 묻지 않는다.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize, ToSchema)]
#[schema(as = DealConditions)]
#[serde(default, deny_unknown_fields)]
pub struct Conditions {
    /// 시군구 코드(5자리)들. 비우면 어디든.
    #[schema(max_items = 300)]
    pub regions: Vec<String>,
    /// 분류들. 비우면 무엇이든.
    #[schema(max_items = 3)]
    pub categories: Vec<Category>,
    /// 가장 낮은 매매가 (원).
    #[schema(minimum = 0)]
    pub price_min_krw: Option<i64>,
    /// 가장 높은 매매가 (원).
    #[schema(minimum = 0)]
    pub price_max_krw: Option<i64>,
    /// 가장 좁은 대지 면적 (㎡).
    #[schema(minimum = 0)]
    pub land_area_min_m2: Option<f64>,
    /// 가장 넓은 대지 면적 (㎡).
    #[schema(minimum = 0)]
    pub land_area_max_m2: Option<f64>,
    /// 가장 좁은 건물 면적 (㎡).
    #[schema(minimum = 0)]
    pub building_area_min_m2: Option<f64>,
    /// 가장 넓은 건물 면적 (㎡).
    #[schema(minimum = 0)]
    pub building_area_max_m2: Option<f64>,
}

/// 의뢰가 지금 어디까지 왔나.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DealStatus)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// 접수됨. 아직 맡은 담당자가 없다.
    Received,
    /// 담당자가 찾는 중.
    Working,
    /// 끝남. 다시 열리지 않는다.
    Ended,
}

/// 의뢰가 끝난 까닭.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DealEndReason)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    /// 거래됨.
    Traded,
    /// 다른 곳에서 거래됨.
    TradedElsewhere,
    /// 회원이 그만둠.
    Withdrawn,
    /// 연락이 되지 않음.
    Unreachable,
    /// 정보를 넘기는 동의를 거둠.
    ConsentWithdrawn,
    /// 탈퇴함.
    MemberLeft,
}

/// 회원이 다시 동의해야 하는 까닭.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DealAgain)]
#[serde(rename_all = "snake_case")]
pub enum Again {
    /// 맡을 중개법인이 바뀌었다.
    BrokerageChanged,
    /// 중개법인에 넘기는 항목이 늘었거나, 목적이나 기간이 바뀌었다.
    TermsChanged,
}

/// 받은 매물에 대한 회원의 답.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DealAnswer)]
#[serde(rename_all = "snake_case")]
pub enum Said {
    /// 보러 갈게요. 직거래 매물에는 쓰지 않는다.
    Visit,
    /// 중개를 맡겼다. 직거래 매물에만 쓴다.
    Broker,
    /// 올린 사람에게 직접 연락했다. 화면이 보내지 않는다: 직거래 매물에 첫 글을 보내면(`POST /v1/me/conversations`) 적힌다.
    Direct,
    /// 이미 보고 있는 곳이에요.
    Known,
    /// 안 맞아요.
    No,
}

/// 누가 맡은 매물인가.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DealHandledBy)]
#[serde(rename_all = "snake_case")]
pub enum HandledBy {
    /// 의뢰를 받는 중개법인.
    PlatformBrokerage,
    /// 주인이 직접 올린 직거래.
    Direct,
}

/// 매물 카드에 쓰는 값.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema, sqlx::FromRow)]
#[schema(as = DealListingCard)]
pub struct Card {
    /// 누가 맡았나.
    pub handled_by: HandledBy,
    /// 전체 공개되지 않은 매물이다.
    pub not_public: bool,
    /// 분류(매물 계약의 `category`).
    #[schema(required = true)]
    pub category: Option<String>,
    /// 매매가 (원).
    #[schema(required = true)]
    pub price_krw: Option<i64>,
    /// 대지 면적 (㎡).
    #[schema(required = true)]
    pub land_area_m2: Option<f64>,
    /// 건물 면적 (㎡).
    #[schema(required = true)]
    pub building_area_m2: Option<f64>,
    /// 맨 앞 필지의 주소.
    #[schema(required = true)]
    pub address: Option<String>,
    /// 첫 사진의 객체 키. 전체 공개되지 않은 매물은 null 이고, 매물 하나를 읽으면 부른 사람만 쓰는 주소를 준다.
    #[schema(required = true)]
    pub photo: Option<String>,
    /// 호이스트와 크레인, 무거운 것부터. 매물에 적지 않았으면 비어 있다.
    #[sqlx(json)]
    pub hoists: Vec<Hoist>,
}

/// 같은 종류와 하중의 호이스트나 크레인.
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
#[schema(as = DealListingHoist)]
pub struct Hoist {
    /// 호이스트인가 크레인인가(매물 계약의 `lifting_type`: `hoist`, `crane`). 적지 않았으면 null.
    #[schema(required = true)]
    pub lifting_type: Option<String>,
    /// 정격 하중 (톤). 적지 않았으면 null.
    #[schema(required = true)]
    pub capacity_ton: Option<f64>,
    /// 몇 대.
    pub count: i64,
}

/// Who took a step.
#[derive(Clone, Copy, Debug)]
pub enum Actor<'a> {
    /// The member whose request it is.
    Member,
    /// A staff member, by their id.
    Staff(&'a str),
    /// The service itself.
    System,
}

impl std::fmt::Display for Actor<'_> {
    fn fmt(&self, to: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Member => to.write_str("member"),
            Self::Staff(staff) => write!(to, "staff:{staff}"),
            Self::System => to.write_str("system"),
        }
    }
}

/// Words sealed with the member's key, to the step that holds them.
#[derive(Debug)]
pub struct Words {
    /// The step.
    pub step_id: Uuid,
    /// Sealed.
    pub sealed: Option<Vec<u8>>,
}

/// How often the service looks for requests that wait for their member to agree again: terms begin with a day.
const LOOKS_EVERY: std::time::Duration = std::time::Duration::from_secs(300);

/// Tells the members whose requests wait for them, every [`LOOKS_EVERY`] while the service runs; a look that fails is
/// tried again at the next.
pub async fn follow_agreements(pool: sqlx::PgPool) {
    let mut every = tokio::time::interval(LOOKS_EVERY);
    every.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        every.tick().await;
        match store::tell_to_agree_again(&pool).await {
            Ok(0) => {}
            Ok(told) => tracing::info!(told, "members told to agree again"),
            Err(error) => tracing::warn!(%error, "the requests to agree again to were not read"),
        }
    }
}

/// The vault's column of [`Words`].
pub const WORDS: &str = "deal_words";
