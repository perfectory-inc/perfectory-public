//! The layers around every route, and a service's start and stop.

use std::{
    any::Any,
    io::{BufRead as _, BufReader, Write as _},
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, TcpStream},
    sync::Arc,
    time::Duration,
};

use anyhow::{ensure, Context as _};
use axum::{
    extract::{DefaultBodyLimit, Request},
    http::{header::CONNECTION, HeaderValue, StatusCode},
    middleware::{from_fn, map_response, Next},
    response::{IntoResponse as _, Response},
    routing::get,
    Router,
};
use foundation_shared_kernel::{staff_address, stop};
use tokio::sync::Semaphore;
use tower_http::catch_panic::CatchPanicLayer;

use crate::{problem::Problem, request::logged};

/// What a service takes on at once.
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    /// How long a route may take, unless it names its own ([`Api::route_within`](crate::Api::route_within)).
    pub answer_within: Duration,
    /// The largest body, unless a route's own `DefaultBodyLimit` layer says otherwise.
    pub body_bytes: usize,
    /// How many requests are answered at once; one more is answered `503`.
    pub at_once: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            answer_within: Duration::from_secs(10),
            body_bytes: 1024 * 1024,
            at_once: 128,
        }
    }
}

/// `routes` with the shell's layers, the last the outermost. This is the one place their order is chosen.
pub(crate) fn wrapped(routes: Router, limits: Limits) -> Router {
    let room = Arc::new(Semaphore::new(limits.at_once));
    let served = routes
        .fallback(|| async {
            Problem::new(
                StatusCode::NOT_FOUND,
                "no_such_path",
                "그런 주소가 없습니다.",
            )
        })
        .method_not_allowed_fallback(|| async {
            Problem::new(
                StatusCode::METHOD_NOT_ALLOWED,
                "no_such_method",
                "그 주소에 없는 방법입니다.",
            )
        })
        .layer(DefaultBodyLimit::max(limits.body_bytes))
        .layer(CatchPanicLayer::custom(panicked))
        .layer(from_fn(move |request: Request, next: Next| {
            let room = room.clone();
            async move {
                let Ok(_place) = room.try_acquire() else {
                    return Problem::new(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "busy",
                        "지금 요청이 많습니다. 잠시 뒤 다시 해 주세요.",
                    )
                    .caused_by("as many requests as are answered at once")
                    .into_response();
                };
                next.run(request).await
            }
        }))
        .layer(from_fn(from_staff_address))
        .layer(from_fn(logged));
    // The load balancer's look counts against no limit and has no line.
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .merge(served)
}

/// Keeps the address the staff console sent, for the request's staff events.
async fn from_staff_address(request: Request, next: Next) -> Response {
    let sent = request.headers().get(staff_address::HEADER).cloned();
    let sent = sent.as_ref().and_then(|value| value.to_str().ok());
    staff_address::within(sent, next.run(request)).await
}

/// The answer to a handler that panicked.
// The layer hands the panic over whole.
#[allow(clippy::needless_pass_by_value)]
fn panicked(panic: Box<dyn Any + Send>) -> Response {
    let says = panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("no message");
    Problem::internal(format!("a handler panicked: {says}")).into_response()
}

/// Starts the log: JSON lines on stderr, as a command's own output is on stdout. `RUST_LOG` chooses the level, `info`
/// without it.
pub fn log() {
    tracing_subscriber::fmt()
        .json()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();
}

/// Serves `router` at `listen` until the process was asked to stop and no one asks it any more, then finishes the requests
/// in flight.
///
/// # Errors
/// `listen` is not an address or cannot be bound, or the server fails.
pub async fn serve(listen: &str, router: Router) -> anyhow::Result<()> {
    let address = address(listen)?;
    let listener = tokio::net::TcpListener::bind(address)
        .await
        .with_context(|| format!("{address} cannot be listened on"))?;
    tracing::info!(%address, "listening");
    let router = router.layer(map_response(|mut response: Response| async move {
        if stop::leaving() {
            let headers = response.headers_mut();
            headers.insert(CONNECTION, HeaderValue::from_static("close"));
        }
        response
    }));
    axum::serve(listener, router)
        .with_graceful_shutdown(stop::unasked()?)
        .await?;
    Ok(())
}

/// Whether the service at `listen` answers its health check, as a container's `--healthcheck` asks.
///
/// The image needs no other program for it. It asks the process alone, never its database: ECS replaces a copy that
/// fails this, and a new copy brings no database back.
///
/// # Errors
/// It does not.
pub fn healthy(listen: &str) -> anyhow::Result<()> {
    let bound = address(listen)?;
    let ip = match bound.ip() {
        IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
        ip => ip,
    };
    let patience = Duration::from_secs(3);
    let mut stream = TcpStream::connect_timeout(&SocketAddr::new(ip, bound.port()), patience)?;
    stream.set_read_timeout(Some(patience))?;
    stream.set_write_timeout(Some(patience))?;
    stream.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\nConnection: close\r\n\r\n")?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    ensure!(
        line.split_whitespace().nth(1) == Some("200"),
        "the service answered {:?}",
        line.trim()
    );
    Ok(())
}

fn address(listen: &str) -> anyhow::Result<SocketAddr> {
    listen
        .parse()
        .with_context(|| format!("{listen} is not an address to listen on"))
}
