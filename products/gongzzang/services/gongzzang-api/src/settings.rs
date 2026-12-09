//! Every setting the Gongzzang API server reads from the environment, declared once as a clap argument the
//! environment gives (root ADR-0410 R1, W137b). Nothing else in the Gongzzang API server reads the process
//! environment (semgrep `settings-go-through-clap`): a reader takes its field from
//! [`Settings::from_env`], so a name not declared here cannot be read.

use clap::Parser;

/// The settings the Gongzzang API server reads, each optional here: the reader decides what a missing one means.
#[derive(Debug, Parser)]
#[command(name = "gongzzang-api", no_binary_name = true)]
pub struct Settings {
    /// Listen address (default `0.0.0.0:8080`).
    #[arg(long, env = "API_LISTEN_ADDR")]
    pub api_listen_addr: Option<String>,
    /// `production` makes the server production; also Sentry's environment (default `dev`).
    #[arg(long, env = "APP_ENV")]
    pub app_env: Option<String>,
    /// `true` turns on the dev verifier (refused in production).
    #[arg(long, env = "AUTH_DEV_MODE")]
    pub auth_dev_mode: Option<String>,
    /// The front door's client address source (`axum_client_ip::ClientIpSource` variant name).
    #[arg(long, env = "CLIENT_IP_SOURCE")]
    pub client_ip_source: Option<String>,
    /// Postgres.
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    pub database_url: Option<String>,
    /// Foundation Platform API, for the complex reader.
    #[arg(long, env = "FOUNDATION_PLATFORM_API_BASE_URL")]
    pub foundation_platform_api_base_url: Option<String>,
    /// Foundation Platform catalog edge, for the parcel lookup.
    #[arg(long, env = "FOUNDATION_PLATFORM_CATALOG_EDGE_BASE_URL")]
    pub foundation_platform_catalog_edge_base_url: Option<String>,
    /// The publisher's webhook signing secret for Foundation events.
    #[arg(
        long,
        env = "FOUNDATION_PLATFORM_WEBHOOK_SECRET",
        hide_env_values = true
    )]
    pub foundation_platform_webhook_secret: Option<String>,
    /// The workload identity token file for Foundation calls.
    #[arg(long, env = "FOUNDATION_PLATFORM_WORKLOAD_IDENTITY_TOKEN_FILE")]
    pub foundation_platform_workload_identity_token_file: Option<String>,
    /// Release named in Sentry.
    #[arg(long, env = "GIT_SHA")]
    pub git_sha: Option<String>,
    /// Shared secret of `/internal/auth/event`.
    #[arg(long, env = "INTERNAL_AUTH_SECRET", hide_env_values = true)]
    pub internal_auth_secret: Option<String>,
    /// Listing photo bucket access key.
    #[arg(long, env = "LISTING_PHOTO_R2_ACCESS_KEY", hide_env_values = true)]
    pub listing_photo_r2_access_key: Option<String>,
    /// Listing photo bucket account.
    #[arg(long, env = "LISTING_PHOTO_R2_ACCOUNT_ID")]
    pub listing_photo_r2_account_id: Option<String>,
    /// Listing photo bucket.
    #[arg(long, env = "LISTING_PHOTO_R2_BUCKET")]
    pub listing_photo_r2_bucket: Option<String>,
    /// Listing photo bucket secret key.
    #[arg(long, env = "LISTING_PHOTO_R2_SECRET_KEY", hide_env_values = true)]
    pub listing_photo_r2_secret_key: Option<String>,
    /// `production` also makes the server production.
    #[arg(long, env = "NODE_ENV")]
    pub node_env: Option<String>,
    /// Redis for rate limits and the token denylist.
    #[arg(long, env = "REDIS_URL", hide_env_values = true)]
    pub redis_url: Option<String>,
    /// Sentry; unset or blank turns Sentry off.
    #[arg(long, env = "SENTRY_DSN", hide_env_values = true)]
    pub sentry_dsn: Option<String>,
    /// Token audience.
    #[arg(long, env = "ZITADEL_AUDIENCE")]
    pub zitadel_audience: Option<String>,
    /// Token issuer.
    #[arg(long, env = "ZITADEL_ISSUER")]
    pub zitadel_issuer: Option<String>,
}

impl Settings {
    /// The settings the environment gives now (no command-line arguments are taken).
    #[must_use]
    pub fn from_env() -> Self {
        Self::parse_from(std::iter::empty::<String>())
    }
}
