//! The operator switches on AWS (root ADR-0565 §4, ADR-0616): the lanes run in the AWS Dagster, so a
//! `run_now` launches the job's Dagster job and a `stop` terminates its runs in progress, through the
//! webserver's GraphQL API (`FOUNDATION_PLATFORM_DAGSTER_API_URL`, the webserver's private name). The
//! request id and the staff member go on the run as tags, so the run names the ledger row that asked
//! for it (root ADR-0282 §2).
//!
//! What the host's files carried and Dagster does not is refused before the ledger: a pause is the
//! contract's `paused` (ADR-0616: a sensor whose state differs from the code is an incident), a run
//! window has no meaning for a lane that starts by its automation condition, and the edition
//! promotion, the by-PNU cut-over and the full bake are the lanes' own steps on AWS.

use std::sync::OnceLock;
use std::time::Duration;

use async_trait::async_trait;
use catalog_application::ports::{JobSwitchBoard, JobSwitchBoardError, OperatorActionRecord};
use catalog_domain::operator_action::OperatorAction;
use serde_json::{json, Value as JsonValue};

/// The tag a run carries for the ledger row that asked for it.
pub const REQUEST_TAG: &str = "foundation/operator_request";
/// The tag a run carries for the staff member who asked for it.
pub const ACTOR_TAG: &str = "foundation/operator";

const WORKSPACE: &str = "query { workspaceOrError { __typename ... on Workspace { locationEntries { name \
    locationOrLoadError { __typename ... on RepositoryLocation { repositories { name pipelines { name } } } } } } } }";
const RUN_TAGS: &str =
    "query ($params: PipelineSelector!) { pipelineOrError(params: $params) { __typename \
    ... on Pipeline { runTags { key value } } } }";
const LAUNCH: &str = "mutation ($params: ExecutionParams!) { launchRun(executionParams: $params) { __typename \
    ... on LaunchRunSuccess { run { runId } } ... on PythonError { message } ... on InvalidSubsetError { message } \
    ... on RunConflict { message } ... on PresetNotFoundError { message } ... on UnauthorizedError { message } } }";
const IN_PROGRESS: &str =
    "query ($filter: RunsFilter!) { runsOrError(filter: $filter) { __typename \
    ... on Runs { results { runId } } } }";
const TERMINATE: &str = "mutation ($runId: String!) { terminateRun(runId: $runId) { __typename \
    ... on TerminateRunFailure { message } ... on PythonError { message } } }";
const IN_PROGRESS_STATUSES: [&str; 4] = ["QUEUED", "NOT_STARTED", "STARTING", "STARTED"];

/// The Dagster job of a console job id: the lane's job (aws/definitions.py `lane_job_name`).
#[must_use]
pub fn dagster_job(job_id: &str) -> String {
    format!("{job_id}_job")
}

/// Why an action is not carried on AWS, or none when it is.
#[must_use]
pub const fn not_on_aws(action: OperatorAction) -> Option<&'static str> {
    match action {
        OperatorAction::RunNow | OperatorAction::Stop => None,
        OperatorAction::Pause | OperatorAction::Resume => Some(
            "a lane is paused by the contract's paused flag on AWS (root ADR-0616), not from the console",
        ),
        OperatorAction::SetWindow | OperatorAction::ClearWindow => {
            Some("a lane on AWS starts by its automation condition and has no run window")
        }
        OperatorAction::PromoteEdition | OperatorAction::ApproveCutover | OperatorAction::ForceFull => {
            Some("on AWS the lanes promote, cut over and rebuild by their own steps")
        }
    }
}

/// Where a job lives in the workspace.
#[derive(Clone, Debug, Eq, PartialEq)]
struct Selector {
    location: String,
    repository: String,
    job: String,
}

impl Selector {
    fn params(&self) -> JsonValue {
        json!({
            "repositoryLocationName": self.location,
            "repositoryName": self.repository,
            "pipelineName": self.job,
        })
    }
}

/// The location and repository holding `job` in a `workspaceOrError` answer.
fn find(workspace: &JsonValue, job: &str) -> Option<Selector> {
    workspace["data"]["workspaceOrError"]["locationEntries"]
        .as_array()?
        .iter()
        .find_map(|entry| {
            let location = entry["name"].as_str()?;
            entry["locationOrLoadError"]["repositories"]
                .as_array()?
                .iter()
                .find_map(|repository| {
                    repository["pipelines"]
                        .as_array()?
                        .iter()
                        .any(|pipeline| pipeline["name"].as_str() == Some(job))
                        .then(|| Selector {
                            location: location.to_owned(),
                            repository: repository["name"].as_str().unwrap_or_default().to_owned(),
                            job: job.to_owned(),
                        })
                })
        })
}

