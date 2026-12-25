//! Identity Platform HTTP server.

use std::io::{BufRead, BufReader, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use identity_api::{router, AppState, ProductionConfig};
use tracing::info;
use tracing_subscriber::EnvFilter;

/// `identity-api [--healthcheck]`.
#[derive(Debug, Parser)]
#[command(name = "identity-api")]
struct Cli {
    /// Asks the server in this container whether it is healthy.
    #[arg(long)]
    healthcheck: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    if Cli::parse().healthcheck {
        return healthy(healthcheck_address(bind_address()?));
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .json()
        .init();

    let config = ProductionConfig::from_env()?;
    let state = Arc::new(AppState::production(config).await?);
    let address = bind_address()?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    info!(%address, "Identity API listening");
    axum::serve(listener, router(state))
        .with_graceful_shutdown(shutdown_signal())
        .await?;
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

/// The process alone, never its database: ECS replaces a copy that fails this, and a new copy brings no database back.
fn healthy(address: SocketAddr) -> anyhow::Result<()> {
    let timeout = Duration::from_secs(3);
    let mut stream = TcpStream::connect_timeout(&address, timeout)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(b"GET /healthz HTTP/1.0\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n")?;
    stream.flush()?;

    let mut status_line = String::new();
    BufReader::new(stream).read_line(&mut status_line)?;
    if status_line.starts_with("HTTP/1.0 200 ") || status_line.starts_with("HTTP/1.1 200 ") {
        Ok(())
    } else {
        Err(anyhow::anyhow!(
            "the Identity API did not answer its health check with 200"
        ))
    }
}

fn bind_address() -> anyhow::Result<SocketAddr> {
    identity_api::environment::lookup("IDENTITY_API_BIND_ADDR")
        .unwrap_or_else(|| "0.0.0.0:8080".to_owned())
        .parse()
        .map_err(|_| anyhow::anyhow!("IDENTITY_API_BIND_ADDR is invalid"))
}

/// Resolves when the task is asked to stop: ECS sends SIGTERM, a terminal Ctrl-C.
async fn stopped() {
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = terminate.recv() => {}
            _ = tokio::signal::ctrl_c() => {}
        }
        return;
    }
    let _ = tokio::signal::ctrl_c().await;
}

async fn shutdown_signal() {
    stopped().await;
    info!("Identity API shutdown requested");
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;

    use clap::Parser as _;

    use super::{healthcheck_address, healthy, Cli};

    #[test]
    fn healthcheck_mode_is_explicit() -> anyhow::Result<()> {
        assert!(Cli::try_parse_from(["identity-api", "--healthcheck"])?.healthcheck);
        assert!(!Cli::try_parse_from(["identity-api"])?.healthcheck);
        assert!(Cli::try_parse_from(["identity-api", "serve"]).is_err());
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
    fn healthy_asks_the_process_alone_and_takes_only_200() -> anyhow::Result<()> {
        for (status, expected) in [("200 OK", true), ("503 Service Unavailable", false)] {
            let listener = TcpListener::bind("127.0.0.1:0")?;
            let address = listener.local_addr()?;
            let server = std::thread::spawn(move || -> std::io::Result<String> {
                let (mut stream, _) = listener.accept()?;
                let mut reader = BufReader::new(&mut stream);
                let mut asked = String::new();
                reader.read_line(&mut asked)?;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line)? == 0 || line == "\r\n" {
                        break;
                    }
                }
                drop(reader);
                write!(stream, "HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n")?;
                stream.flush()?;
                Ok(asked)
            });

            let result = healthy(address);
            let asked = server
                .join()
                .map_err(|_| anyhow::anyhow!("health server panicked"))??;
            assert_eq!(asked, "GET /healthz HTTP/1.0\r\n");
            assert_eq!(result.is_ok(), expected, "probe result: {result:?}");
        }
        Ok(())
    }
}
