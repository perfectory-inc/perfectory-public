//! The listings a caller sees: the public's by the filter or at a parcel, and a member's own and their office's.

pub mod count;
pub mod filter;
pub mod tile;

use std::str::FromStr;

use axum::{
    extract::State as Shared,
    response::{IntoResponse, Response},
};
use chrono::{DateTime, Utc};
use foundation_shared_kernel::pnu::is_pnu;
use serde::{Deserialize, Serialize};
use service_shell::{Json, PageQuery, Query};
use sqlx::{Postgres, QueryBuilder};
use utoipa::{IntoParams, ToSchema};
use uuid::Uuid;

use crate::{
    edition::Asks,
    listing::view::{self, ListingView, OwnRow, PublicRow},
    refusal::Reason,
    visible::{self, Eye},
    Answer, AppState,
};
use count::ListingCount;
use filter::{Filter, Properties};

/// 누구의 매물을 볼까.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Whose {
    /// 내가 담당하는 매물과 내가 맡긴 매물.
    Mine,
    /// 내가 속한 사무소와 사업자의 매물 모두와 내가 맡긴 매물.
    Organization,
}

/// 공개된 매물의 차례. 값을 모르는 매물은 맨 뒤다.
#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, ToSchema)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Sort {
    /// 새로 공개한 것부터.
    #[default]
    Newest,
    /// 값이 낮은 것부터: 매매가, 임대는 월세.
    PriceAsc,
    /// 값이 높은 것부터.
    PriceDesc,
    /// 넓은 것부터: 건물을 내놓았으면 건물 면적, 아니면 토지 면적.
    AreaDesc,
    /// ㎡당 값이 낮은 것부터(`unit_price`).
    UnitPriceAsc,
}

impl Sort {
    /// What of a listing `l` it goes by, never null, and which way.
    fn by(self) -> (String, &'static str) {
        let (column, last, way) = match self {
            Self::Newest => return ("l.published_at".to_owned(), "DESC"),
            Self::PriceAsc => ("price_krw", "Infinity", "ASC"),
            Self::PriceDesc => ("price_krw", "-Infinity", "DESC"),
            Self::AreaDesc => ("main_area_m2", "-Infinity", "DESC"),
            Self::UnitPriceAsc => ("unit_price_krw", "Infinity", "ASC"),
        };
        (
            format!("coalesce(l.{column}, '{last}'::double precision)"),
            way,
        )
    }

    /// Where `row` is in this order ([`At`]).
    fn at(self, row: &PublicRow) -> String {
        let value = match self {
            Self::Newest => return at(row.published_at.unwrap_or_default(), row.listing_id),
            Self::PriceAsc => row.price_krw.unwrap_or(f64::INFINITY),
            Self::PriceDesc => row.price_krw.unwrap_or(f64::NEG_INFINITY),
            Self::AreaDesc => row.main_area_m2.unwrap_or(f64::NEG_INFINITY),
            Self::UnitPriceAsc => row.unit_price_krw().unwrap_or(f64::INFINITY),
        };
        format!("{value}.{}", row.listing_id)
    }
}

/// Where a page ended: what the list goes by there and the listing, `<value>.<listing id>`. The token says the value, so
/// that the next page goes on there though the listing has changed or gone, and nothing is read of a listing a caller names.
type At<T> = (T, Uuid);

fn at(time: DateTime<Utc>, listing_id: Uuid) -> String {
    format!("{}.{listing_id}", time.timestamp_micros())
}

fn read_at<T: FromStr>(token: &str) -> Option<At<T>> {
    let (value, listing_id) = token.rsplit_once('.')?;
    Some((value.parse().ok()?, listing_id.parse().ok()?))
}

fn read_time(token: &str) -> Option<At<DateTime<Utc>>> {
    let (micros, listing_id) = read_at(token)?;
    Some((DateTime::from_timestamp_micros(micros)?, listing_id))
}

