//! The map's tiles: how many of the listings a caller sees are where, the list's filter applied.

use std::f64::consts::PI;

use axum::{extract::State as Shared, http::header::CONTENT_TYPE, response::Response};
use serde::Deserialize;
use service_shell::{Path, Query};
use sqlx::{Postgres, QueryBuilder};
use utoipa::IntoParams;

use super::{filter::Filter, read};
use crate::{
    edition::Asks,
    refusal::Reason,
    visible::{self, Eye},
    Answer, AppState,
};

/// The deepest zoom a tile is asked at.
const MAX_ZOOM: u8 = 22;
/// The zoom from which a tile holds each parcel by itself; before it, the listings of one cell are one feature.
const PARCELS_FROM_ZOOM: u8 = 14;
/// A tile's side in its own units, and a cell's: four cells across, about 128 pixels each, so that two circles of the map
/// do not lie over each other.
const EXTENT: i32 = 4096;
const CELL: i32 = EXTENT / 4;

/// The corners of the tile `x`, `y` where the world is `across` tiles wide, west, south, east and north in degrees, a hair
/// wider: which of two tiles a point on their edge is of is told by where it falls.
fn corners(across: f64, x: u32, y: u32) -> [f64; 4] {
    const HAIR: f64 = 1e-9;
    let longitude = |x: f64| (x / across).mul_add(360.0, -180.0);
    let latitude = |y: f64| (PI * (1.0 - 2.0 * y / across)).sinh().atan().to_degrees();
    let (x, y) = (f64::from(x), f64::from(y));
    [
        longitude(x) - HAIR,
        latitude(y + 1.0) - HAIR,
        longitude(x + 1.0) + HAIR,
        latitude(y) + HAIR,
    ]
}

/// 어느 매물을 셀까.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Counted {
    /// 목록과 같은 CQL2-JSON.
    filter: Option<String>,
}

/// 지도 한 칸의 매물: 층 `listings` 에 점마다 `count`, 하나면 `listing_id`, 모두 한 땅에 있으면 그 땅의 지금 번호 `pnu`.
///
/// 확대 14부터는 땅마다 점 하나, 그 전에는 칸을 4×4 로 나눠 묶는다. 번호가 달라도 지금 한 자리에 선 땅이면 한 점이다.
/// 매물 하나는 한 확대에서 한 칸에만 있어 보이는 칸의 수를 더하면 맞는다. 매물이 없는 칸은 빈 답이다.
///
/// 값표에 적을 것은 매물이 하나인 점에는 어느 확대에서나, 여럿인 점에는 확대 14부터 가장 새로 공개한 매물의 것으로
/// 있다: `category`, `deal_type`, `sale_price_krw`, `deposit_krw`, `monthly_rent_krw`, `area_m2` 와 그것이 땅인지
/// 건물인지(`area_of`: `land`·`floor`). 모르는 값은 없다.
#[utoipa::path(
    get,
    path = "/v1/listings/tiles/{z}/{x}/{y}",
    operation_id = "listingTile",
    params(
        ("z" = u8, Path, description = "확대.", maximum = 22),
        ("x" = u32, Path, description = "가로."),
        ("y" = u32, Path, description = "세로."),
        Counted,
    ),
    responses((status = 200, description = "Mapbox 벡터 타일.", body = Vec<u8>, content_type = "application/vnd.mapbox-vector-tile"))
)]
pub(crate) async fn tile(
    Shared(state): Shared<AppState>,
    asks: Asks,
    Path((z, x, y)): Path<(u8, u32, u32)>,
    Query(Counted { filter }): Query<Counted>,
) -> Answer<Response> {
    if z > MAX_ZOOM || x >> z != 0 || y >> z != 0 {
        return Err(Reason::NoSuchTile.into());
    }
    let filter = read(filter.as_deref(), &state.properties)?;
    let pool = &state.pool;
    asks.answered(&state, |eye| async move {
        let mut sql = drawn((z, x, y), eye, filter.as_ref());
        let bytes: Vec<u8> = sql.build_query_scalar().fetch_one(pool).await?;
        let kind = [(CONTENT_TYPE, "application/vnd.mapbox-vector-tile")];
        Ok((kind, bytes))
    })
    .await
}

