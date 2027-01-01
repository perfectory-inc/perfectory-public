//! What is read of a listing: the public's, and its lister's own with where it stands.

use std::collections::BTreeSet;

use axum::{
    extract::State as Shared,
    http::{
        header::{CACHE_CONTROL, ETAG},
        HeaderValue,
    },
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Duration, NaiveDate, Utc};
use foundation_shared_kernel::industry_codes::IndustryCodes;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use service_shell::{Caller, GuestOrMember, Json, Path, Query, Violation};
use sqlx::{types::Json as Stored, PgPool, Postgres, QueryBuilder};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use super::{
    state::{ClosedReason, PublicationWord, Revision},
    store::{self, document},
};
use crate::{
    fields::{form, lines, Fields},
    members::OrganizationKind,
    openapi, photo,
    refusal::Reason,
    restore::{Removal, REMOVED},
    visible, Answer, AppState,
};

/// 매물 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ListingView {
    /// 매물에 적힌 것.
    #[schema(value_type = openapi::Listing)]
    pub listing: Value,
    /// What the list says of it too.
    #[serde(flatten)]
    pub facts: ListingFacts,
    /// 내놓은 것에 적힌 업종 코드(`industry_codes`)와 그 이름, 코드 차례로 한 번씩. 적은 것이 없으면 비어 있다.
    pub industries: Vec<Industry>,
    /// 중개 매물을 올린 사무소. 직거래 매물이면 null: 올린 사업자는 올린 쪽과 직원만 안다(`state`).
    #[schema(required = true)]
    pub organization_id: Option<Uuid>,
}

/// 목록의 매물 하나: 카드가 쓰는 칸. 나머지는 매물 하나의 답(`GET /v1/listings/{listing_id}`)에 있다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ListingCard {
    /// 매물에 적힌 것.
    #[schema(value_type = openapi::ListingHead)]
    pub listing: Value,
    /// What its own answer says too.
    #[serde(flatten)]
    pub facts: ListingFacts,
}

impl From<ListingView> for ListingCard {
    // `listing` goes whole for one more deployment: a page opened before this one reads the rest of it still.
    fn from(ListingView { listing, facts, .. }: ListingView) -> Self {
        Self { listing, facts }
    }
}

/// 매물 하나의 답과 목록의 줄이 똑같이 말하는 것.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ListingFacts {
    /// 맨 앞 필지의 점, `[경도, 위도]`. 아직 찾는 중이거나 점이 없는 필지면 null.
    #[schema(required = true)]
    pub point: Option<[f64; 2]>,
    /// 맨 앞 필지의 지금 번호. 끝난 필지면 지금 그 자리에 선 필지의 것이다. 아직 읽지 않았으면 null.
    #[schema(required = true)]
    pub pnu: Option<String>,
    /// 맨 앞 필지의 주소, 법정동 이름과 지번. 아직 읽지 않았으면 null.
    #[schema(required = true)]
    pub address: Option<String>,
    /// 매물의 면적.
    pub area: Area,
    /// 내놓은 건물, 호실이나 일부. 적지 않았으면 null: 토지 매물이거나, 건물을 적지 않은 옮겨 온 매물이다.
    #[schema(required = true)]
    pub offered: Option<Offered>,
    /// 대장에 적힌 건물. 토지 매물이면 셋 다 null.
    pub building: Building,
    /// 내놓은 것 가운데 대장에 위반건축물로 적힌 것이 있나.
    pub violation_on_register: bool,
    /// 설명의 앞 100자, 글만. 설명이 없으면 null.
    #[schema(required = true)]
    pub excerpt: Option<String>,
    /// 첫 사진의 키. 사진이 없으면 null.
    #[schema(required = true)]
    pub photo: Option<String>,
    /// 맨 앞 필지의 주된 용도지역 이름. 모르면 null.
    #[schema(required = true)]
    pub zone_name: Option<String>,
    /// 맨 앞 필지의 점을 경계 안에 둔 산업단지. 거기 서 있다는 것이고, 그 단지에 속한다는 기록은 아니다. 구역으로 나눠
    /// 그린 단지면 그 구역의 번호. 없으면 null.
    #[schema(required = true)]
    pub enclosing_complex_id: Option<String>,
    /// 그 산업단지의 이름. 구역이면 그 구역의 이름.
    #[schema(required = true)]
    pub enclosing_complex_name: Option<String>,
    /// ㎡당 값. 나눌 면적을 모르거나, 땅을 같이 파는지 말하지 않은 건물 매매이거나, 값이 0원이거나, 공개된 판이 아니면
    /// null.
    #[schema(required = true)]
    pub unit_price: Option<UnitPrice>,
    /// 누구나 보는 매물이 아니면, 부른 사람만 쓰는 사진 주소. 목록에서는 첫 사진의 것만 있다.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(required = false)]
    pub photos: Option<photo::SignedPhotos>,
    /// 지금 어디까지 왔나. 올린 쪽과 직원에게만 있다.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schema(required = false)]
    pub state: Option<ListingState>,
}