/// The tags a launch carries: the job's own run tags (its lane's role and size, which a GraphQL launch
/// does not merge in), then the request's.
fn launch_tags(run_tags: &JsonValue, record: &OperatorActionRecord) -> Vec<JsonValue> {
    let own = [REQUEST_TAG, ACTOR_TAG];
    let mut tags: Vec<JsonValue> = run_tags
        .as_array()
        .into_iter()
        .flatten()
        .filter(|tag| !own.contains(&tag["key"].as_str().unwrap_or_default()))
        .map(|tag| json!({ "key": tag["key"], "value": tag["value"] }))
        .collect();
    tags.push(json!({ "key": REQUEST_TAG, "value": record.id.to_string() }));
    tags.push(json!({ "key": ACTOR_TAG, "value": record.actor.to_string() }));
    tags
}

fn unavailable(message: impl Into<String>) -> JobSwitchBoardError {
    JobSwitchBoardError::Unavailable(message.into())
}

/// The AWS Dagster's webserver as the operator switch board.
pub struct DagsterJobSwitchBoard {
    graphql: String,
}

impl DagsterJobSwitchBoard {
    /// A board over the webserver at `api` (its base URL).
    #[must_use]
    pub fn new(api: &str) -> Self {
        Self {
            graphql: format!("{}/graphql", api.trim_end_matches('/')),
        }
    }

    async fn ask(
        &self,
        query: &str,
        variables: JsonValue,
    ) -> Result<JsonValue, JobSwitchBoardError> {
        static HTTP: OnceLock<reqwest::Client> = OnceLock::new();
        let http = HTTP.get_or_init(|| {
            reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .build()
                .unwrap_or_default()
        });
        let response = http
            .post(&self.graphql)
            .json(&json!({ "query": query, "variables": variables }))
            .send()
            .await
            .map_err(|_| unavailable("the Dagster webserver is not reachable"))?;
        if !response.status().is_success() {
            return Err(unavailable(format!(
                "the Dagster webserver answered {}",
                response.status()
            )));
        }
        let answer: JsonValue = response
            .json()
            .await
            .map_err(|_| unavailable("the Dagster webserver's answer is not JSON"))?;
        if answer.get("errors").is_some_and(|errors| !errors.is_null()) {
            return Err(unavailable("the Dagster webserver refused the query"));
        }
        Ok(answer)
    }

    async fn selector(&self, job_id: &str) -> Result<Selector, JobSwitchBoardError> {
        let job = dagster_job(job_id);
        find(&self.ask(WORKSPACE, json!({})).await?, &job)
            .ok_or_else(|| unavailable(format!("the AWS Dagster holds no job {job}")))
    }

    async fn run_now(&self, record: &OperatorActionRecord) -> Result<(), JobSwitchBoardError> {
        let selector = self.selector(&record.job_id).await?;
        let pipeline = self
            .ask(RUN_TAGS, json!({ "params": selector.params() }))
            .await?;
        let pipeline = &pipeline["data"]["pipelineOrError"];
        if pipeline["__typename"] != "Pipeline" {
            return Err(unavailable(format!(
                "the AWS Dagster did not give the job {}",
                selector.job
            )));
        }
        let launched = self
            .ask(
                LAUNCH,
                json!({ "params": {
                    "selector": selector.params(),
                    "runConfigData": "{}",
                    "executionMetadata": { "tags": launch_tags(&pipeline["runTags"], record) },
                }}),
            )
            .await?;
        let launched = &launched["data"]["launchRun"];
        if launched["__typename"] == "LaunchRunSuccess" {
            return Ok(());
        }
        Err(unavailable(format!(
            "the AWS Dagster did not start {}: {}",
            selector.job,
            launched["message"].as_str().unwrap_or("no reason given")
        )))
    }

