//! Gongzzang HTTP API service entrypoint.

#![forbid(unsafe_code)]

use std::process::ExitCode;

mod app;
mod http {
    pub mod client_address;
    pub mod mutation_ctx;
    pub mod problem;
    pub mod request_id;
}

mod observability;

mod backend_authorization;
mod backend_rate_limit;
mod route_policy;
mod session_store;
mod settings;
mod startup;
mod traffic_auth_policy;

mod routes {
    pub mod auth_event;
    pub mod bookmarks;
    pub mod brokerages;
    pub mod businesses;
    pub mod health;
    pub mod identity_verifications;
    pub mod listings;
    pub mod members;
    pub mod membership;
    pub mod notifications;
    pub mod sign_in;
    pub mod users;
}

#[tokio::main]
async fn main() -> ExitCode {
    let _sentry_guard = observability::init_sentry();
    startup::init_tracing();
    app::run().await
}