/// 땅인가 건물인가.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum AreaOf {
    /// 토지 면적.
    #[default]
    Land,
    /// 건물 면적: 통째면 연면적, 호실은 전용면적, 일부는 적은 넓이.
    Floor,
}

/// 매물의 면적 (㎡). 모르면 null.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Area {
    /// 토지 면적. 호실이나 건물 일부에는 없다.
    #[schema(required = true)]
    pub land_m2: Option<f64>,
    /// 건물 면적.
    #[schema(required = true)]
    pub floor_m2: Option<f64>,
    /// 둘 가운데 먼저 보일 것: 건물을 내놓았으면 `floor`, 아니면 `land`. 넓은 차례도 이것으로 선다.
    pub main: AreaOf,
}

/// 내놓은 건물이나 호실에 대해 대장이 말하는 것. 모르면 null.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Building {
    /// 통째로 내놓은 건물을 지은 해. 여러 동이면 가장 넓은 동의 해.
    #[schema(required = true)]
    pub built_year: Option<i32>,
    /// 호실이 있는 건물의 이름. 호실마다 다르면 null.
    #[schema(required = true)]
    pub name: Option<String>,
    /// 호실의 층, 대장의 말로(`7층`, `지하1층`). 호실마다 다르면 null.
    #[schema(required = true)]
    pub floor: Option<String>,
}

/// 무엇을 내놓았나.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OfferedKind {
    /// 건물 통째.
    Building,
    /// 호실.
    Unit,
    /// 건물의 일부.
    Part,
}

/// 내놓은 건물, 호실이나 일부.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, ToSchema)]
pub struct Offered {
    /// 무엇인가.
    pub kind: OfferedKind,
    /// 몇 곳인가.
    pub count: usize,
    /// 맨 앞 것의 이름: 호실이면 대장에 적힌 그대로(`701`, 동이 있으면 `가동 701`), 대장에 없는 호면 올린 사람이 적은
    /// 그대로. 건물 통째이거나 이름을 모르면 null.
    #[schema(required = true)]
    pub name: Option<String>,
}

/// What `fields` offer of buildings; `unit_name` is the register's of its first unit.
fn offered(fields: &Fields, unit_name: Option<String>) -> Option<Offered> {
    let is_unit = |space: &Fields| space.contains_key("unit_id");
    let first = lines(fields, "spaces").next()?;
    let kind = if lines(fields, "spaces").all(is_unit) {
        OfferedKind::Unit
    } else if form(fields) == Some("unit_or_part") {
        OfferedKind::Part
    } else {
        OfferedKind::Building
    };
    Some(Offered {
        kind,
        count: lines(fields, "spaces").count(),
        name: if is_unit(first) {
            unit_name
        } else {
            first.get("name").and_then(Value::as_str).map(str::to_owned)
        },
    })
}

/// How much of a listing's description its card says, in characters.
const EXCERPT: usize = 100;

/// The first words of the description `document`, without its marks and lines; none when it has none.
fn excerpt(document: &Value) -> Option<String> {
    fn read(node: &Value, said: &mut String) {
        if let Some(text) = node["text"].as_str() {
            said.push_str(text);
            return;
        }
        for child in node["content"].as_array().into_iter().flatten() {
            read(child, said);
        }
        // A paragraph and a line end a word; what is written inside one does not.
        said.push(' ');
    }
    let mut said = String::new();
    read(document, &mut said);
    let words: Vec<&str> = said.split_whitespace().collect();
    let said: String = words.join(" ").chars().take(EXCERPT).collect();
    (!said.is_empty()).then_some(said)
}

