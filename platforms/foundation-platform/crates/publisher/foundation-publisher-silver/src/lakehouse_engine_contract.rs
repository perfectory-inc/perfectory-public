//! How a read of R2 is retried (`contracts/lakehouse/lakehouse-engine.contract.json`).
//!
//! The publisher's `DuckDB` (httpfs) shares the numbers with the table maintenance's Spark.

use anyhow::ensure;
use serde::Deserialize;

const CONTRACT_JSON: &str =
    include_str!("../../../../contracts/lakehouse/lakehouse-engine.contract.json");

#[derive(Deserialize)]
struct Contract {
    r2_read: R2ReadPolicy,
}

/// The engine contract's `r2_read`.
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq)]
pub struct R2ReadPolicy {
    /// Requests asked again after the first.
    pub num_retries: u64,
    /// The first wait, in milliseconds; each later one doubles it.
    pub min_wait_ms: u64,
    /// The longest wait, in milliseconds.
    pub max_wait_ms: u64,
}

/// The engine contract's `r2_read`.
/// # Errors
/// 포함된 엔진 계약을 읽지 못하거나 값이 재시도를 뜻하지 않으면 오류를 반환한다.
pub fn r2_read_policy() -> anyhow::Result<R2ReadPolicy> {
    let policy = serde_json::from_str::<Contract>(CONTRACT_JSON)?.r2_read;
    ensure!(
        policy.num_retries > 0
            && policy.min_wait_ms > 0
            && policy.min_wait_ms <= policy.max_wait_ms,
        "the lakehouse engine contract's r2_read must retry, after a positive wait"
    );
    Ok(policy)
}
