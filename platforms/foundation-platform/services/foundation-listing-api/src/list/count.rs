//! How many listings the public's list has, how many the caller is only told of, and how many stand in each complex.

use axum::{extract::State as Shared, response::Response};
use serde::{Deserialize, Serialize};
use service_shell::{Json, Query};
use sqlx::{PgPool, QueryBuilder};
use utoipa::{IntoParams, ToSchema};

use super::{bounds, in_box, read, Narrowed};
use crate::{
    edition::Asks,
    visible::{self, Eye},
    Answer, AppState,
};

/// Where the count stops: a screen says `999+`.
const MOST: i64 = 1000;
/// How many of the squares [`squares`] counts by are in one degree.
const SQUARES_A_DEGREE: f64 = 20.0;

/// The squares of a fixed grid that `corners` touches, as one box. A locked listing is counted by them alone: by a box of
/// the caller's own, asked again and again a little narrower, the count would tell where it is.
fn squares([west, south, east, north]: [f64; 4]) -> [f64; 4] {
    let down = |degree: f64| (degree * SQUARES_A_DEGREE).floor() / SQUARES_A_DEGREE;
    let up = |degree: f64| ((degree * SQUARES_A_DEGREE).floor() + 1.0) / SQUARES_A_DEGREE;
    [down(west), down(south), up(east), up(north)]
}

/// 어느 매물을 셀까.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct Counted {
    /// 이 네모 안의 매물, `서,남,동,북` 의 경도와 위도. 없으면 전국.
    #[param(example = "127.1231,36.1231,127.1239,36.1239")]
    bbox: Option<String>,
    /// 목록과 같은 CQL2-JSON.
    filter: Option<String>,
}

/// 매물의 수.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub(crate) struct ListingCount {
    /// 부른 사람이 목록에서 보는 매물의 수. 1,000에서 세기를 멈춘다.
    count: i64,
    /// 1,000에서 멈췄나. 그러면 `999+` 로 보인다.
    more: bool,
    /// 인증한 사업자에게만 보여서 부른 사람은 보지 못하는 매물의 수. `filter` 를 따르지 않고, 네모에 걸치는 0.05도 칸
    /// 전부에서 센다. 모두 보는 사업자에게는 0.
    locked_count: i64,
}

impl ListingCount {
    /// How many of `narrowed` `eye` sees, and how many it is only told of near there.
    pub(super) async fn of(pool: &PgPool, eye: Eye, narrowed: &Narrowed) -> sqlx::Result<Self> {
        let mut sql = QueryBuilder::new("SELECT count, count >= ");
        sql.push_bind(MOST).push(
            " AS more, locked_count FROM (SELECT count(*) FROM (SELECT FROM listing.listing l WHERE ",
        );
        visible::to(eye, &mut sql);
        narrowed.condition(&mut sql);
        sql.push(" LIMIT ")
            .push_bind(MOST)
            .push(") s) seen, (SELECT count(*) AS locked_count FROM listing.listing l WHERE ");
        visible::locked(eye, &mut sql);
        in_box(narrowed.within.map(squares), &mut sql);
        sql.push(") locked");
        sql.build_query_as().fetch_one(pool).await
    }
}

/// 목록의 매물 수와, 잠겨서 보이지 않는 매물의 수.
#[utoipa::path(
    get,
    path = "/v1/listings/count",
    operation_id = "listingCount",
    params(Counted),
    responses((status = 200, description = "수.", body = ListingCount))
)]
pub(crate) async fn count(
    Shared(state): Shared<AppState>,
    asks: Asks,
    Query(Counted { bbox, filter }): Query<Counted>,
) -> Answer<Response> {
    let filter = read(filter.as_deref(), &state.properties)?;
    let within = bounds(bbox.as_deref())?;
    let narrowed = Narrowed {
        within,
        filter,
        ..Narrowed::default()
    };
    let (pool, narrowed) = (&state.pool, &narrowed);
    asks.answered(&state, |eye| async move {
        Ok(Json(ListingCount::of(pool, eye, narrowed).await?))
    })
    .await
}

/// 어느 매물을 단지마다 셀까.
#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub(crate) struct CountedByComplex {
    /// 목록과 같은 CQL2-JSON.
    filter: Option<String>,
}

/// 한 단지 안에 있는 매물의 수.
#[derive(Debug, Serialize, ToSchema, sqlx::FromRow)]
pub(crate) struct ComplexListingCount {
    /// 단지. 구역으로 나눠 그린 단지면 그 구역의 번호.
    enclosing_complex_id: String,
    /// 부른 사람이 목록에서 보는 매물의 수.
    count: i64,
}

/// 단지마다 그 경계 안에 있는 매물의 수. 매물이 없는 단지는 없다.
#[utoipa::path(
    get,
    path = "/v1/listings/complex-counts",
    operation_id = "listingComplexCounts",
    params(CountedByComplex),
    responses((status = 200, description = "단지마다의 수.", body = Vec<ComplexListingCount>))
)]
pub(crate) async fn by_complex(
    Shared(state): Shared<AppState>,
    asks: Asks,
    Query(CountedByComplex { filter }): Query<CountedByComplex>,
) -> Answer<Response> {
    let filter = read(filter.as_deref(), &state.properties)?;
    let pool = &state.pool;
    asks.answered(&state, |eye| async move {
        let mut sql = QueryBuilder::new(
            "SELECT l.enclosing_complex_id, count(*) AS count FROM listing.listing l \
             WHERE l.enclosing_complex_id IS NOT NULL AND ",
        );
        visible::to(eye, &mut sql);
        let narrowed = Narrowed {
            filter,
            ..Narrowed::default()
        };
        narrowed.condition(&mut sql);
        sql.push(" GROUP BY 1 ORDER BY 1");
        let counts: Vec<ComplexListingCount> = sql.build_query_as().fetch_all(pool).await?;
        Ok(Json(counts))
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::squares;

    #[test]
    fn a_box_is_widened_to_the_squares_it_touches() {
        let whole = [7.1, 36.1, 7.15, 36.15];
        for within in [
            [7.1231, 36.1231, 7.1239, 36.1239],
            [7.1001, 36.1001, 7.1499, 36.1499],
            [7.1231, 36.1231, 7.1231, 36.1231],
        ] {
            let near = squares(within)
                .iter()
                .zip(whole)
                .all(|(a, b)| (a - b).abs() < 1e-9);
            assert!(near, "{within:?}");
        }
        assert!(squares([-0.01, -0.01, 0.0, 0.0])[0] < -0.049);
    }
}
