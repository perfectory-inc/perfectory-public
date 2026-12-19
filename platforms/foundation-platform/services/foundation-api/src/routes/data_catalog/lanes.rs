//! The AWS lanes and an operator's run-now of one (root ADR-0282 2026-12-11 addendum).
//!
//! A lane's runs and their state are Dagster's own screen; this lists only what the job list
//! declares. A run-now is a row of the append-only ledger `catalog.operator_action`, under a staff
//! identity: the AWS code location's sensor `operator_run_now`
//! (`orchestration/foundation_dagster/operator_requests.py`) starts `<lane_id>_job` once for it.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use axum::extract::{Extension, Path as UrlPath, State};
use axum::http::StatusCode;
use axum::Json;
use catalog_application::{RecordOperatorActionError, RecordOperatorActionInput};
use chrono::Utc;
use foundation_contracts::data_catalog::{AwsLane, AwsLanes, RunNowRecorded, RunNowRequest};
use foundation_contracts::error::{ApiErrorResponse, InternalApiErrorResponse};
use foundation_shared_kernel::ids::StaffId;
use serde::Deserialize;

use super::{ApiError, AppState};
use crate::identity_authorization::AuthorizedPrincipal;

const JOBS_PATH_ENV: &str = "FOUNDATION_PLATFORM_SCHEDULED_JOBS_PATH";
const DEFAULT_JOBS_PATH: &str = "orchestration/jobs.v1.json";

/// The part of `orchestration/jobs.v1.json` this reads.
#[derive(Deserialize)]
struct JobList {
    aws_jobs: Vec<JobListLane>,
}

#[derive(Deserialize)]
struct JobListLane {
    id: String,
    description: String,
    #[serde(default)]
    pipeline_graph_edges: Vec<String>,
}

fn jobs_path() -> PathBuf {
    // Resolved exactly as the pipeline graph is: the runtime image names its copy by the
    // environment variable, a build tree reads its own.
    crate::routes::pipeline_graph::artifact_path_from(
        std::env::var(JOBS_PATH_ENV).ok().as_deref(),
        DEFAULT_JOBS_PATH,
    )
}

fn read_lanes(path: &Path) -> Result<Vec<AwsLane>, ApiError> {
    let raw = std::fs::read_to_string(path).map_err(|error| {
        ApiError::Internal(format!(
            "cannot read the job list {}: {error}",
            path.display()
        ))
    })?;
    let list: JobList = serde_json::from_str(&raw).map_err(|error| {
        ApiError::Internal(format!(
            "cannot parse the job list {}: {error}",
            path.display()
        ))
    })?;
    Ok(list
        .aws_jobs
        .into_iter()
        .map(|lane| AwsLane {
            lane_id: lane.id,
            description: lane.description,
            pipeline_graph_edges: lane.pipeline_graph_edges,
        })
        .collect())
}

#[utoipa::path(
    get,
    path = "/data-catalog/v1/lanes",
    operation_id = "awsLanes",
    responses(
        (status = 200, body = AwsLanes, description = "Every AWS lane the job list declares"),
        (status = 401, description = "Staff identity credential is missing or invalid"),
        (status = 403, description = "Principal may not read metadata"),
        (status = 500, description = "The job list could not be read", body = InternalApiErrorResponse),
    )
)]
pub(super) async fn lanes() -> Result<Json<AwsLanes>, ApiError> {
    Ok(Json(AwsLanes {
        lanes: read_lanes(&jobs_path())?,
    }))
}

#[utoipa::path(
    post,
    path = "/data-catalog/v1/lanes/{lane_id}/run-now",
    operation_id = "runLaneNow",
    params(("lane_id" = String, Path, description = "The lane's id in the AWS lanes of orchestration/jobs.v1.json")),
    request_body = RunNowRequest,
    responses(
        (status = 201, body = RunNowRecorded, description = "Recorded in the append-only ledger"),
        (status = 401, description = "Staff identity credential is missing or invalid"),
        (status = 403, description = "Principal may not operate lanes"),
        (status = 404, description = "No such lane in the job list", body = ApiErrorResponse),
        (status = 422, description = "A reason that is not one line of 1 to 300 characters", body = ApiErrorResponse),
        (status = 503, description = "The ledger could not be written; nothing was recorded", body = InternalApiErrorResponse),
    )
)]
pub(super) async fn run_now(
    State(state): State<Arc<AppState>>,
    UrlPath(lane_id): UrlPath<String>,
    Extension(principal): Extension<AuthorizedPrincipal>,
    Json(body): Json<RunNowRequest>,
) -> Result<(StatusCode, Json<RunNowRecorded>), ApiError> {
    if !read_lanes(&jobs_path())?
        .iter()
        .any(|lane| lane.lane_id == lane_id)
    {
        return Err(ApiError::NotFound(format!(
            "no lane {lane_id} in the job list"
        )));
    }
    let record = state
        .record_operator_action
        .execute(
            RecordOperatorActionInput {
                lane_id,
                reason: body.reason,
                actor: StaffId::new(principal.principal_id),
            },
            Utc::now(),
        )
        .await
        .map_err(|error| match error {
            RecordOperatorActionError::Invalid(invalid) => {
                ApiError::Unprocessable(invalid.to_string())
            }
            RecordOperatorActionError::Ledger(ledger) => {
                tracing::error!(error = %ledger, "operator action ledger unavailable");
                ApiError::Unavailable(
                    "the operator action ledger is unavailable; nothing was recorded".to_owned(),
                )
            }
        })?;
    Ok((
        StatusCode::CREATED,
        Json(RunNowRecorded {
            id: record.id.to_string(),
            lane_id: record.lane_id,
            actor: record.actor.to_string(),
            requested_at: record.requested_at,
            expires_at: record.expires_at,
        }),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_real_job_list_reads_and_names_each_lane_once() -> Result<(), String> {
        let lanes = read_lanes(&jobs_path()).map_err(|error| format!("{error:?}"))?;
        assert!(!lanes.is_empty(), "the job list declares no AWS lane");
        let mut ids: Vec<&str> = lanes.iter().map(|lane| lane.lane_id.as_str()).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), lanes.len(), "a lane is declared twice");
        Ok(())
    }
}