    async fn stop(&self, record: &OperatorActionRecord) -> Result<(), JobSwitchBoardError> {
        let job = dagster_job(&record.job_id);
        let runs = self
            .ask(
                IN_PROGRESS,
                json!({ "filter": { "pipelineName": job, "statuses": IN_PROGRESS_STATUSES } }),
            )
            .await?;
        let ids: Vec<&str> = runs["data"]["runsOrError"]["results"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|run| run["runId"].as_str())
            .collect();
        let mut failed = Vec::new();
        for id in ids {
            let answer = self.ask(TERMINATE, json!({ "runId": id })).await?;
            let answer = &answer["data"]["terminateRun"];
            if answer["__typename"] != "TerminateRunSuccess" {
                failed.push(format!(
                    "{id} ({})",
                    answer["message"].as_str().unwrap_or("no reason given")
                ));
            }
        }
        if failed.is_empty() {
            Ok(())
        } else {
            Err(unavailable(format!(
                "the AWS Dagster did not stop {}",
                failed.join(", ")
            )))
        }
    }
}

#[async_trait]
impl JobSwitchBoard for DagsterJobSwitchBoard {
    async fn ready(&self, action: OperatorAction) -> Result<(), JobSwitchBoardError> {
        if let Some(reason) = not_on_aws(action) {
            return Err(unavailable(reason));
        }
        self.ask("query { version }", json!({})).await.map(|_| ())
    }

    async fn apply(&self, record: &OperatorActionRecord) -> Result<(), JobSwitchBoardError> {
        match record.action {
            OperatorAction::RunNow => self.run_now(record).await,
            OperatorAction::Stop => self.stop(record).await,
            action => Err(unavailable(not_on_aws(action).unwrap_or("not carried"))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Utc;
    use foundation_shared_kernel::ids::StaffId;
    use uuid::Uuid;

    fn record(action: OperatorAction) -> OperatorActionRecord {
        OperatorActionRecord {
            id: Uuid::nil(),
            job_id: "rt_molit_collect".to_owned(),
            action,
            drop_pending: false,
            actor: StaffId::new(Uuid::nil()),
            reason: "a supervised run".to_owned(),
            requested_at: Utc::now(),
            expires_at: None,
            window_start: None,
            window_end: None,
            edition: None,
            lanes: None,
            generation: None,
        }
    }

    #[test]
    fn only_run_now_and_stop_reach_the_aws_dagster() {
        assert_eq!(not_on_aws(OperatorAction::RunNow), None);
        assert_eq!(not_on_aws(OperatorAction::Stop), None);
        for action in [
            OperatorAction::Pause,
            OperatorAction::Resume,
            OperatorAction::SetWindow,
            OperatorAction::ClearWindow,
            OperatorAction::PromoteEdition,
            OperatorAction::ApproveCutover,
            OperatorAction::ForceFull,
        ] {
            assert!(not_on_aws(action).is_some(), "{action:?}");
        }
    }

    #[test]
    fn a_job_is_found_in_the_location_that_holds_it() {
        let workspace = json!({ "data": { "workspaceOrError": { "__typename": "Workspace", "locationEntries": [
            { "name": "other", "locationOrLoadError": { "__typename": "PythonError" } },
            { "name": "foundation-aws", "locationOrLoadError": { "__typename": "RepositoryLocation", "repositories": [
                { "name": "__repository__", "pipelines": [{ "name": "rt_molit_collect_job" }] }
            ] } }
        ] } } });
        assert_eq!(
            find(&workspace, &dagster_job("rt_molit_collect")),
            Some(Selector {
                location: "foundation-aws".to_owned(),
                repository: "__repository__".to_owned(),
                job: "rt_molit_collect_job".to_owned(),
            })
        );
        assert_eq!(find(&workspace, "missing_job"), None);
    }

    #[test]
    fn a_launch_keeps_the_jobs_run_tags_and_names_the_request() {
        let run_tags = json!([
            { "key": "ecs/task_overrides", "value": "{\"taskRoleArn\": \"lane\"}" },
            { "key": REQUEST_TAG, "value": "forged" },
        ]);
        let tags = launch_tags(&run_tags, &record(OperatorAction::RunNow));
        assert_eq!(
            tags,
            vec![
                json!({ "key": "ecs/task_overrides", "value": "{\"taskRoleArn\": \"lane\"}" }),
                json!({ "key": REQUEST_TAG, "value": Uuid::nil().to_string() }),
                json!({ "key": ACTOR_TAG, "value": StaffId::new(Uuid::nil()).to_string() }),
            ]
        );
    }

    #[tokio::test]
    async fn a_pause_is_refused_before_the_webserver_is_asked() {
        let board = DagsterJobSwitchBoard::new("http://127.0.0.1:9");
        let refused = board.ready(OperatorAction::Pause).await;
        assert!(
            matches!(refused, Err(JobSwitchBoardError::Unavailable(reason)) if reason.contains("paused"))
        );
    }
}