/// 한국표준산업분류의 업종 하나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct Industry {
    /// 코드, 두 자리부터 다섯 자리.
    pub code: String,
    /// 이름.
    pub name: String,
}

/// The industries `fields` say by code, each once, as `codes` name them.
fn industries(codes: &IndustryCodes, fields: &Fields) -> Vec<Industry> {
    let said: BTreeSet<&str> = lines(fields, "spaces")
        .filter_map(|space| space.get("facilities")?.get("industry_codes")?.as_array())
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    said.into_iter()
        .filter_map(|code| {
            Some(Industry {
                code: code.to_owned(),
                name: codes.codes.get(code)?.clone(),
            })
        })
        .collect()
}

/// ㎡당 값: 매매가나 월세를 면적으로 나눈 것. ㎡당 값의 차례가 이것으로 선다.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct UnitPrice {
    /// 1㎡ 의 값 (원).
    pub krw_per_m2: f64,
    /// 무엇으로 나눴나: 땅을 같이 파는 매매와 토지는 `land`, 임대·호실·일부와 땅을 뺀 건물은 `floor`.
    pub by: AreaOf,
}

/// The columns of a [`Placed`] of `l`.
const PLACED: &str = "public.ST_X(l.point) AS lon, public.ST_Y(l.point) AS lat, l.pnu, l.address, l.area_m2 AS land_m2, \
     l.floor_area_m2 AS floor_m2, CASE WHEN l.filterable ? 'form' THEN 'floor' ELSE 'land' END AS main, \
     l.built_year, l.building_name, l.floor_label, l.unit_name, l.zone_name, l.enclosing_complex_id, \
     l.enclosing_complex_name, \
     l.unit_price_krw, listing.priced_by(l.filterable, l.body) AS priced_by, \
     CASE WHEN l.organization_kind = 'brokerage' THEN l.organization_id END AS office_id";

/// What is read of a listing's land and building, and the office that lists it.
#[derive(Default, sqlx::FromRow)]
struct Placed {
    lon: Option<f64>,
    lat: Option<f64>,
    pnu: Option<String>,
    address: Option<String>,
    land_m2: Option<f64>,
    floor_m2: Option<f64>,
    main: AreaOf,
    built_year: Option<i32>,
    building_name: Option<String>,
    floor_label: Option<String>,
    unit_name: Option<String>,
    zone_name: Option<String>,
    enclosing_complex_id: Option<String>,
    enclosing_complex_name: Option<String>,
    unit_price_krw: Option<f64>,
    priced_by: Option<AreaOf>,
    office_id: Option<Uuid>,
}

impl Placed {
    /// These values, read of what `standing` offers, as far as they are true of a version that says `fields`: where it is
    /// while its first parcel is the same, and the rest while all it offers is.
    fn of(self, fields: &Fields, standing: &Fields) -> Self {
        let place = |fields| lines(fields, "parcels").next()?.get("place_id");
        if place(fields) != place(standing) {
            return Self {
                main: self.main,
                office_id: self.office_id,
                ..Self::default()
            };
        }
        if store::offered(fields) == store::offered(standing) {
            return self;
        }
        Self {
            land_m2: None,
            floor_m2: None,
            built_year: None,
            building_name: None,
            floor_label: None,
            unit_name: None,
            ..self
        }
    }

    /// The answer of the listing that says `listing` there; `out` is whether that is the version that is out, whose price
    /// the unit price is.
    fn view(
        self,
        listing: Value,
        industries: Vec<Industry>,
        photos: Option<photo::SignedPhotos>,
        out: bool,
    ) -> ListingView {
        let said = listing.as_object();
        let facts = ListingFacts {
            point: self.lon.zip(self.lat).map(Into::into),
            pnu: self.pnu,
            address: self.address,
            area: Area {
                land_m2: self.land_m2,
                floor_m2: self.floor_m2,
                main: self.main,
            },
            offered: said.and_then(|fields| offered(fields, self.unit_name)),
            building: Building {
                built_year: self.built_year,
                name: self.building_name,
                floor: self.floor_label,
            },
            violation_on_register: said.is_some_and(|fields| {
                lines(fields, "spaces")
                    .any(|space| space.get("violation_on_register") == Some(&Value::Bool(true)))
            }),
            excerpt: excerpt(&listing["description"]),
            photo: listing["photos"][0].as_str().map(str::to_owned),
            zone_name: self.zone_name,
            enclosing_complex_id: self.enclosing_complex_id,
            enclosing_complex_name: self.enclosing_complex_name,
            unit_price: self
                .unit_price_krw
                .filter(|_| out)
                .zip(self.priced_by)
                .map(|(krw_per_m2, by)| UnitPrice { krw_per_m2, by }),
            photos,
            state: None,
        };
        ListingView {
            listing,
            facts,
            industries,
            organization_id: self.office_id,
        }
    }
}

