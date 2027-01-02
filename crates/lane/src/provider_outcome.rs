//! Whose side a failed command is on. A provider that refuses the collector or its account, one that answers nothing where
//! it always has something, and a rule of ours, end the run at once ([`is_stop`]); a provider that did not serve is asked
//! again; every other failure is ours.

use collection_domain::CollectionError;

/// The outcome word of a run a rule ended ([`is_stop`]): under Dagster, the step fails without a retry
/// (`config/aws-platform.contract.json` `collect.step_retry_reason`).
pub const STOPPED: &str = "stopped";

/// A rule ended the run: asking again soon would only meet it again. Every API
/// the run planned is parked until its quota's reset, or a provider blocks the collector.
#[derive(Debug)]
pub struct Stopped(pub String);

impl std::fmt::Display for Stopped {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Stopped {}

/// The provider answered nothing where it always has something: that is not its word on what there is, so the run fails. A
/// retry minutes later would ask it for all the run holds again; the next beat asks.
#[derive(Debug)]
pub struct Unanswered(pub String);

impl std::fmt::Display for Unanswered {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for Unanswered {}

/// What Bronze holds after a run that a rule ended, as the report of one that ends well says it: the loads read it all the
/// same (`foundation_dagster/lanes.py`). It is a context of the run's error.
#[derive(Debug)]
pub struct Landed(pub serde_json::Value);

impl std::fmt::Display for Landed {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("the run failed, and what came is in Bronze")
    }
}

/// Whether a rule ended the run: `error`'s chain holds a [`Stopped`] or an [`Unanswered`], or the provider refused us
/// ([`is_blocked`]). A lost connection, a timeout or any other failure is not one: a retry of such a run may succeed.
#[must_use]
pub fn is_stop(error: &anyhow::Error) -> bool {
    let is_ruled = |cause: &(dyn std::error::Error + 'static)| {
        cause.is::<Stopped>() || cause.is::<Unanswered>()
    };
    error.chain().any(is_ruled) || is_blocked(error)
}

/// Whether the provider refused the collector itself, or its account until its owner acts on the site, which the run's
/// alarm says: no other stop needs a person's look at the provider.
#[must_use]
pub fn is_blocked(error: &anyhow::Error) -> bool {
    said(error, |cause| {
        matches!(
            cause,
            CollectionError::ProviderAcquisitionBlocked(_)
                | CollectionError::ProviderAccountActionRequired { .. }
        )
    })
}

/// Whether the provider did not serve.
#[must_use]
pub fn is_unavailable(error: &anyhow::Error) -> bool {
    said(error, |cause| {
        matches!(cause, CollectionError::ProviderUnavailable(_))
    })
}

fn said(error: &anyhow::Error, is: fn(&CollectionError) -> bool) -> bool {
    error
        .chain()
        .any(|cause| cause.downcast_ref::<CollectionError>().is_some_and(is))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_block_a_refusal_or_a_parked_run_is_a_stop_and_a_lost_connection_is_not() {
        let the_run = |error: CollectionError| anyhow::Error::new(error).context("the run");
        let parked = anyhow::Error::new(Stopped("every API parked".to_owned())).context("the run");
        assert!(is_stop(&parked) && !is_blocked(&parked));
        let nothing = Unanswered("the list is empty".to_owned());
        let nothing = anyhow::Error::new(nothing).context(Landed(serde_json::json!({})));
        assert!(is_stop(&nothing) && !is_blocked(&nothing) && nothing.is::<Landed>());
        for refused in [
            CollectionError::ProviderAcquisitionBlocked("blocked".to_owned()),
            // 2026-10-30 `VWorld` answered the login so: new terms to accept.
            CollectionError::ProviderAccountActionRequired {
                provider: "vworld.kr".to_owned(),
                reason: "useChk".to_owned(),
                message: "VWorld dataset login failed result=useChk".to_owned(),
            },
        ] {
            let refused = the_run(refused);
            assert!(is_stop(&refused) && is_blocked(&refused), "{refused:#}");
        }
        let unavailable = the_run(CollectionError::ProviderUnavailable("HTTP 503".to_owned()));
        assert!(is_unavailable(&unavailable) && !is_stop(&unavailable));
        for ours in [
            the_run(CollectionError::Infrastructure("parse failed".to_owned())),
            anyhow::anyhow!("pool timed out while waiting for an open connection"),
        ] {
            assert!(!is_stop(&ours) && !is_unavailable(&ours), "{ours:#}");
        }
    }
}
