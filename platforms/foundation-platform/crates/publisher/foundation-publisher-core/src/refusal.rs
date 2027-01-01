//! A run refused for its inputs, which a retry with the same inputs refuses again.
//!
//! A lane's step is retried because the storage and the catalog fail transiently. A refusal of the inputs is not
//! transient: an error carrying [`Refused`] makes the publisher exit [`REFUSED_EXIT_CODE`], and the lane stops at that code
//! instead of retrying. Every other error keeps exit 1 and its retries, so an unmarked transient failure is never cut
//! short (the retry classifiers of the AWS SDKs and Kubernetes' `podFailurePolicy` `FailJob` on exit codes draw the same
//! line).
//!
//! A run whose task is too small for it ([`Short`]) has codes of its own: the lane's next run gets a larger one.

use std::fmt;

/// `EX_DATAERR` of sysexits(3): the input data was incorrect.
pub const REFUSED_EXIT_CODE: i32 = 65;

/// What its task has too little of for a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Short {
    /// Memory: 137, as a shell reports the process the kernel kills for it (128 + `SIGKILL`).
    Memory,
    /// Room on its disk: `EX_CANTCREAT` of sysexits(3), an output file could not be made.
    Disk,
}

impl Short {
    /// The code the publisher exits with.
    #[must_use]
    pub const fn exit_code(self) -> i32 {
        match self {
            Self::Memory => 137,
            Self::Disk => 73,
        }
    }
}

/// A deterministic refusal; `ensure!(cond, Refused(format!(..)))` keeps its type in the chain.
#[derive(Debug)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

/// Whether `error`, or any error it wraps, is a [`Refused`].
pub fn is_refused(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| cause.is::<Refused>())
}

#[cfg(test)]
mod tests {
    use anyhow::{ensure, Context as _};

    use super::*;

    fn refuse() -> anyhow::Result<()> {
        ensure!(
            false,
            Refused("the change set is not of this snapshot".to_owned())
        );
        Ok(())
    }

    #[test]
    fn a_refusal_is_found_under_context_and_nothing_else_is_one() {
        let wrapped = refuse().context("shard all").unwrap_err();
        assert!(is_refused(&wrapped));
        assert_eq!(
            format!("{:#}", wrapped),
            "shard all: the change set is not of this snapshot"
        );
        assert!(!is_refused(&anyhow::anyhow!("R2 answered 503")));
    }
}