/// The tile of the listings `eye` sees that `filter` keeps.
fn drawn(
    (z, x, y): (u8, u32, u32),
    eye: Eye,
    filter: Option<&Filter>,
) -> QueryBuilder<'static, Postgres> {
    let (by, told) = if z < PARCELS_FROM_ZOOM {
        (
            format!("floor(across / {CELL}), floor(down / {CELL})"),
            "CASE WHEN count(*) = 1 THEN any_value(listing_id) END",
        )
    } else {
        (
            "land".to_owned(),
            "(array_agg(listing_id ORDER BY published_at DESC, listing_id DESC))[1]",
        )
    };
    let across = f64::from(1_u32 << z);
    let [west, south, east, north] = corners(across, x, y);
    // Its box as numbers, not asked of the database: the planner tells by them how many listings are in it.
    let mut sql = QueryBuilder::new(format!(
        "WITH placed AS (SELECT l.listing_id, l.now_at[1] AS land, l.pnu, l.published_at, \
             ((public.ST_X(l.point) + 180) / 360 * {across} - {x}) * {EXTENT} AS across, \
             ((1 - asinh(tan(radians(public.ST_Y(l.point)))) / pi()) / 2 * {across} - {y}) * {EXTENT} AS down \
             FROM listing.listing l WHERE l.point OPERATOR(public.&&) \
                 public.ST_MakeEnvelope({west}, {south}, {east}, {north}, 4326) AND "
    ));
    visible::to(eye, &mut sql);
    if let Some(filter) = filter {
        sql.push(" AND ");
        filter.condition(&mut sql);
    }
    sql.push(format!(
        "), \
         dot AS (SELECT public.ST_MakePoint(round(avg(across)), round(avg(down))) AS geom, count(*)::integer AS count, \
             {told} AS told, CASE WHEN min(land COLLATE \"C\") = max(land COLLATE \"C\") THEN min(pnu COLLATE \"C\") END AS pnu \
             FROM placed WHERE across >= 0 AND across < {EXTENT} AND down >= 0 AND down < {EXTENT} GROUP BY {by}), \
         feature AS (SELECT d.geom, d.count, CASE WHEN d.count = 1 THEN d.told::text END AS listing_id, d.pnu, \
             t.filterable->>'category' AS category, t.filterable->>'deal_type' AS deal_type, \
             (t.filterable->>'sale_price_krw')::float8 AS sale_price_krw, (t.filterable->>'deposit_krw')::float8 AS deposit_krw, \
             (t.filterable->>'monthly_rent_krw')::float8 AS monthly_rent_krw, t.main_area_m2 AS area_m2, \
             CASE WHEN t.main_area_m2 IS NOT NULL THEN CASE WHEN t.filterable ? 'form' THEN 'floor' ELSE 'land' END END AS area_of \
             FROM dot d LEFT JOIN listing.listing t ON t.listing_id = d.told) \
         SELECT coalesce(public.ST_AsMVT(feature, 'listings', {EXTENT}, 'geom'), '') FROM feature"
    ));
    sql
}

#[cfg(test)]
mod tests {
    use super::corners;

    #[test]
    fn a_tile_is_its_box_on_the_earth() {
        let near = |a: [f64; 4], b: [f64; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-6);
        let edge = 85.051_128_779_806_59;
        assert!(near(corners(1.0, 0, 0), [-180.0, -edge, 180.0, edge]));
        assert!(near(
            corners(32.0, 27, 12),
            [
                123.75,
                31.952_162_238_024_975,
                135.0,
                40.979_898_069_620_155
            ]
        ));
    }
}