/// 매물이 지금 어디까지 왔나.
#[derive(Clone, Debug, Serialize, ToSchema)]
pub struct ListingState {
    /// 밖에 나와 있나.
    pub publication: PublicationWord,
    /// 고치는 중인 것.
    pub revision: Revision,
    /// 끝난 까닭. 끝났을 때만.
    #[schema(required = true)]
    pub closed_reason: Option<ClosedReason>,
    /// 직원이 내려서 끝났으면 그 까닭. 직원이 거두면 매물이 앞의 모습으로 돌아오고 이것은 null 이 된다.
    #[schema(required = true)]
    pub removed: Option<Removal>,
    /// 지금 공개된 판. 공개되었을 때만. 고치는 중이면 `listing.version` 보다 작다.
    #[schema(required = true)]
    pub published_version: Option<i32>,
    /// 공개했는데 지금 보이지 않는 까닭. 보이면 null.
    #[schema(required = true)]
    pub hidden: Option<Hidden>,
    /// 아직 내놓고 있는지 물은 때. 답을 기다리는 동안만.
    #[schema(required = true)]
    pub asked_at: Option<DateTime<Utc>>,
    /// 물은 지 15일이 지나도록 답이 없다. 45일이 지나면 안 보일 수 있다.
    pub needs_answer: bool,
    /// 심사가 마지막으로 돌려보낸 까닭. 다시 맡기기 전까지 있다.
    #[schema(required = true)]
    pub rejection_reason: Option<String>,
    /// 그때 심사한 직원이 고치라고 짚은 곳. 짚지 않았거나 돌려보낸 적이 없으면 비어 있다.
    pub to_mend: Vec<ToMend>,
    /// 올린 사무소나 사업자. 옛 공짱에서 온 매물은 없을 수 있다.
    #[schema(required = true)]
    pub organization_id: Option<Uuid>,
    /// 그 갈래.
    #[schema(required = true)]
    pub organization_kind: Option<OrganizationKind>,
    /// 담당하는 회원. 담당하던 사람이 사무소를 나갔으면 대표, 대표가 없으면 가장 오래된 소속 공인중개사.
    #[schema(required = true)]
    pub owner_member_id: Option<Uuid>,
    /// 부른 회원이 고칠 수 있나. 맡긴 매물은 맡긴 동안 읽기만 한다. 직원에게는 늘 거짓이다.
    pub can_edit: bool,
    /// 의뢰를 받는 중개법인이 맡은 매물이면 그 중개 계약의 기간. 아니면 null.
    #[schema(required = true)]
    pub contract: Option<ContractTerm>,
    /// 중개사무소가 의뢰를 받는 중개법인과 이 매물을 공동중개하기로 했나. 직거래 매물이나 비공개 매물은 늘 거짓이다.
    pub co_brokerage: bool,
    /// 중개 매물에 꼭 적어야 하는데 이 판에 빠진 것. 남아 있으면 사무소의 매물은 공개할 수 없고, 이미 공개된 매물이면 아직 내놓고 있다는 답을 받지 않는다. 직거래 매물은 중개법인에 맡기려 할 때만 채운다.
    pub missing: Vec<Violation>,
}

/// 중개 계약의 기간.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, ToSchema)]
pub struct ContractTerm {
    /// 시작하는 날.
    pub starts_on: NaiveDate,
    /// 끝나는 날. 그날까지 맡는다.
    pub ends_on: NaiveDate,
}

/// 돌려보낸 매물에서 고칠 곳.
#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToMend {
    /// 주소.
    Address,
    /// 파는 것: 땅과 건물, 호실, 그 넓이.
    Offered,
    /// 가격.
    Price,
    /// 사진.
    Photos,
    /// 설명.
    Description,
    /// 서류.
    Papers,
}