/// `text`, `서,남,동,북`, as its four numbers.
fn corners(text: &str) -> Option<[f64; 4]> {
    let read: Result<Vec<f64>, _> = text.split(',').map(|part| part.trim().parse()).collect();
    let corners: [f64; 4] = read.ok()?.try_into().ok()?;
    let [west, south, east, north] = corners;
    (-180.0 <= west
        && west <= east
        && east <= 180.0
        && -90.0 <= south
        && south <= north
        && north <= 90.0)
        .then_some(corners)
}

/// [`corners`] of what a caller asked, if they asked for a box.
fn bounds(text: Option<&str>) -> Result<Option<[f64; 4]>, Reason> {
    text.map(|text| {
        corners(text)
            .ok_or_else(|| Reason::BadFilter("bbox 는 서,남,동,북 네 숫자입니다.".to_owned()))
    })
    .transpose()
}

/// 어느 매물을 볼까.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Asked {
    /// 없으면 공개된 매물. 있으면 상태와 상관없이 그 매물들의 가장 새 판이고, 마지막에 고친 것부터다.
    #[param(inline)]
    view: Option<Whose>,
    /// 이 네모 안의 매물, `서,남,동,북` 의 경도와 위도.
    #[param(example = "127.1231,36.1231,127.1239,36.1239")]
    bbox: Option<String>,
    /// 공개된 매물의 차례. 없으면 `newest`. `view` 와 같이 쓰지 않는다.
    #[param(inline)]
    sort: Option<Sort>,
    /// 이 땅에 있는 매물. 옛 번호로 물어도 지금 번호로 물어도 같고, 나뉘거나 합쳐져 끝난 땅의 매물은 지금 그 자리에 선
    /// 필지에 있다.
    #[param(pattern = "^[0-9]{19}$")]
    pnu: Option<String>,
    /// CQL2-JSON. 매물의 칸(계약의 `x-listing.filter`)과 땅의 칸(필터 목록의 `places`)을 쓴다.
    filter: Option<String>,
}

/// `text` as a filter, if there is one.
pub(crate) fn read(text: Option<&str>, properties: &Properties) -> Result<Option<Filter>, Reason> {
    text.map(|text| Filter::parse(text, properties).map_err(Reason::BadFilter))
        .transpose()
}

/// Narrows the listings `l` to those in the box `within`.
fn in_box(within: Option<[f64; 4]>, sql: &mut QueryBuilder<'_, Postgres>) {
    if let Some(corners) = within {
        sql.push(" AND l.point OPERATOR(public.&&) public.ST_MakeEnvelope(");
        for corner in corners {
            sql.push_bind(corner).push(", ");
        }
        sql.push("4326)");
    }
}

/// Which listings a caller asks for, of those they see.
#[derive(Debug, Default)]
struct Narrowed {
    /// With a parcel at one of these.
    places: Option<Vec<String>>,
    /// In this box.
    within: Option<[f64; 4]>,
    /// That this keeps.
    filter: Option<Filter>,
}

impl Narrowed {
    /// Narrows the listings `l` to these.
    fn condition(&self, sql: &mut QueryBuilder<'_, Postgres>) {
        in_box(self.within, sql);
        if let Some(places) = &self.places {
            sql.push(" AND l.now_at && ").push_bind(places.clone());
        }
        if let Some(filter) = &self.filter {
            sql.push(" AND ");
            filter.condition(sql);
        }
    }
}

