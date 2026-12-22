//! Foundation Platform HTTP API composition library.

use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use tracing::info;
use tracing_subscriber::EnvFilter;

mod environment;
mod identity_authorization;
mod identity_http_client;
mod listing_relay;
use foundation_identity_token as identity_token_verifier;
mod map_edit_http_store;
mod routes;
mod state;
mod traffic;

#[cfg(test)]
mod identity_authorization_tests;

pub use routes::catalog_openapi_document;
pub use routes::data_catalog_openapi_document;
pub use routes::lineage_review_openapi_document;
pub use state::{probe_schema, SchemaReadiness, METRICS_QUERIES};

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
    /// Probe the running server's `/readyz` and exit: the container's health check.
    #[arg(long)]
    healthcheck: bool,
}

/// Runs the Foundation API server or its native readiness probe.
///
/// # Errors
///
/// Returns an error when configuration, dependency bootstrap, binding, or serving fails.
pub async fn run() -> anyhow::Result<()> {
    if <Cli as clap::Parser>::parse().healthcheck {
        return probe_readiness(healthcheck_address(bind_addr_from_env()?), "/readyz");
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

    let addr = bind_addr_from_env()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    info!(?addr, "foundation-platform API listening");

    let (stop_relay, relay_stopped) = tokio::sync::watch::channel(false);
    let relay = foundation_shared_kernel::panics::in_background(listing_relay::run(
        state.database_pool(),
        relay_stopped,
    ));
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    // The relay finishes the delivery in flight; an undelivered row stays leased until its lease ends.
    let _ = stop_relay.send(true);
    relay.await??;

    Ok(())
}

const fn healthcheck_address(bind_address: SocketAddr) -> SocketAddr {
    let address = match bind_address.ip() {
        IpAddr::V4(address) if address.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(address) if address.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        address => address,
    };
    SocketAddr::new(address, bind_address.port())
}

fn probe_readiness(address: SocketAddr, path: &str) -> anyhow::Result<()> {
    let timeout = Duration::from_secs(3);
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    write!(
        stream,
        "GET {path} HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )?;
    stream.flush()?;

    let mut status_line = String::new();
    BufReader::new(stream).read_line(&mut status_line)?;
    if status_line.starts_with("HTTP/1.0 200 ") || status_line.starts_with("HTTP/1.1 200 ") {
        Ok(())
    } else {
        Err(anyhow::anyhow!(
            "Foundation API readiness probe returned a non-ready status"
        ))
    }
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
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use clap::Parser as _;

    use super::{bind_addr_from, healthcheck_address, probe_readiness, Cli};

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

    #[test]
    fn healthcheck_address_preserves_specific_bindings_and_maps_wildcards_to_loopback(
    ) -> anyhow::Result<()> {
        assert_eq!(
            healthcheck_address("0.0.0.0:8080".parse()?),
            "127.0.0.1:8080".parse()?
        );
        assert_eq!(
            healthcheck_address("[::]:8080".parse()?),
            "[::1]:8080".parse()?
        );
        assert_eq!(
            healthcheck_address("192.0.2.10:8080".parse()?),
            "192.0.2.10:8080".parse()?
        );
        Ok(())
    }

    #[test]
    fn native_probe_requires_ready_http_status() -> anyhow::Result<()> {
        for (status, expected) in [("200 OK", true), ("503 Service Unavailable", false)] {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let address = listener.local_addr()?;
            let server = std::thread::spawn(move || -> std::io::Result<()> {
                let (mut stream, _) = listener.accept()?;
                let mut reader = BufReader::new(&mut stream);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line)? == 0 || line == "\r\n" {
                        break;
                    }
                }
                drop(reader);
                write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n")?;
                stream.flush()
            });

            let result = probe_readiness(address, "/readyz");
            server
                .join()
                .map_err(|_| anyhow::anyhow!("health server panicked"))??;
            assert_eq!(result.is_ok(), expected, "probe result: {result:?}");
        }
        Ok(())
    }
}