/// 공개한 매물이 지금 보이지 않는 까닭.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, ToSchema, sqlx::Type)]
#[serde(rename_all = "snake_case")]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum Hidden {
    /// 사무소나 사업자가 휴업 중이거나 업무가 정지되었다. 다시 열면 보인다.
    OrganizationPaused,
    /// 사무소나 사업자가 폐업했다.
    OrganizationClosed,
    /// 그 사무소나 사업자에 지금 매물을 담당할 수 있는 회원이 없다. 사무소면 대표나 소속 공인중개사다.
    NobodyActing,
    /// 맡긴 계약이 끝났다. 곧 맡긴 분에게 돌아가 다시 보인다.
    ContractOver,
    /// 아직 내놓고 있는지 물었는데 오래 답이 없다. 답하면(`listingStillOffered`) 바로 다시 보인다.
    Unanswered,
}

/// Why a published listing `l` is not out, as [`Hidden`].
const HIDDEN: &str = "CASE WHEN l.publication = 'published' THEN coalesce( \
     (SELECT 'organization_' || s.standing FROM member.organization_standing s \
       WHERE s.organization_id = l.organization_id AND s.standing <> 'open'), 'nobody_acting') END";

/// The latest rejection of `l` while it has not gone back to a reviewer since.
const REJECTION: &str = "LEFT JOIN LATERAL ( \
     SELECT r.reason, r.to_mend FROM listing.rejection_reason r WHERE r.listing_id = l.listing_id::text \
       AND NOT EXISTS (SELECT FROM listing.listing_version later WHERE later.listing_id = l.listing_id \
                       AND later.version > r.version AND later.revision NOT IN ('draft', 'rejected')) \
       ORDER BY r.version DESC LIMIT 1) rejection ON l.revision IN ('draft', 'rejected') ";

/// Adds the columns of a [`PublicRow`] of `l`: the version that is out.
pub fn select_public(sql: &mut QueryBuilder<'_, Postgres>) {
    sql.push(
        "SELECT l.listing_id, l.published_version AS version, l.published_at, l.visibility, l.body, \
         l.price_krw, l.main_area_m2, ",
    )
    .push(PLACED)
    .push(
        ", (SELECT v.updated_at FROM listing.listing_version v \
           WHERE v.listing_id = l.listing_id AND v.version = l.published_version) AS updated_at \
         FROM listing.listing l ",
    );
}

/// A listing as the public has it.
#[derive(sqlx::FromRow)]
pub struct PublicRow {
    /// Its id.
    pub listing_id: Uuid,
    /// The version that is out.
    pub version: i32,
    /// When it was put out.
    pub published_at: Option<DateTime<Utc>>,
    /// What the lists go by, with [`Self::unit_price_krw`].
    pub price_krw: Option<f64>,
    /// The area told first.
    pub main_area_m2: Option<f64>,
    updated_at: DateTime<Utc>,
    visibility: Option<String>,
    body: Stored<Fields>,
    #[sqlx(flatten)]
    placed: Placed,
}

impl PublicRow {
    /// The price of a square metre.
    #[must_use]
    pub const fn unit_price_krw(&self) -> Option<f64> {
        self.placed.unit_price_krw
    }

    /// Its answer; passes to at most `most` of its photos for the one who asked, when the edge serves them to no one.
    ///
    /// # Errors
    /// What they are signed with cannot be had.
    pub async fn view(self, state: &AppState, most: usize) -> Answer<ListingView> {
        let photos = if self.visibility.as_deref() == Some("public") {
            None
        } else {
            photo::signed(state, &self.body.0, most).await?
        };
        let industries = industries(&state.industries, &self.body.0);
        let listing = document(
            self.listing_id,
            self.version,
            self.published_at,
            self.updated_at,
            self.body.0,
        );
        Ok(self.placed.view(listing, industries, photos, true))
    }
}

