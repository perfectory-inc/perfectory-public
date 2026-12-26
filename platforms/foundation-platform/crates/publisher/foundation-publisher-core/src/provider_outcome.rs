//! Whose side a failed command is on: the provider's or the release's.
//!
//! 2026-10-30 13:07Z the 2026-10-30 deploy stopped at the staging smoke because VWorld answered
//! the collection account's login `useChk` (new terms to accept). No release can accept a
//! provider's terms, yet every deploy failed and every VWorld job failed with an opaque error. A
//! command whose error carries a provider-side [`CollectionError`] exits with its own code and
//! prints one [`LINE_PREFIX`] line, so the staging smoke skips that input instead of refusing the
//! release, and the jobs page the owner with the action the provider wants
//! (`scripts/ops/provider_alert.py`, `config/provider-accounts.contract.json`). Every other
//! error keeps exit 1: an unmarked failure is the release's until shown otherwise.

use collection_domain::CollectionError;
use serde_json::json;

/// The prefix of the one line a provider outcome is reported on (stderr, the run log).
pub const LINE_PREFIX: &str = "foundation-provider-outcome ";

/// `EX_TEMPFAIL` of sysexits(3): the provider did not serve; try again later.
pub const PROVIDER_UNAVAILABLE_EXIT_CODE: i32 = 75;

/// `EX_NOPERM` of sysexits(3): the provider refuses the account until its owner acts.
pub const PROVIDER_ACCOUNT_ACTION_EXIT_CODE: i32 = 77;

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

/// Whether a rule ended the run: `error`'s chain holds a [`Stopped`], a provider's block of the acquisition, or a
/// provider's refusal of the account until its owner acts. A lost connection, a timeout or any other failure is
/// not one: a retry of such a run may succeed.
#[must_use]
pub fn is_stop(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        cause.is::<Stopped>()
            || matches!(
                cause.downcast_ref::<CollectionError>(),
                Some(
                    CollectionError::ProviderAcquisitionBlocked(_)
                        | CollectionError::ProviderAccountActionRequired { .. }
                )
            )
    })
}

/// Whether the provider refused the collector itself, which its alarm says: no other stop needs a person's look at the
/// provider.
#[must_use]
pub fn is_blocked(error: &anyhow::Error) -> bool {
    error.chain().any(|cause| {
        matches!(
            cause.downcast_ref::<CollectionError>(),
            Some(CollectionError::ProviderAcquisitionBlocked(_))
        )
    })
}

/// The provider-side failure in `error`'s chain, as its outcome line and exit code.
pub fn provider_side(error: &anyhow::Error) -> Option<(String, i32)> {
    error
        .chain()
        .find_map(|cause| match cause.downcast_ref::<CollectionError>()? {
            CollectionError::ProviderAccountActionRequired {
                provider,
                reason,
                message,
            } => Some((
                line(
                    &json!({"outcome": "provider_account_action_required", "provider": provider,
                         "reason": reason, "message": message}),
                ),
                PROVIDER_ACCOUNT_ACTION_EXIT_CODE,
            )),
            CollectionError::ProviderUnavailable(message) => Some((
                line(&json!({"outcome": "provider_unavailable", "message": message})),
                PROVIDER_UNAVAILABLE_EXIT_CODE,
            )),
            _ => None,
        })
}

/// The line a successful login prints: what clears an open account alert for `provider`.
#[must_use]
pub fn login_ok_line(provider: &str) -> String {
    line(&json!({"outcome": "ok", "provider": provider}))
}

fn line(value: &serde_json::Value) -> String {
    format!("{LINE_PREFIX}{value}")
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_block_a_refusal_or_a_parked_run_is_a_stop_and_a_lost_connection_is_not() {
        use super::{is_blocked, is_stop, Stopped};
        use collection_domain::CollectionError;

        let parked = anyhow::Error::new(Stopped("every API parked".to_owned())).context("the run");
        assert!(is_stop(&parked) && !is_blocked(&parked));
        let blocked = CollectionError::ProviderAcquisitionBlocked("blocked".to_owned());
        let blocked = anyhow::Error::new(blocked).context("the run");
        assert!(is_stop(&blocked) && is_blocked(&blocked));
        assert!(!is_stop(&anyhow::Error::new(
            CollectionError::ProviderUnavailable("no answer".to_owned())
        )));
        assert!(!is_stop(&anyhow::anyhow!(
            "pool timed out while waiting for an open connection"
        )));
    }

    use anyhow::Context as _;

    use super::*;

    #[test]
    fn the_2026_10_30_terms_refusal_is_the_providers_side_under_any_context() {
        let error = anyhow::Error::from(CollectionError::ProviderAccountActionRequired {
            provider: "vworld.kr".to_owned(),
            reason: "useChk".to_owned(),
            message: "VWorld dataset login failed result=useChk".to_owned(),
        })
        .context("failed to acquire VWorld dataset login session");
        let (line, code) = provider_side(&error).expect("provider side");
        assert_eq!(code, PROVIDER_ACCOUNT_ACTION_EXIT_CODE);
        let value: serde_json::Value =
            serde_json::from_str(line.strip_prefix(LINE_PREFIX).expect("prefix")).expect("json");
        assert_eq!(value["outcome"], "provider_account_action_required");
        assert_eq!(value["provider"], "vworld.kr");
        assert_eq!(value["reason"], "useChk");
    }

    #[test]
    fn an_unavailable_provider_exits_tempfail_and_anything_else_is_the_releases() {
        let unavailable = Err::<(), _>(CollectionError::ProviderUnavailable("HTTP 503".to_owned()))
            .context("plan")
            .unwrap_err();
        assert_eq!(
            provider_side(&unavailable).map(|(_, code)| code),
            Some(PROVIDER_UNAVAILABLE_EXIT_CODE)
        );
        for ours in [
            anyhow::Error::from(CollectionError::Infrastructure("parse failed".to_owned())),
            anyhow::anyhow!("VWorld dataset login failed result=useChk"),
        ] {
            assert_eq!(
                provider_side(&ours),
                None,
                "a string is not a class: {ours}"
            );
        }
        assert_eq!(
            login_ok_line("vworld.kr"),
            r#"foundation-provider-outcome {"outcome":"ok","provider":"vworld.kr"}"#
        );
    }
}
