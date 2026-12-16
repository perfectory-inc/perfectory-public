use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::{Extension, Json};
use chrono::{DateTime, Utc};
use listing_domain::repository::{CardSearchQuery, CardSearchSort, ListingFilter};
use product_identity_infrastructure::middleware::AuthenticatedUser;
use serde::Serialize;
use shared_kernel::money::MoneyKrw;
use shared_kernel::pnu::Pnu;

use crate::http::problem::{problem, ProblemResponse};

use super::state::ListingsState;

/// 카드 응답 단건.
#[derive(Debug, Serialize)]
pub struct ListingCardResponse {
    /// 매물 ID.
    pub id: String,
    /// 제목.
    pub title: String,
    /// 매물 유형.
    pub listing_type: String,
    /// 거래 유형.
    pub transaction_type: String,
    /// 주가격 (원).
    pub price_krw: i64,
    /// 보증금 (원, 해당 시).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deposit_krw: Option<i64>,
    /// 월세 (원, 해당 시).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monthly_rent_krw: Option<i64>,
    /// 면적 (m²).
    pub area_m2: f64,
    /// 썸네일 URL (SP6-iii 이후 채워짐).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thumbnail_url: Option<String>,
    /// 조회수.
    pub view_count: i64,
    /// 즐겨찾기 수.
    pub bookmark_count: i64,
    /// 본 viewer 가 즐겨찾기 한 매물인지 (SP6-iii).
    pub is_bookmarked: bool,
    /// 등록일 (RFC 3339).
    pub created_at: DateTime<Utc>,
}

/// 페이지네이션 포함 응답.
#[derive(Debug, Serialize)]
pub struct ListingsResponse {
    /// 카드 list.
    pub listings: Vec<ListingCardResponse>,
    /// 전체 매물 수 (필터 적용 후).
    pub total: u64,
    /// 현재 페이지 (0-indexed).
    pub page: u32,
    /// 페이지 크기.
    pub size: u32,
    /// 다음 페이지 존재 여부.
    pub has_next: bool,
}

/// The card list's own parameters; every other query parameter is a listing filter.
const PAGE_PARAMETERS: [&str; 4] = ["pnu", "page", "size", "sort"];

fn invalid_filter(title: &'static str, detail: String) -> ProblemResponse {
    problem(
        "listings/invalid-filter",
        title,
        StatusCode::BAD_REQUEST,
        Some(detail),
    )
}

fn parse_u32(name: &str, raw: Option<&str>) -> Result<Option<u32>, ProblemResponse> {
    raw.filter(|s| !s.is_empty())
        .map(|s| {
            s.parse::<u32>().map_err(|e| {
                invalid_filter("페이지 파라미터가 올바르지 않아요", format!("{name}: {e}"))
            })
        })
        .transpose()
}

/// `GET /listings` — 카드 list 검색 (인증 필수).
///
/// `pnu`, `page`, `size`, `sort` page the list; every other parameter is a listing filter from
/// the filter catalog (`crates/listing-domain/listing-filter-catalog.contract.json`), the same
/// filter the map markers and their count apply.
#[tracing::instrument(skip(state, auth, params))]
pub async fn get_listings(
    State(state): State<ListingsState>,
    Extension(auth): Extension<AuthenticatedUser>,
    Query(params): Query<Vec<(String, String)>>,
) -> Result<Json<ListingsResponse>, ProblemResponse> {
    let value = |name: &str| {
        params
            .iter()
            .rev()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    };

    // size 검증: 0 은 has_next 무한 루프를 유발, 100 초과는 서버 부하 방지.
    let size = parse_u32("size", value("size"))?.unwrap_or(20);
    if size == 0 || size > 100 {
        return Err(invalid_filter(
            "size 파라미터는 1~100 사이여야 해요",
            format!("got size={size}, allowed 1..=100"),
        ));
    }
    let page = parse_u32("page", value("page"))?.unwrap_or(0);

    let sort = match value("sort").filter(|s| !s.is_empty()) {
        None => CardSearchSort::default(),
        Some(raw) => CardSearchSort::ALL
            .into_iter()
            .find(|sort| sort.as_str() == raw)
            .ok_or_else(|| {
                invalid_filter("sort 값이 올바르지 않아요", format!("unknown sort: {raw}"))
            })?,
    };

    // ADR 0018 SP9 T4: 폴리곤 클릭 시 해당 필지 매물만.
    let pnu_filter = value("pnu")
        .filter(|s| !s.is_empty())
        .map(Pnu::try_new)
        .transpose()
        .map_err(|e| invalid_filter("pnu 가 유효하지 않아요", e.to_string()))?;

    let filter = ListingFilter::from_pairs(
        params
            .iter()
            .filter(|(key, _)| !PAGE_PARAMETERS.contains(&key.as_str()))
            .map(|(key, value)| (key.as_str(), value.as_str())),
    )
    .map_err(|e| invalid_filter("매물 필터 값이 올바르지 않아요", e.to_string()))?;

    let query = CardSearchQuery {
        pnu: pnu_filter,
        filter,
        page,
        size,
        sort,
        viewer_user_id: auth.user.id.clone(),
    };

    let (cards, total) = state
        .listing_repo
        .find_card_summaries(query)
        .await
        .map_err(|e| {
            // C1: DB 내부 정보(쿼리 구조, 테이블명 등)를 client 에 노출하지 않음.
            // 서버 log 에만 기록, 응답은 generic message.
            tracing::error!(error = %e, "listing DB query failed");
            problem(
                "listings/database",
                "매물 검색 중 오류가 발생했어요",
                StatusCode::INTERNAL_SERVER_ERROR,
                None, // production 보안 — DB internal 노출 금지
            )
        })?;

    let listings: Vec<ListingCardResponse> = cards
        .into_iter()
        .map(|c| ListingCardResponse {
            id: c.id.as_str().to_owned(),
            title: c.title,
            listing_type: c.listing_type.as_str().to_owned(),
            transaction_type: c.transaction_type.as_str().to_owned(),
            price_krw: c.price.as_i64(),
            deposit_krw: c.deposit.map(MoneyKrw::as_i64),
            monthly_rent_krw: c.monthly_rent.map(MoneyKrw::as_i64),
            area_m2: c.area_m2,
            thumbnail_url: c.thumbnail_url,
            view_count: c.view_count,
            bookmark_count: c.bookmark_count,
            is_bookmarked: c.is_bookmarked,
            created_at: c.created_at,
        })
        .collect();

    let has_next = (u64::from(page) + 1) * u64::from(size) < total;

    Ok(Json(ListingsResponse {
        listings,
        total,
        page,
        size,
        has_next,
    }))
}