/// Adds the columns of an [`OwnRow`] of `l`: its newest version, and where it stands.
///
/// Whether `reader` may change it is said to a member; staff change nothing.
pub fn select_own(reader: Option<Uuid>, sql: &mut QueryBuilder<'_, Postgres>) {
    sql.push("SELECT ");
    if let Some(member) = reader {
        sql.push("coalesce(");
        visible::held_by(member, sql);
        sql.push(", false)");
    } else {
        sql.push("false");
    }
    sql.push(
        " AS can_edit, (SELECT to_jsonb(e) FROM listing.entrusted e WHERE e.listing_id = l.listing_id) AS contract, \
         l.listing_id, l.version, l.published_at, l.updated_at, v.body, l.publication, l.revision, \
         l.closed_reason, l.published_version, l.organization_id, l.organization_kind, l.co_brokerage, \
         member.in_charge(l.organization_id, l.owner_member_id) AS owner_member_id, \
         CASE WHEN l.body <> v.body THEN l.body END AS standing, ",
    )
    .push(PLACED)
    .push(", rejection.reason AS rejection_reason, rejection.to_mend, CASE WHEN l.publication = 'published' \
           AND l.contract_ends_on < listing.today() THEN 'contract_over' WHEN NOT (")
    .push(visible::LISTED_BY_SOMEONE)
    .push(") THEN ")
    .push(HIDDEN)
    .push(" WHEN l.publication = 'published' AND l.lapses_on < listing.today() THEN 'unanswered' END AS hidden, \
           CASE WHEN l.publication = 'published' THEN l.asked_at END AS asked_at, ")
    .push(REMOVED)
    .push(" FROM listing.listing l JOIN listing.listing_version v USING (listing_id, version) ")
    .push(REJECTION);
}

/// A listing as its lister and staff have it.
#[derive(sqlx::FromRow)]
pub struct OwnRow {
    /// Its id.
    pub listing_id: Uuid,
    /// Its newest version.
    pub version: i32,
    published_at: Option<DateTime<Utc>>,
    /// When it was last changed.
    pub updated_at: DateTime<Utc>,
    body: Stored<Fields>,
    #[sqlx(flatten)]
    placed: Placed,
    publication: PublicationWord,
    revision: Revision,
    closed_reason: Option<ClosedReason>,
    removed: Option<Stored<Removal>>,
    published_version: Option<i32>,
    organization_id: Option<Uuid>,
    organization_kind: Option<OrganizationKind>,
    owner_member_id: Option<Uuid>,
    rejection_reason: Option<String>,
    to_mend: Option<Stored<Vec<ToMend>>>,
    hidden: Option<Hidden>,
    asked_at: Option<DateTime<Utc>>,
    can_edit: bool,
    contract: Option<Stored<ContractTerm>>,
    co_brokerage: bool,
    /// What stands while its newest version waits, of which the values are read; none when that version stands itself.
    standing: Option<Stored<Fields>>,
}

impl OwnRow {
    /// Its answer for staff who check it, who have its photos' files too.
    ///
    /// # Errors
    /// The photo store's keys, or what passes are signed with, cannot be had.
    pub async fn view_for_staff(self, state: &AppState) -> Answer<ListingView> {
        let mut view = self.view(state, usize::MAX).await?;
        if let Some(photos) = &mut view.facts.photos {
            photo::with_files(state, photos).await?;
        }
        Ok(view)
    }

    /// Its answer, with passes to at most `most` of its photos: a draft's are nowhere else to be seen.
    ///
    /// # Errors
    /// What they are signed with cannot be had.
    pub async fn view(self, state: &AppState, most: usize) -> Answer<ListingView> {
        let photos = photo::signed(state, &self.body.0, most).await?;
        let missing = state.contract.missing(&self.body.0);
        let industries = industries(&state.industries, &self.body.0);
        let placed = match &self.standing {
            Some(standing) => self.placed.of(&self.body.0, &standing.0),
            None => self.placed,
        };
        let listing = document(
            self.listing_id,
            self.version,
            self.published_at,
            self.updated_at,
            self.body.0,
        );
        let out = self.published_version == Some(self.version);
        let mut view = placed.view(listing, industries, photos, out);
        view.facts.state = Some(ListingState {
            publication: self.publication,
            revision: self.revision,
            closed_reason: self.closed_reason,
            removed: self.removed.map(|removed| removed.0),
            published_version: self.published_version,
            hidden: self.hidden,
            asked_at: self.asked_at,
            needs_answer: self.asked_at.is_some_and(|asked| {
                let waits = state.contract.validity.needs_answer_after_days;
                asked + Duration::days(waits) <= Utc::now()
            }),
            rejection_reason: self.rejection_reason,
            to_mend: self.to_mend.map(|told| told.0).unwrap_or_default(),
            organization_id: self.organization_id,
            organization_kind: self.organization_kind,
            owner_member_id: self.owner_member_id,
            can_edit: self.can_edit,
            contract: self.contract.map(|contract| contract.0),
            co_brokerage: self.co_brokerage,
            missing,
        });
        Ok(view)
    }
}

