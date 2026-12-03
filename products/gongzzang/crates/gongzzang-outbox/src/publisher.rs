//! `tick` — outbox publisher 의 한 사이클 단위.
//!
//! 1 tick = `claim_unpublished` → 각 이벤트마다 `sink.publish` → 성공 시
//! `mark_published`. 어느 단계든 실패는 batch 격리 — row 가 미발행 상태로 남아
//! 다음 tick 에 재시도.

// `PublisherError` 등 의도된 공개 API 형태.
#![allow(clippy::module_name_repetitions)]

use chrono::Utc;
use outbox_event_domain::repository::{OutboxRepository, RepoError};
use std::time::Duration;
use thiserror::Error;
use tracing::{error, instrument, warn};

use crate::sink::Sink;

/// publisher 호출 실패.
///
/// `tick` 자체가 실패하는 경우는 `claim_unpublished` 가 실패할 때예요. 개별 event
/// 의 sink 실패는 `tick` 의 `Ok(report)` 안에서 `failed` 카운터로 보고.
#[derive(Debug, Error)]
pub enum PublisherError {
    /// 저장소 호출 실패 — `claim_unpublished` 또는 catastrophic mark 실패.
    #[error("repository error: {0}")]
    Repo(#[from] RepoError),
}

/// 한 tick 의 결과 — 메트릭 / 테스트 검증용.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct TickReport {
    /// `claim_unpublished` 가 가져온 이벤트 수.
    pub fetched: u32,
    /// `sink.publish` + `mark_published` 모두 성공한 이벤트 수.
    pub published: u32,
    /// `sink.publish` 또는 `mark_published` 가 실패한 이벤트 수.
    pub failed: u32,
    /// 그 실패 중 청구 상한에 닿아 격리된 이벤트 수 (root ADR-0639). 나머지는 lease 뒤 재시도.
    pub quarantined: u32,
}

/// outbox publisher tick — 1 사이클.
///
/// `claim_unpublished(limit, worker_id, lease_for)` 로 가져온 이벤트들을 sequential 하게 sink 로 발행 +
/// 발행 성공 시 `mark_published`. 부분 실패는 `report.failed` 로만 누적 (다음 tick
/// 에 재시도).
///
/// # Errors
///
/// `claim_unpublished` 실패 시 [`PublisherError::Repo`] — 이 경우 batch 전체
/// skip. 개별 event 의 sink/mark 실패는 `Ok(report)` 안에서 `failed` 로 보고.
#[instrument(skip(repo, sink), fields(limit))]
pub async fn tick(
    repo: &dyn OutboxRepository,
    sink: &dyn Sink,
    limit: u32,
    worker_id: &str,
    lease_for: Duration,
) -> Result<TickReport, PublisherError> {
    let events = repo.claim_unpublished(limit, worker_id, lease_for).await?;
    let fetched = u32::try_from(events.len()).unwrap_or(u32::MAX);
    let mut report = TickReport {
        fetched,
        ..TickReport::default()
    };

    for event in events {
        match sink.publish(&event).await {
            Ok(()) => match repo.mark_published(&event.id, worker_id, Utc::now()).await {
                Ok(()) => report.published += 1,
                Err(e) => {
                    warn!(
                        event_id = %event.id.as_str(),
                        error = %e,
                        "mark_published failed — will retry next tick"
                    );
                    report.failed += 1;
                }
            },
            Err(e) => {
                report.failed += 1;
                match repo
                    .record_failure(&event.id, worker_id, &e.to_string())
                    .await
                {
                    Ok(true) => {
                        error!(
                            event_id = %event.id.as_str(),
                            event_type = %event.event_type,
                            error = %e,
                            "sink publish failed on the last attempt — event quarantined"
                        );
                        report.quarantined += 1;
                    }
                    Ok(false) => warn!(
                        event_id = %event.id.as_str(),
                        error = %e,
                        "sink publish failed — will retry after the lease"
                    ),
                    Err(record) => warn!(
                        event_id = %event.id.as_str(),
                        error = %e,
                        record_error = %record,
                        "sink publish failed and the failure was not recorded"
                    ),
                }
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::expect_used, clippy::unwrap_used, clippy::panic)]

    use super::*;

    #[test]
    fn tick_report_default_is_zero() {
        let r = TickReport::default();
        assert_eq!(r.fetched, 0);
        assert_eq!(r.published, 0);
        assert_eq!(r.failed, 0);
    }

    #[test]
    fn publisher_error_display_format() {
        let e = PublisherError::Repo(RepoError::NotFound);
        assert_eq!(e.to_string(), "repository error: not found");
    }

    #[test]
    fn publisher_error_from_repo_error() {
        let e: PublisherError = RepoError::Database("oops".to_owned()).into();
        match e {
            PublisherError::Repo(RepoError::Database(s)) => assert_eq!(s, "oops"),
            PublisherError::Repo(_) => panic!("expected Repo Database variant"),
        }
    }
}
