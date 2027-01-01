//! What each source's data is like now.
//!
//! Dagster's incident sensor judges and writes one row, `catalog.data_status`
//! (`orchestration/foundation_dagster/data_status.py`); this reads it and judges only whether the row is recent. An old
//! one says nothing of now, so it is not shown as if it did.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use chrono::{DateTime, TimeDelta, Utc};
use foundation_contracts::data_catalog::{DataState, DataStatus, DataStatusSource, DataStatusStep};
use foundation_contracts::error::InternalApiErrorResponse;
use serde::Deserialize;

use super::{ApiError, AppState};
use crate::state::DATA_STATUS_SQL;

/// The sensor judges once a minute; ten minutes without a judgement is a judge that stopped.
const CURRENT_FOR: TimeDelta = TimeDelta::minutes(10);

/// The row's document, as `data_status.py` `judge` writes it.
#[derive(Default, Deserialize)]
struct Judged {
    paused: Option<String>,
    sources: BTreeMap<String, DataStatusSource>,
    steps: Vec<DataStatusStep>,
    datasets: BTreeMap<String, DataState>,
}

fn answer(row: Option<(DateTime<Utc>, Judged)>, now: DateTime<Utc>) -> DataStatus {
    let (judged_at, judged) = row.map_or_else(
        || (None, Judged::default()),
        |(judged_at, judged)| (Some(judged_at), judged),
    );
    DataStatus {
        judged_at,
        current: judged_at.is_some_and(|judged_at| now - judged_at <= CURRENT_FOR),
        paused: judged.paused,
        sources: judged.sources,
        steps: judged.steps,
        datasets: judged.datasets,
    }
}

fn unavailable(error: &sqlx::Error) -> ApiError {
    tracing::error!(%error, "data status unavailable");
    ApiError::Unavailable("the data status could not be read".to_owned())
}

#[utoipa::path(
    get,
    path = "/data-catalog/v1/data-status",
    operation_id = "dataStatus",
    responses(
        (status = 200, body = DataStatus, description = "Every source's state as last judged, and whether that is recent"),
        (status = 401, description = "Staff identity credential is missing or invalid"),
        (status = 403, description = "Principal may not read metadata"),
        (status = 500, description = "The judged row is not one this release reads", body = InternalApiErrorResponse),
        (status = 503, description = "The database could not be read", body = InternalApiErrorResponse),
    )
)]
pub(super) async fn data_status(
    State(state): State<Arc<AppState>>,
) -> Result<Json<DataStatus>, ApiError> {
    let pool = state.database_pool();
    let row: Option<(DateTime<Utc>, serde_json::Value)> = sqlx::query_as(DATA_STATUS_SQL)
        .fetch_optional(&pool)
        .await
        .map_err(|error| unavailable(&error))?;
    let row = row
        .map(|(judged_at, document)| {
            serde_json::from_value(document)
                .map(|judged| (judged_at, judged))
                .map_err(|error| {
                    ApiError::Internal(format!("cannot read the data status: {error}"))
                })
        })
        .transpose()?;
    Ok(Json(answer(row, Utc::now())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged() -> Result<Judged, serde_json::Error> {
        serde_json::from_value(serde_json::json!({
            "paused": null,
            "sources": {"x__port": {"name": "항만", "cadence": "해마다", "screens": [], "state": "ok", "why": "", "lane": "x_collect",
                "newest_at": "1970-01-01T00:00:00Z", "as_of": "1970-01-01"}, "x__api": {"name": "항구", "cadence": null,
                "screens": [], "state": "not_collected", "why": "같은 파일이 있다.", "lane": null}},
            "steps": [],
            "datasets": {"silver-port": "ok"}
        }))
    }

    #[test]
    fn a_judgement_older_than_ten_minutes_or_none_is_not_current() -> Result<(), serde_json::Error>
    {
        let now = DateTime::<Utc>::UNIX_EPOCH + TimeDelta::days(1);
        let at = |minutes| Some(now - TimeDelta::minutes(minutes));
        for (judged_at, current) in [(at(2), true), (at(11), false)] {
            let row = judged_at.map(|judged_at| judged().map(|judged| (judged_at, judged)));
            assert_eq!(answer(row.transpose()?, now).current, current);
        }
        assert!(!answer(None, now).current, "never judged");
        Ok(())
    }

    #[test]
    fn a_source_carries_the_rows_dates_and_one_without_any_is_read_too(
    ) -> Result<(), serde_json::Error> {
        let now = DateTime::<Utc>::UNIX_EPOCH;
        let status = answer(Some((now, judged()?)), now);
        let dates = |slug| {
            status
                .sources
                .get(slug)
                .map(|source| (source.newest_at, source.as_of))
        };
        assert_eq!(dates("x__port"), Some((Some(now), Some(now.date_naive()))));
        assert_eq!(dates("x__api"), Some((None, None)));
        Ok(())
    }
}
