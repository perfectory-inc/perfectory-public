//! Foundation Platform HTTP API composition library.

use std::net::SocketAddr;
use std::sync::Arc;

use tracing::info;
use tracing_subscriber::EnvFilter;

mod environment;
mod identity_authorization;
mod identity_http_client;
use foundation_identity_token as identity_token_verifier;
mod map_edit_http_store;
mod routes;
mod staff_rights_audit;
mod state;
mod traffic;

#[cfg(test)]
mod identity_authorization_tests;

pub use routes::catalog_openapi_document;
pub use routes::data_catalog_openapi_document;
pub use routes::lineage_review_openapi_document;
pub use state::{probe_schema, SchemaReadiness, DATA_STATUS_QUERIES};

/// Every migration this binary was built with, embedded at compile time.
///
/// One definition for the whole package. The `foundation-migrate` runner applies these, and
/// `/readyz` compares the running database against them — the same list on both sides, so the
/// probe cannot disagree with the runner about what "complete" means. Deploying source cannot
/// move a schema (the migrator is compiled in), which is how a six-week 4-of-33 gap survived
/// three deploys that all reported success.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

/// `foundation-api [--healthcheck]`.
#[derive(Debug, clap::Parser)]
#[command(name = "foundation-api")]
struct Cli {
    /// Asks the server in this container whether it is healthy.
    #[arg(long)]
    healthcheck: bool,
}

/// Runs the Foundation API server, or asks the running one whether it is healthy.
///
/// # Errors
///
/// Returns an error when configuration, dependency bootstrap, binding, or serving fails.
pub async fn run() -> anyhow::Result<()> {
    if <Cli as clap::Parser>::parse().healthcheck {
        return service_shell::healthy(&bind_addr_from_env()?.to_string());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .json()
        .init();

    let traffic = traffic::TrafficConfig::from_env()?;
    let state = Arc::new(state::AppState::bootstrap(traffic).await?);
    let app = routes::router_with_traffic(state.clone(), traffic);
    if let Some(secret) = environment::lookup(staff_rights_audit::READER_ENV) {
        let identity = environment::lookup("IDENTITY_API_BASE_URL").unwrap_or_default();
        let rights = staff_rights_audit::StaffRightsAudit::new(
            &identity,
            secret,
            state.audit_events.clone(),
        )?;
        foundation_shared_kernel::panics::in_background(rights.run());
    }

    let addr = bind_addr_from_env()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!(?addr, "foundation-platform API listening");

    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

async fn shutdown_signal() {
    foundation_shared_kernel::stop::stopped().await;
    info!("shutdown signal received");
}

fn bind_addr_from_env() -> anyhow::Result<SocketAddr> {
    bind_addr_from(
        environment::lookup(foundation_shared_kernel::settings::names::API_BIND_ADDR).as_deref(),
    )
}

fn bind_addr_from(raw: Option<&str>) -> anyhow::Result<SocketAddr> {
    let raw = raw.unwrap_or("0.0.0.0:8080");
    raw.parse()
        .map_err(|err| anyhow::anyhow!("invalid FOUNDATION_PLATFORM_API_BIND_ADDR {raw:?}: {err}"))
}

#[cfg(test)]
mod tests {
    use clap::Parser as _;

    use super::{bind_addr_from, Cli};

    #[test]
    fn bind_addr_uses_enterprise_default_and_allows_local_override() -> anyhow::Result<()> {
        assert_eq!(bind_addr_from(None)?.to_string(), "0.0.0.0:8080");
        assert_eq!(
            bind_addr_from(Some("127.0.0.1:18080"))?.to_string(),
            "127.0.0.1:18080"
        );
        Ok(())
    }

    #[test]
    fn healthcheck_mode_is_explicit() -> anyhow::Result<()> {
        assert!(Cli::try_parse_from(["foundation-api", "--healthcheck"])?.healthcheck);
        assert!(!Cli::try_parse_from(["foundation-api"])?.healthcheck);
        assert!(Cli::try_parse_from(["foundation-api", "serve"]).is_err());
        Ok(())
    }
}
