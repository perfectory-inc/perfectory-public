//! How many listings the public's list has, and how many the caller is only told of.

use axum::extract::State as Shared;
use serde::{Deserialize, Serialize};
use service_shell::{Caller, GuestOrMember, Json, Query};
use sqlx::QueryBuilder;
use utoipa::{IntoParams, ToSchema};

use super::{bounds, in_box, narrowed, read};
use crate::{visible, Answer, AppState};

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
    caller: Caller<GuestOrMember>,
    Query(Counted { bbox, filter }): Query<Counted>,
) -> Answer<Json<ListingCount>> {
    let reader = caller.member.as_ref().map(|member| member.member_id);
    let filter = read(filter.as_deref(), &state.properties)?;
    let within = bounds(bbox.as_deref())?;
    let mut sql = QueryBuilder::new("SELECT count, count >= ");
    sql.push_bind(MOST).push(
        " AS more, locked_count FROM (SELECT count(*) FROM (SELECT FROM listing.listing l WHERE ",
    );
    visible::to(reader, visible::OUT_ONE_BY_ONE, &mut sql);
    narrowed(None, within, filter.as_ref(), &mut sql);
    sql.push(" LIMIT ")
        .push_bind(MOST)
        .push(") s) seen, (SELECT count(*) AS locked_count FROM listing.listing l WHERE ");
    visible::locked(reader, &mut sql);
    in_box(within.map(squares), &mut sql);
    sql.push(") locked");
    Ok(Json(sql.build_query_as().fetch_one(&state.pool).await?))
}

#[cfg(test)]
mod tests {
    use super::squares;

    #[test]
    fn a_box_is_widened_to_the_squares_it_touches() {
        let whole = [127.1, 36.1, 127.15, 36.15];
        for within in [
            [127.1231, 36.1231, 127.1239, 36.1239],
            [127.1001, 36.1001, 127.1499, 36.1499],
            [127.1231, 36.1231, 127.1231, 36.1231],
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
