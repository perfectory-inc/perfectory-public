//! The operator switches on AWS (root ADR-0282 2026-12-11 addendum, W130d): the lanes run in the AWS Dagster, and the
//! code location's sensor `operator_run_now` (`orchestration/dagster/aws/operator_requests.py`) reads the ledger's new
//! `run_now` rows and starts the lane's job once per request, with the job's own run tags. So on AWS the ledger row is
//! the request: this board writes nothing, and the staff task reaches no part of Dagster.
//!
//! What the host's files carried and the sensor does not is refused before the ledger: a pause is the contract's
//! `paused` (root ADR-0616: a sensor whose state differs from the code is an incident), a stop ends a run in Dagster,
//! a run window has no meaning for a lane that starts by its automation condition, and the edition promotion, the
//! by-PNU cut-over and the full bake are the lanes' own steps on AWS.

use async_trait::async_trait;
use catalog_application::ports::{JobSwitchBoard, JobSwitchBoardError, OperatorActionRecord};
use catalog_domain::operator_action::OperatorAction;

/// Why an action is not carried on AWS, or none when it is.
#[must_use]
pub const fn not_on_aws(action: OperatorAction) -> Option<&'static str> {
    match action {
        OperatorAction::RunNow => None,
        OperatorAction::Pause | OperatorAction::Resume => Some(
            "on AWS a lane is paused by the contract's paused flag (root ADR-0616), not from the console",
        ),
        OperatorAction::Stop => Some("on AWS a run is stopped in Dagster, not from the console"),
        OperatorAction::SetWindow | OperatorAction::ClearWindow => {
            Some("a lane on AWS starts by its automation condition and has no run window")
        }
        OperatorAction::PromoteEdition | OperatorAction::ApproveCutover | OperatorAction::ForceFull => {
            Some("on AWS the lanes promote, cut over and rebuild by their own steps")
        }
    }
}

/// The ledger as the switch board: a recorded `run_now` is what the AWS Dagster's sensor reads.
pub struct LedgerJobSwitchBoard;

#[async_trait]
impl JobSwitchBoard for LedgerJobSwitchBoard {
    async fn ready(&self, action: OperatorAction) -> Result<(), JobSwitchBoardError> {
        not_on_aws(action).map_or(Ok(()), |reason| {
            Err(JobSwitchBoardError::Unavailable(reason.to_owned()))
        })
    }

    async fn apply(&self, record: &OperatorActionRecord) -> Result<(), JobSwitchBoardError> {
        self.ready(record.action).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_a_run_now_is_taken_and_every_other_action_is_refused_before_the_ledger() {
        assert_eq!(
            LedgerJobSwitchBoard.ready(OperatorAction::RunNow).await,
            Ok(())
        );
        for action in [
            OperatorAction::Pause,
            OperatorAction::Resume,
            OperatorAction::Stop,
            OperatorAction::SetWindow,
            OperatorAction::ClearWindow,
            OperatorAction::PromoteEdition,
            OperatorAction::ApproveCutover,
            OperatorAction::ForceFull,
        ] {
            assert!(
                matches!(
                    LedgerJobSwitchBoard.ready(action).await,
                    Err(JobSwitchBoardError::Unavailable(_))
                ),
                "{action:?}"
            );
        }
    }
}
