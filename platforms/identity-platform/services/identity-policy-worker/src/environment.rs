//! Every setting the Identity policy worker reads, declared once (root ADR-0410 R1, W137b).
//!
//! Each name is a clap argument the environment gives. The `from_lookup` builders are fed only through
//! [`lookup`], so [`NAMES`] is what the program needs; their tests inject maps instead.

use std::sync::OnceLock;

/// The environment names the Identity policy worker reads, each a clap argument of the same id and environment name.
pub const NAMES: &[&str] = &[
    "IDENTITY_DATABASE_URL",
    "IDENTITY_POLICY_BATCH_SIZE",
    "IDENTITY_POLICY_EVENT_ENDPOINT",
    "IDENTITY_POLICY_LEASE_SECONDS",
    "IDENTITY_POLICY_POLL_INTERVAL_MS",
    "IDENTITY_POLICY_PUBLISH_TIMEOUT_MS",
    "IDENTITY_POLICY_REPOSITORY_TIMEOUT_MS",
    "IDENTITY_POLICY_RETRY_BASE_SECONDS",
    "IDENTITY_POLICY_RETRY_MAX_SECONDS",
    "IDENTITY_POLICY_WORKER_ID",
];

fn command() -> clap::Command {
    clap::Command::new("identity-policy-worker")
        .no_binary_name(true)
        .args(NAMES.iter().map(|declared| {
            clap::Arg::new(*declared)
                .long(*declared)
                .env(*declared)
                .action(clap::ArgAction::Set)
                .hide_env_values(true)
        }))
}

/// The value of the declared setting `name`, when the environment holds it.
///
/// The value is as the environment holds it (a blank value is the builders' to refuse). The environment
/// is read once: it does not change for the life of the process. A name not in [`NAMES`] is a programming error: a debug build stops on it, a release build reads
/// nothing.
#[must_use]
pub fn lookup(name: &str) -> Option<String> {
    static GIVEN: OnceLock<Option<clap::ArgMatches>> = OnceLock::new();
    debug_assert!(NAMES.contains(&name), "undeclared setting {name}");
    GIVEN
        .get_or_init(|| {
            command()
                .try_get_matches_from(std::iter::empty::<String>())
                .ok()
        })
        .as_ref()?
        .try_get_one::<String>(name)
        .ok()
        .flatten()
        .cloned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_declared_names_make_one_command() {
        super::command().debug_assert();
    }
}