/// Adds the listings of `whose` for `member`, the last changed first, after `after`.
fn of_member(
    whose: Whose,
    member: Uuid,
    after: Option<At<DateTime<Utc>>>,
    sql: &mut QueryBuilder<'_, Postgres>,
) {
    sql.push("WHERE (");
    visible::entrusted_by(member, sql);
    match whose {
        Whose::Mine => {
            // Who is in charge is asked of the few listings an index finds, never of all.
            sql.push(
                " OR (l.organization_id = ANY (ARRAY( \
                     SELECT organization_id FROM member.membership_current WHERE member_id = ",
            )
            .push_bind(member)
            .push(")) OR l.organization_id IS NULL AND l.owner_member_id = ")
            .push_bind(member)
            .push(") AND member.in_charge(l.organization_id, l.owner_member_id) = ")
            .push_bind(member)
            .push(")");
        }
        Whose::Organization => {
            // An index answers this beside the `OR`, and not an `IN`.
            sql.push(" OR l.organization_id = ANY (ARRAY(SELECT organization_id FROM member.membership_current WHERE member_id = ")
                .push_bind(member)
                .push(")))");
        }
    }
    if let Some((updated_at, listing_id)) = after {
        sql.push(" AND (l.updated_at, l.listing_id) < (")
            .push_bind(updated_at)
            .push(", ")
            .push_bind(listing_id)
            .push(")");
    }
}

/// 매물 목록의 한 쪽.
#[derive(Debug, Serialize, ToSchema)]
pub(crate) struct ListingPage {
    /// 이 쪽의 매물.
    items: Vec<ListingView>,
    /// 다음 쪽을 부르는 말. 마지막 쪽이면 null.
    #[schema(required = true)]
    next_page_token: Option<String>,
    /// 모두 몇인가. 공개된 매물의 첫 쪽에만 있고, 다음 쪽과 `view` 나 `pnu` 로 물은 목록에서는 null.
    #[schema(required = true)]
    count: Option<ListingCount>,
}

/// 매물의 목록: 공개된 것은 `sort` 의 차례로, 내 것은 마지막에 고친 것부터.
#[utoipa::path(
    get,
    path = "/v1/listings",
    operation_id = "listings",
    params(Asked, PageQuery),
    responses((status = 200, description = "한 쪽.", body = ListingPage))
)]
pub(crate) async fn list(
    Shared(state): Shared<AppState>,
    asks: Asks,
    Query(asked): Query<Asked>,
    Query(page): Query<PageQuery>,
) -> Answer<Response> {
    let filter = read(asked.filter.as_deref(), &state.properties)?;
    let within = bounds(asked.bbox.as_deref())?;
    if asked.view.is_some() && asked.sort.is_some() {
        return Err(Reason::BadFilter("sort 는 공개된 매물의 차례입니다.".to_owned()).into());
    }
    let places = match &asked.pnu {
        Some(pnu) if is_pnu(pnu) => {
            let registry = state.places.as_ref().ok_or(Reason::LandUntold)?;
            Some(registry.at(pnu).await.ok_or(Reason::LandUntold)?)
        }
        Some(_) => return Err(Reason::BadFilter("pnu 는 숫자 19자리입니다.".to_owned()).into()),
        None => None,
    };
    let narrowed = Narrowed {
        places,
        within,
        filter,
    };
    if let Some(whose) = asked.view {
        let member = asks.reader.ok_or(Reason::NotAMember)?;
        let own = own(&state, whose, member, &narrowed, &page).await?;
        return Ok(own.into_response());
    }
    let sort = asked.sort.unwrap_or_default();
    // Where a parcel is now, the registry says; and the photo of a listing not everyone sees has an address for a while.
    if asked.pnu.is_some() || asks.reader.is_some() {
        let eye = asks.reader.map_or(Eye::Anyone, Eye::Own);
        let seen = public(&state, eye, &narrowed, sort, &page).await?;
        return Ok(seen.into_response());
    }
    asks.answered(&state, |eye| public(&state, eye, &narrowed, sort, &page))
        .await
}

