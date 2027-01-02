//! Every setting the Identity API reads, declared once.
//!
//! Each name is a clap argument the environment gives. The `from_lookup` builders are fed only through
//! [`lookup`], so [`NAMES`] is what the program needs; their tests inject maps instead.

use std::sync::OnceLock;

/// The environment names the Identity API reads, each a clap argument of the same id and environment name.
pub const NAMES: &[&str] = &[
    "IDENTITY_API_AUDIENCE",
    "IDENTITY_API_BIND_ADDR",
    "IDENTITY_AUDIT_READER",
    "IDENTITY_BOOTSTRAP_ADMIN_DISPLAY_NAME",
    "IDENTITY_BOOTSTRAP_ADMIN_EMAIL",
    "IDENTITY_BOOTSTRAP_ADMIN_ZITADEL_SUBJECT",
    "IDENTITY_DATABASE_URL",
    "IDENTITY_STAFF_DIRECTORY",
    "IDENTITY_ZITADEL_INTERNAL_URL",
    "IDENTITY_ZITADEL_ISSUER_URL",
];

fn command() -> clap::Command {
    clap::Command::new("identity-api")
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