/// `listing_id` as its lister has it, for `member` who holds it or had the brokerage take it, or for staff (`None`).
///
/// # Errors
/// There is none, or the store refuses the read.
pub async fn own(pool: &PgPool, listing_id: Uuid, member: Option<Uuid>) -> Answer<OwnRow> {
    let mut sql = QueryBuilder::new("");
    select_own(member, &mut sql);
    sql.push("WHERE l.listing_id = ").push_bind(listing_id);
    if let Some(member) = member {
        sql.push(" AND (");
        visible::held_by(member, &mut sql);
        sql.push(" OR ");
        visible::entrusted_by(member, &mut sql);
        sql.push(")");
    }
    let row: Option<OwnRow> = sql.build_query_as().fetch_optional(pool).await?;
    Ok(row.ok_or(Reason::NoSuchListing)?)
}

/// `listing_id` as the public has it, when `reader` may open it.
///
/// # Errors
/// They do not, or the store refuses the read.
pub async fn public(pool: &PgPool, listing_id: Uuid, reader: Option<Uuid>) -> Answer<PublicRow> {
    let mut sql = QueryBuilder::new("");
    select_public(&mut sql);
    sql.push("WHERE l.listing_id = ")
        .push_bind(listing_id)
        .push(" AND ");
    visible::opened_by(reader, &mut sql);
    let row: Option<PublicRow> = sql.build_query_as().fetch_optional(pool).await?;
    Ok(row.ok_or(Reason::NoSuchListing)?)
}

/// 무엇으로 볼까.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum View {
    /// 내 매물로: 고치는 중인 것과 지금 어디까지 왔는지까지. 맡긴 매물도 읽는다.
    Mine,
}

/// 매물 하나를 어떻게 볼까.
#[derive(Clone, Copy, Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Viewed {
    /// 없으면 공개된 것. `mine` 이면 내가(내 사무소나 사업자가) 올린 매물의 가장 새 판.
    #[param(inline)]
    view: Option<View>,
}

/// An answer of the listing's newest version, which a write names back in `If-Match`.
pub(crate) fn tagged(version: i32, view: ListingView) -> Response {
    let mut response = Json(view).into_response();
    let headers = response.headers_mut();
    if let Ok(tag) = HeaderValue::from_str(&format!("\"{version}\"")) {
        headers.insert(ETAG, tag);
    }
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("private, no-store"));
    response
}

/// 매물 하나. 부른 사람이 볼 수 있는 것만 답하고, 나머지는 없는 것과 같다.
#[utoipa::path(
    get,
    path = "/v1/listings/{listing_id}",
    operation_id = "listing",
    params(("listing_id" = Uuid, Path, description = "매물."), Viewed),
    responses((status = 200, description = "매물. `view=mine` 의 `ETag` 를 고칠 때 `If-Match` 로 보낸다.", body = ListingView))
)]
pub(crate) async fn one(
    Shared(state): Shared<AppState>,
    caller: Caller<GuestOrMember>,
    Path(listing_id): Path<Uuid>,
    Query(Viewed { view }): Query<Viewed>,
) -> Answer<Response> {
    let reader = caller.member.as_ref().map(|member| member.member_id);
    if view == Some(View::Mine) {
        let member = reader.ok_or(Reason::NotAMember)?;
        let row = own(&state.pool, listing_id, Some(member)).await?;
        return Ok(tagged(row.version, row.view(&state, usize::MAX).await?));
    }
    let row = public(&state.pool, listing_id, reader).await?;
    Ok(Json(row.view(&state, usize::MAX).await?).into_response())
}

#[cfg(test)]
mod tests {
    use foundation_shared_kernel::industry_codes::industry_codes;
    use serde_json::json;

    use super::*;