/// A page of `member`'s own, the last changed first.
async fn own(
    state: &AppState,
    whose: Whose,
    member: Uuid,
    narrowed: &Narrowed,
    page: &PageQuery,
) -> Answer<Json<ListingPage>> {
    let mut sql = QueryBuilder::new("");
    view::select_own(Some(member), &mut sql);
    of_member(whose, member, page.after_as(read_time)?, &mut sql);
    narrowed.condition(&mut sql);
    sql.push(" ORDER BY l.updated_at DESC, l.listing_id DESC LIMIT ")
        .push_bind(page.read());
    let rows: Vec<OwnRow> = sql.build_query_as().fetch_all(&state.pool).await?;
    let page = page.page(rows, |row| at(row.updated_at, row.listing_id));
    let mut items = Vec::with_capacity(page.items.len());
    for row in page.items {
        items.push(row.view(state, 1).await?);
    }
    Ok(Json(ListingPage {
        items,
        next_page_token: page.next_page_token,
        count: None,
    }))
}

/// A page of what `eye` sees of the listings that are out, in the order of `sort`.
async fn public(
    state: &AppState,
    eye: Eye,
    narrowed: &Narrowed,
    sort: Sort,
    page: &PageQuery,
) -> Answer<Json<ListingPage>> {
    let mut sql = QueryBuilder::new("");
    view::select_public(&mut sql);
    sql.push("WHERE ");
    visible::to(eye, &mut sql);
    narrowed.condition(&mut sql);
    let (by, way) = sort.by();
    let past = format!(
        " AND ({by}, l.listing_id) {} (",
        if way == "ASC" { ">" } else { "<" }
    );
    if sort == Sort::Newest {
        if let Some((published_at, listing_id)) = page.after_as(read_time)? {
            sql.push(past).push_bind(published_at).push(", ");
            sql.push_bind(listing_id).push(")");
        }
    } else if let Some((value, listing_id)) = page.after_as(read_at::<f64>)? {
        sql.push(past).push_bind(value).push(", ");
        sql.push_bind(listing_id).push(")");
    }
    sql.push(format!(" ORDER BY {by} {way}, l.listing_id {way} LIMIT "))
        .push_bind(page.read());
    let rows: Vec<PublicRow> = sql.build_query_as().fetch_all(&state.pool).await?;
    // Of a parcel no one is told that there are locked ones: they are told of by the squares of a grid alone.
    let count = if page.page_token.is_none() && narrowed.places.is_none() {
        Some(ListingCount::of(&state.pool, eye, narrowed).await?)
    } else {
        None
    };
    let page = page.page(rows, |row| sort.at(row));
    let mut items = Vec::with_capacity(page.items.len());
    for row in page.items {
        items.push(row.view(state, 1).await?);
    }
    Ok(Json(ListingPage {
        items,
        next_page_token: page.next_page_token,
        count,
    }))
}

#[cfg(test)]
mod tests {
    use chrono::DateTime;
    use uuid::Uuid;

    use super::{at, corners, read_at, read_time};

    #[test]
    fn a_page_goes_on_exactly_where_its_token_says() {
        let listing = Uuid::from_u128(1);
        let time = DateTime::from_timestamp_micros(1_700_000_000_123_456).unwrap_or_default();
        assert_eq!(read_time(&at(time, listing)), Some((time, listing)));
        for value in [0.1 + 0.2, 1e9, -0.5, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(
                read_at(&format!("{value}.{listing}")),
                Some((value, listing))
            );
        }
        for wrong in ["", "1", &listing.to_string(), "x.y"] {
            assert_eq!(read_at::<f64>(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn a_box_is_four_numbers_from_the_south_west_to_the_north_east() {
        assert_eq!(
            corners("127.1231,36.1231, 127.1239,36.1239"),
            Some([127.1231, 36.1231, 127.1239, 36.1239])
        );
        for text in [
            "",
            "1,2,3",
            "1,2,3,4,5",
            "3,2,1,4",
            "1,4,3,2",
            "1,2,3,x",
            "NaN,2,3,4",
            "1,2,181,4",
        ] {
            assert_eq!(corners(text), None, "{text}");
        }
    }
}
