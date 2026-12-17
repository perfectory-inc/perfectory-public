//! Gongzzang HTTP API service entrypoint.

#![forbid(unsafe_code)]

use std::process::ExitCode;

mod app;
mod http {
    pub mod client_address;
    pub mod if_match;
    pub mod mutation_ctx;
    pub mod problem;
    pub mod request_id;
}

pub mod foundation_anchor_import;
mod foundation_parcel_lookup;
mod observability;
mod photo_upload;

mod backend_authorization;
mod backend_rate_limit;
mod complex_reader;
mod route_policy;
mod settings;
mod startup;
mod traffic_auth_policy;

mod routes {
    pub mod admin_listings;
    pub mod auth_event;
    pub mod bookmarks;
    pub mod complexes;
    pub mod foundation_events;
    pub mod health;
    pub mod listings;
    pub mod notifications;
    pub mod users;
}

#[tokio::main]
async fn main() -> ExitCode {
    let _sentry_guard = observability::init_sentry();
    startup::init_tracing();
    app::run().await
}
