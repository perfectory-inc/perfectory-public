//! What each source's data is like now.
//!
//! Dagster's incident sensor judges and writes one row, `catalog.data_status`
//! (`orchestration/foundation_dagster/data_status.py`); this reads it with the Bronze ledger's newest dates and judges
//! only whether the row is recent. An old one says nothing of now, so it is not shown as if it did.

use std::collections::BTreeMap;
use std::sync::Arc;

use axum::extract::State;
use axum::Json;
use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use foundation_contracts::data_catalog::{DataState, DataStatus, DataStatusSource, DataStatusStep};
use foundation_contracts::error::InternalApiErrorResponse;
use serde::Deserialize;

use super::{ApiError, AppState};
use crate::state::{DATA_STATUS_SQL, NEWEST_DELIVERY_SQL};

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

fn answer(
    row: Option<(DateTime<Utc>, Judged)>,
    newest: Vec<(String, DateTime<Utc>, Option<NaiveDate>)>,
    now: DateTime<Utc>,
) -> DataStatus {
    let (judged_at, judged) = row.map_or_else(
        || (None, Judged::default()),
        |(judged_at, judged)| (Some(judged_at), judged),
    );
    let mut sources = judged.sources;
    for (slug, newest_at, as_of) in newest {
        if let Some(source) = sources.get_mut(&slug) {
            source.newest_at = Some(newest_at);
            source.as_of = as_of;
        }
    }
    DataStatus {
        judged_at,
        current: judged_at.is_some_and(|judged_at| now - judged_at <= CURRENT_FOR),
        paused: judged.paused,
        sources,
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
    let newest = sqlx::query_as(NEWEST_DELIVERY_SQL)
        .fetch_all(&pool)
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
    Ok(Json(answer(row, newest, Utc::now())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn judged() -> Result<Judged, serde_json::Error> {
        serde_json::from_value(serde_json::json!({
            "paused": null,
            "sources": {"x__port": {"name": "항만", "cadence": "해마다", "screens": [], "state": "ok", "why": "", "lane": "x_collect"}},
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
            assert_eq!(answer(row.transpose()?, vec![], now).current, current);
        }
        assert!(!answer(None, vec![], now).current, "never judged");
        Ok(())
    }

    #[test]
    fn a_source_carries_the_ledgers_newest_dates() -> Result<(), serde_json::Error> {
        let now = DateTime::<Utc>::UNIX_EPOCH;
        let newest = vec![(
            "x__port".to_owned(),
            now,
            NaiveDate::from_ymd_opt(1970, 1, 1),
        )];
        let status = answer(Some((now, judged()?)), newest, now);
        let port = status.sources.get("x__port");
        assert_eq!(port.and_then(|port| port.newest_at), Some(now));
        assert_eq!(
            port.and_then(|port| port.as_of),
            NaiveDate::from_ymd_opt(1970, 1, 1)
        );
        Ok(())
    }
}
