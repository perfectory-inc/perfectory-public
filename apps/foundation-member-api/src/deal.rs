//! A member's request that the platform's brokerage find them a place to buy, or sell theirs, and what its agent does with it.
//!
//! The agent takes it, calls and ends it. A buyer is sent listings, each of which opens to that member alone while the
//! request is open (`member.shown_listing`, which the listing service reads); a seller names what they sell, one a request.
//! Local offices the agent tells of a buyer ([`office`]) propose listings of theirs, and learn no one's name.

pub mod assignee;
pub mod http;
pub mod notice;
pub mod office;
pub mod rules;
pub mod seller;
pub mod staff;
pub mod store;
pub mod tally;
pub mod validity;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

/// The action whose consents a request asks (`x-member.consents`).
pub const ACTION: &str = "deal_request";

/// 무엇을 하려고 하는 의뢰인가. 앞의 넷은 사는 의뢰, 뒤의 둘은 파는 의뢰다.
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
    /// 그냥 팔기.
    Plain,
    /// 팔고 월세로 더 쓰기.
    Leaseback,
}

/// 사는 의뢰인가 파는 의뢰인가.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DealSide)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// 산다: 공장 찾기 도움받기.
    Buy,
    /// 판다: 중개 맡기기.
    Sell,
}

impl Purpose {
    /// Which side a request for it is of (the store's `member.deal_request.side`).
    #[must_use]
    pub const fn side(self) -> Side {
        match self {
            Self::OwnUse | Self::RentalIncome | Self::Development | Self::Undecided => Side::Buy,
            Self::Plain | Self::Leaseback => Side::Sell,
        }
    }
}

/// 매물의 분류.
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

/// 조건. 적지 않은 것은 묻지 않는다. 사는 의뢰는 지역부터 건물 면적까지, 파는 의뢰는 `site`, `leaseback`, `complex` 만 적는다.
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
    /// 올린 매물 없이 맡기는 곳. 파는 의뢰에 `listing_id` 가 없으면 꼭 적고, 있으면 적지 않는다.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<Site>,
    /// 팔고 월세로 더 쓰는 조건. `purpose` 가 `leaseback` 일 때만.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub leaseback: Option<Leaseback>,
    /// 산업단지. 파는 의뢰에만.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub complex: Option<Complex>,
}

/// 파는 매물의 중개 계약.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
pub struct DealContract {
    /// 시작한 날.
    pub starts_on: NaiveDate,
    /// 끝나는 날. 그날까지 중개법인이 맡는다.
    pub ends_on: NaiveDate,
}

/// 올린 매물 없이 맡기는 곳.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[schema(as = DealSite)]
#[serde(deny_unknown_fields)]
pub struct Site {
    /// 필지의 장소 id 들, 맨 앞이 대표.
    #[schema(min_items = 1, max_items = 100)]
    pub place_ids: Vec<String>,
    /// 대표 주소.
    #[schema(min_length = 1, max_length = 200)]
    pub address: String,
    /// 분류.
    pub category: Category,
    /// 바라는 매매가 (원). 정하지 않았으면 비운다.
    #[schema(minimum = 0)]
    pub price_krw: Option<i64>,
}

/// 팔고 월세로 더 쓰는 조건. 정하지 않은 것은 비운다.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[schema(as = DealLeaseback)]
#[serde(default, deny_unknown_fields)]
pub struct Leaseback {
    /// 나갈 날.
    pub leave_on: Option<NaiveDate>,
    /// 바라는 보증금 (원).
    #[schema(minimum = 0)]
    pub deposit_krw: Option<i64>,
    /// 바라는 월세 (원).
    #[schema(minimum = 0)]
    pub monthly_rent_krw: Option<i64>,
}

/// 파는 곳과 산업단지.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[schema(as = DealComplex)]
#[serde(deny_unknown_fields)]
pub struct Complex {
    /// 산업단지 안인가.
    pub inside: Inside,
    /// 공장설립 완료신고를 한 날. 안일 때만.
    pub completed_on: Option<NaiveDate>,
}

/// 산업단지 안인가.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize, ToSchema)]
#[schema(as = DealComplexInside)]
#[serde(rename_all = "snake_case")]
pub enum Inside {
    /// 안이다.
    Yes,
    /// 밖이다.
    No,
    /// 모른다.
    Unknown,
}

/// 의뢰가 지금 어디까지 왔나.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize, ToSchema, sqlx::Type)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
#[schema(as = DealStatus)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    /// 접수됨. 아직 맡은 담당자가 없다.
    Received,
    /// 담당자가 맡음: 살 곳이나 살 사람을 찾는 중.
    Working,
    /// 계약함: 매매 계약을 하고 잔금을 기다린다.
    Settling,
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
    /// 그 중개법인과 공동중개하기로 한 다른 중개사무소.
    CoBroker,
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