    #[test]
    fn an_industry_a_listing_says_by_code_is_named_once() -> anyhow::Result<()> {
        let fields: Fields = serde_json::from_value(json!({ "spaces": [
            { "facilities": { "industry_codes": ["259", "011"] } },
            { "facilities": { "industry_codes": ["259", "no such code"] } },
            {},
        ] }))?;
        let named: Vec<String> = industries(&industry_codes()?, &fields)
            .into_iter()
            .map(|one| format!("{} {}", one.code, one.name))
            .collect();
        assert_eq!(named, ["011 작물 재배업", "259 기타 금속 가공제품 제조업"]);
        Ok(())
    }

    #[test]
    fn what_is_offered_is_told_by_its_kind_its_number_and_its_first_name() -> anyhow::Result<()> {
        use OfferedKind::{Building, Part, Unit};
        for (spaces, scope, told) in [
            (json!([]), "all", None),
            (
                json!([{ "building_register_key": "9" }, { "building_register_key": "10" }]),
                "all",
                Some((Building, 2, None)),
            ),
            (
                json!([{ "unit_id": "a" }, { "unit_id": "b" }]),
                "part",
                Some((Unit, 2, Some("가동 701"))),
            ),
            // A unit the register has not is a part of its building, called what its lister wrote.
            (
                json!([{ "name": "702", "area_m2": 30.0 }, { "unit_id": "a" }]),
                "part",
                Some((Part, 2, Some("702"))),
            ),
            (
                json!([{ "floors": [{ "floor_kind": "above_ground", "floor_number": 2 }] }]),
                "part",
                Some((Part, 1, None)),
            ),
        ] {
            let fields: Fields =
                serde_json::from_value(json!({ "scope": scope, "spaces": spaces }))?;
            assert_eq!(
                offered(&fields, Some("가동 701".to_owned())),
                told.map(|(kind, count, name)| Offered {
                    kind,
                    count,
                    name: name.map(str::to_owned),
                }),
                "{spaces}"
            );
        }
        Ok(())
    }

    #[test]
    fn a_card_says_the_first_words_of_the_description_alone() {
        let paragraph = |texts: &[&str]| {
            let texts: Vec<Value> = texts
                .iter()
                .map(|text| json!({ "type": "text", "text": text }))
                .collect();
            json!({ "type": "paragraph", "content": texts })
        };
        let of = |paragraphs: &[Value]| excerpt(&json!({ "type": "doc", "content": paragraphs }));
        assert_eq!(excerpt(&Value::Null), None);
        assert_eq!(of(&[]), None);
        assert_eq!(of(&[paragraph(&["  ", "\n"])]), None);
        assert_eq!(
            of(&[
                paragraph(&["큰길에서 ", "가까워요."]),
                paragraph(&["층고가\n높아요."])
            ]),
            Some("큰길에서 가까워요. 층고가 높아요.".to_owned())
        );
        let long = of(&[paragraph(&["가".repeat(EXCERPT + 1).as_str()])]);
        assert_eq!(long.map(|said| said.chars().count()), Some(EXCERPT));
    }

    #[test]
    fn what_was_read_is_told_of_a_waiting_version_as_far_as_it_is_of_it() -> anyhow::Result<()> {
        let fields = |place: &str, unit: &str, price: i64| {
            serde_json::from_value::<Fields>(json!({
                "parcels": [{ "place_id": place }], "spaces": [{ "unit_id": unit }], "sale_price_krw": price,
            }))
        };
        let standing = fields("p1", "a", 1)?;
        for (waiting, address, name, land) in [
            (
                fields("p1", "a", 2)?,
                Some("가동 1"),
                Some("701"),
                Some(9.0),
            ),
            (fields("p1", "b", 1)?, Some("가동 1"), None, None),
            (fields("p2", "a", 1)?, None, None, None),
        ] {
            let placed = Placed {
                address: Some("가동 1".to_owned()),
                unit_name: Some("701".to_owned()),
                land_m2: Some(9.0),
                ..Placed::default()
            };
            let told = placed.of(&waiting, &standing);
            assert_eq!(
                (
                    told.address.as_deref(),
                    told.unit_name.as_deref(),
                    told.land_m2
                ),
                (address, name, land)
            );
        }
        Ok(())
    }
}
