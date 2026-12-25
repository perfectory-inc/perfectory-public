//! What the Dawneer server needs to know, read once at start.

use std::net::SocketAddr;
use std::path::PathBuf;

use anyhow::{bail, Context};
use clap::Parser;
use url::{Origin, Url};

/// Server settings. Every value comes from the environment.
///
/// The client credentials come from the identity configuration's results secret (`infra/identity-zitadel`), which the staff
/// task hands to the container by name (`infra/aws/staff.tf`), so the secret is never copied anywhere else.
#[derive(Clone, Debug)]
pub struct Config {
    /// Where the server listens.
    pub bind: SocketAddr,
    /// The origin staff open in the browser; the OIDC redirect URI hangs off it.
    pub public_base: Url,
    /// The Zitadel issuer on the loopback; the server's own calls go here, the browser never
    /// does.
    pub issuer: Url,
    /// Zitadel by its private name, for the question every relayed request asks (the public way in
    /// counts requests by address); the issuer itself when it is not given.
    pub issuer_internal: Option<Url>,
    /// The Zitadel project id; tokens must carry it as audience for Foundation to accept them.
    pub project_id: String,
    /// The staff organization's id: the sign-in asks for it, so the login looks a user up there alone.
    pub org_id: String,
    /// OIDC client id of the Dawneer web app.
    pub client_id: String,
    /// OIDC client secret of the Dawneer web app.
    pub client_secret: String,
    /// Foundation API base.
    pub foundation_base: Url,
    /// Identity API base.
    pub identity_base: Url,
    /// The listing API's base: the API edge, which passes the staff token on.
    pub listing_base: Url,
    /// The origin a member's document photo is shown from (a signed address of the member service's bucket).
    pub document_origin: Url,
    /// The member site, where a listing's own page is.
    pub gongzzang: Origin,
    /// Built screens (`web/dist`).
    pub web_dir: PathBuf,
    /// `DAWNEER_DATABASE_URL`: the session store's Postgres; required when served over https.
    pub database_url: Option<String>,
}

/// Each setting declared once as a clap argument the environment gives: clap
/// refuses the start without a required one and names it.
#[derive(Debug, Parser)]
#[command(name = "dawneer-server", no_binary_name = true)]
struct Settings {
    #[arg(long = "bind", env = "DAWNEER_BIND", default_value = "127.0.0.1:3120")]
    bind: SocketAddr,
    #[arg(
        long = "public-base-url",
        env = "DAWNEER_PUBLIC_BASE_URL",
        default_value = "http://127.0.0.1:3120"
    )]
    public_base: Url,
    #[arg(long = "zitadel-issuer-url", env = "DAWNEER_ZITADEL_ISSUER_URL")]
    issuer: Url,
    #[arg(long = "zitadel-internal-url", env = "DAWNEER_ZITADEL_INTERNAL_URL")]
    issuer_internal: Option<Url>,
    #[arg(long = "zitadel-project-id", env = "DAWNEER_ZITADEL_PROJECT_ID")]
    project_id: String,
    #[arg(long = "zitadel-org-id", env = "DAWNEER_ZITADEL_ORG_ID")]
    org_id: String,
    #[arg(long = "oidc-client-id", env = "OIDC_CLIENT_ID")]
    client_id: String,
    #[arg(
        long = "oidc-client-secret",
        env = "OIDC_CLIENT_SECRET",
        hide_env_values = true
    )]
    client_secret: String,
    #[arg(
        long = "foundation-api-base-url",
        env = "DAWNEER_FOUNDATION_API_BASE_URL",
        default_value = "http://127.0.0.1:18080"
    )]
    foundation_base: Url,
    #[arg(long = "identity-api-base-url", env = "DAWNEER_IDENTITY_API_BASE_URL")]
    identity_base: Url,
    #[arg(long = "listing-api-base-url", env = "DAWNEER_LISTING_API_BASE_URL")]
    listing_base: Url,
    #[arg(long = "document-photo-origin", env = "DAWNEER_DOCUMENT_PHOTO_ORIGIN")]
    document_origin: Url,
    #[arg(long = "gongzzang-base-url", env = "DAWNEER_GONGZZANG_BASE_URL")]
    gongzzang_base: Url,
    #[arg(long = "web-dir", env = "DAWNEER_WEB_DIR", default_value = "web/dist")]
    web_dir: PathBuf,
    #[arg(
        long = "database-url",
        env = "DAWNEER_DATABASE_URL",
        hide_env_values = true
    )]
    database_url: Option<String>,
}

impl Config {
    /// Reads the settings from the environment, as [`Settings`] declares them.
    ///
    /// # Errors
    /// Returns an error naming the missing or malformed setting.
    pub fn from_env() -> anyhow::Result<Self> {
        let given = Settings::try_parse_from(std::iter::empty::<String>())
            .context("the Dawneer server's settings")?;
        let config = Self {
            bind: given.bind,
            public_base: given.public_base,
            issuer: given.issuer,
            issuer_internal: given.issuer_internal,
            project_id: given.project_id,
            org_id: given.org_id,
            client_id: given.client_id,
            client_secret: given.client_secret,
            foundation_base: given.foundation_base,
            identity_base: given.identity_base,
            listing_base: given.listing_base,
            document_origin: given.document_origin,
            gongzzang: given.gongzzang_base.origin(),
            web_dir: given.web_dir,
            database_url: given.database_url.filter(|url| !url.trim().is_empty()),
        };
        if !config.project_id.bytes().all(|b| b.is_ascii_digit()) || config.project_id.is_empty() {
            bail!("DAWNEER_ZITADEL_PROJECT_ID is a Zitadel project id (digits)");
        }
        if !config.org_id.bytes().all(|b| b.is_ascii_digit()) || config.org_id.is_empty() {
            bail!("DAWNEER_ZITADEL_ORG_ID is a Zitadel organization id (digits)");
        }
        if config.secure_cookies() && config.database_url.is_none() {
            bail!(
                "DAWNEER_DATABASE_URL is required when the console is served over https: sessions \
                 live in Postgres so a restart or a release signs nobody out"
            );
        }
        Ok(config)
    }

    /// The redirect URI registered for this console.
    ///
    /// # Errors
    /// Returns an error when the public base cannot carry a path.
    pub fn redirect_uri(&self) -> anyhow::Result<Url> {
        self.public_base
            .join("/auth/callback")
            .context("DAWNEER_PUBLIC_BASE_URL cannot carry a path")
    }

    /// Whether cookies must be `Secure` (any origin other than plain http).
    #[must_use]
    pub fn secure_cookies(&self) -> bool {
        self.public_base.scheme() == "https"
    }
}
