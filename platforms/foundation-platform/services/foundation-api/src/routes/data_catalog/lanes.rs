//! The AWS lanes and an operator's run-now of one.
//!
//! A lane's runs and their state are Dagster's own screen; this lists only what the job list
//! declares. A run-now is a row of the append-only ledger `catalog.operator_action`, under the
//! number of who asked: the AWS code location's sensor `operator_run_now`
//! (`orchestration/foundation_dagster/operator_requests.py`) starts `<lane_id>_job` once for it.

use axum::{extract::State, http::StatusCode};
use catalog_application::{RecordOperatorActionError, RecordOperatorActionInput};
use chrono::Utc;
use foundation_contracts::data_catalog::{AwsLanes, RunNowRecorded, RunNowRequest};
use service_shell::{Caller, Json, Path, Problem, Staff};

use super::super::Answer;
use crate::state::AppState;

#[utoipa::path(
    get,
    path = "/data-catalog/v1/lanes",
    operation_id = "awsLanes",
    responses(
        (status = 200, body = AwsLanes, description = "Every AWS lane the job list declares"),
    )
)]
pub(super) async fn lanes(State(state): State<AppState>) -> Json<AwsLanes> {
    Json(AwsLanes {
        lanes: state.release.lanes.clone(),
    })
}

#[utoipa::path(
    post,
    path = "/data-catalog/v1/lanes/{lane_id}/run-now",
    operation_id = "runLaneNow",
    params(("lane_id" = String, Path, description = "The lane's id in the AWS lanes of orchestration/jobs.v1.json")),
    request_body = RunNowRequest,
    responses(
        (status = 201, body = RunNowRecorded, description = "Recorded in the append-only ledger"),
    )
)]
pub(super) async fn run_now(
    caller: Caller<Staff>,
    State(state): State<AppState>,
    Path(lane_id): Path<String>,
    Json(body): Json<RunNowRequest>,
) -> Answer<(StatusCode, Json<RunNowRecorded>)> {
    if !state
        .release
        .lanes
        .iter()
        .any(|lane| lane.lane_id == lane_id)
    {
        return Err(Problem::new(
            StatusCode::NOT_FOUND,
            "no_such_lane",
            "그런 레인이 없습니다.",
        ));
    }
    let record = state
        .record_operator_action
        .execute(
            RecordOperatorActionInput {
                lane_id,
                reason: body.reason,
                actor: caller.staff_id.clone(),
            },
            Utc::now(),
        )
        .await
        .map_err(|error| match error {
            RecordOperatorActionError::Invalid(_) => Problem::new(
                StatusCode::UNPROCESSABLE_ENTITY,
                "bad_reason",
                "까닭은 한 줄로 1자에서 300자까지 적습니다.",
            ),
            RecordOperatorActionError::Ledger(ledger) => Problem::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "ledger_unavailable",
                "지금은 요청을 적을 수 없습니다. 아무것도 돌지 않습니다.",
            )
            .caused_by(ledger.to_string()),
        })?;
    Ok((
        StatusCode::CREATED,
        Json(RunNowRecorded {
            id: record.id.to_string(),
            lane_id: record.lane_id,
            actor: record.actor,
            requested_at: record.requested_at,
            expires_at: record.expires_at,
        }),
    ))
}
