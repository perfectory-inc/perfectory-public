//! Every setting the Gongzzang outbox publisher reads from the environment, declared once as a clap argument the
//! environment gives (root ADR-0410 R1, W137b). Nothing else in the Gongzzang outbox publisher reads the process
//! environment (semgrep `settings-go-through-clap`): a reader takes its field from
//! [`Settings::from_env`], so a name not declared here cannot be read.

use clap::Parser;

/// The settings the Gongzzang outbox publisher reads, each optional here: the reader decides what a missing one means.
#[derive(Debug, Parser)]
#[command(name = "gongzzang-outbox-publisher", no_binary_name = true)]
pub struct Settings {
    /// `production` makes the worker production.
    #[arg(long, env = "APP_ENV")]
    pub app_env: Option<String>,
    /// Postgres.
    #[arg(long, env = "DATABASE_URL", hide_env_values = true)]
    pub database_url: Option<String>,
    /// Foundation Platform API, for the lakehouse registry sink.
    #[arg(long, env = "FOUNDATION_PLATFORM_API_BASE_URL")]
    pub foundation_platform_api_base_url: Option<String>,
    /// The workload identity token file for Foundation calls.
    #[arg(long, env = "FOUNDATION_PLATFORM_WORKLOAD_IDENTITY_TOKEN_FILE")]
    pub foundation_platform_workload_identity_token_file: Option<String>,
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
    /// `production` also makes the worker production.
    #[arg(long, env = "NODE_ENV")]
    pub node_env: Option<String>,
    /// Events claimed a tick (default 100).
    #[arg(long, env = "OUTBOX_BATCH_SIZE")]
    pub outbox_batch_size: Option<String>,
    /// Whether the lakehouse registry sink runs (default on in production).
    #[arg(long, env = "OUTBOX_LAKEHOUSE_REGISTRY_ENABLED")]
    pub outbox_lakehouse_registry_enabled: Option<String>,
    /// Claim lease (default 60).
    #[arg(long, env = "OUTBOX_LEASE_SECONDS")]
    pub outbox_lease_seconds: Option<String>,
    /// Poll interval (default 1000).
    #[arg(long, env = "OUTBOX_POLL_INTERVAL_MS")]
    pub outbox_poll_interval_ms: Option<String>,
}

impl Settings {
    /// The settings the environment gives now (no command-line arguments are taken).
    #[must_use]
    pub fn from_env() -> Self {
        Self::parse_from(std::iter::empty::<String>())
    }
}
