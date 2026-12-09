//! Every setting the Foundation API reads from the environment, declared once as a clap argument the
//! environment gives (root ADR-0410 R1, W137b). The `*_from_vars` builders, the handlers and the
//! `VWorld` credential read only through [`lookup`], so [`NAMES`] is what the server reads; the
//! builders' tests inject maps instead.
//!
//! Two handlers still read by hand until they are converted: the alert links (`alerts.rs`) and the
//! operations view (`operations.rs`).

use std::sync::OnceLock;

/// The environment names the Foundation API reads, each a clap argument of the same id and
/// environment name. The `VWorld` credential names are the naming contract's (canonical first, then
/// deprecated aliases); a test holds the two together.
pub(crate) const NAMES: &[&str] = &[
    "DATABASE_URL",
    "FOUNDATION_PLATFORM_AIRFLOW_API_PASSWORD",
    "FOUNDATION_PLATFORM_AIRFLOW_API_URL",
    "FOUNDATION_PLATFORM_AIRFLOW_API_USERNAME",
    "FOUNDATION_PLATFORM_API_BIND_ADDR",
    "FOUNDATION_PLATFORM_CORS_ALLOWED_ORIGINS",
    "FOUNDATION_PLATFORM_DAGSTER_API_URL",
    "FOUNDATION_PLATFORM_DB_ACQUIRE_TIMEOUT_MS",
    "FOUNDATION_PLATFORM_DB_IDLE_TIMEOUT_SECONDS",
    "FOUNDATION_PLATFORM_DB_MARKER_TILE_REFERENCE_ENABLED",
    "FOUNDATION_PLATFORM_DB_MAX_CONNECTIONS",
    "FOUNDATION_PLATFORM_DB_MIN_CONNECTIONS",
    "FOUNDATION_PLATFORM_DB_STARTUP_TIMEOUT_MS",
    "FOUNDATION_PLATFORM_DB_STATEMENT_TIMEOUT_MS",
    "FOUNDATION_PLATFORM_HTTP_BODY_LIMIT_BYTES",
    "FOUNDATION_PLATFORM_HTTP_MAX_CONCURRENCY",
    "FOUNDATION_PLATFORM_HTTP_REQUEST_TIMEOUT_MS",
    "FOUNDATION_PLATFORM_IDENTITY_AUTHORIZATION_TIMEOUT_MS",
    "FOUNDATION_PLATFORM_JOB_SWITCHES_DIR",
    "FOUNDATION_PLATFORM_MAP_EDIT_GATEWAY_BASE_URL",
    "FOUNDATION_PLATFORM_MAP_EDIT_WRITE_TOKEN",
    "FOUNDATION_PLATFORM_PARCEL_EDITIONS_PATH",
    "FOUNDATION_PLATFORM_PIPELINE_GRAPH_REGISTRY_PATH",
    "FOUNDATION_PLATFORM_RELEASE_PROGRESS_DIR",
    "FOUNDATION_PLATFORM_RUNTIME_ENV",
    "FOUNDATION_PLATFORM_SOURCE_ENDPOINT_CATALOG_PATH",
    "FOUNDATION_PLATFORM_VWORLD_API_KEY",
    "FOUNDATION_PLATFORM_VWORLD_DOMAIN",
    "FOUNDATION_PLATFORM_ZITADEL_AUDIENCE",
    "FOUNDATION_TILE_RUNTIME_MANIFEST_V2_ENABLED",
    "IDENTITY_API_BASE_URL",
    "VWORLD_API_KEY",
    "VWORLD_DOMAIN",
    "ZITADEL_ISSUER_URL",
];

fn command() -> clap::Command {
    clap::Command::new("foundation-api")
        .no_binary_name(true)
        .args(NAMES.iter().map(|declared| {
            clap::Arg::new(*declared)
                .long(*declared)
                .env(*declared)
                .action(clap::ArgAction::Set)
                .hide_env_values(true)
        }))
}

/// The value of the declared setting `name`, when the environment holds it, as it holds it (a blank
/// value is the builders' to refuse).
///
/// The environment is read once, the first time a setting is asked for: it does not change for the
/// life of the process, and the marker tiles ask on every request. A name not in [`NAMES`] is a
/// programming error: a debug build stops on it, a release build reads nothing.
#[must_use]
pub(crate) fn lookup(name: &str) -> Option<String> {
    debug_assert!(NAMES.contains(&name), "undeclared setting {name}");
    static GIVEN: OnceLock<Option<clap::ArgMatches>> = OnceLock::new();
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
