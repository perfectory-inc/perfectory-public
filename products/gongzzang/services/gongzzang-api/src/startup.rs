use std::sync::Arc;

use axum_client_ip::ClientIpSource;
use product_identity_infrastructure::jwks_cache::JwksCache;
use product_identity_infrastructure::verifier::{JwtVerifier, Verifier};
use sqlx::postgres::PgPoolOptions;

use crate::http::client_address::{parse_client_ip_source, CLIENT_IP_SOURCE_ENV};
use crate::routes;
use crate::settings::Settings;
use foundation_platform_client::{MemberApiClient, PlatformApiClient};
use product_identity_infrastructure::middleware::{DevMembers, MemberDirectory};

#[derive(Debug, thiserror::Error)]
pub enum StartupError {
    #[error("{name} must be set")]
    MissingEnv { name: &'static str },
    #[error("{name} must not be empty")]
    EmptyEnv { name: &'static str },
    #[error("connect to Postgres: {source}")]
    PostgresConnect {
        #[source]
        source: Box<sqlx::Error>,
    },
    #[error("build JWKS HTTP client: {source}")]
    JwksHttpClient {
        #[source]
        source: Box<reqwest::Error>,
    },
    #[error("bind API listener {addr}: {source}")]
    Bind {
        addr: String,
        #[source]
        source: std::io::Error,
    },
    #[error("serve API: {source}")]
    Serve {
        #[source]
        source: std::io::Error,
    },
    #[error("production startup config invalid: {reason}")]
    ProductionConfig { reason: String },
    #[error("keep audit_log's months: {source}")]
    AuditMonths {
        #[source]
        source: Box<sqlx::Error>,
    },
}

/// `value` trimmed, or the error naming setting `name` when it is missing or blank.
pub fn required_setting(value: Option<String>, name: &'static str) -> Result<String, StartupError> {
    let value = value.ok_or(StartupError::MissingEnv { name })?;
    let value = value.trim().to_owned();
    if value.is_empty() {
        return Err(StartupError::EmptyEnv { name });
    }
    Ok(value)
}

fn optional_setting(value: Option<String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn production_config_error(reason: impl Into<String>) -> StartupError {
    StartupError::ProductionConfig {
        reason: reason.into(),
    }
}

pub fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

/// The pool's size outside production when `DB_MAX_CONNECTIONS` is unset; a deployed task always gets its own.
pub const DEV_DB_MAX_CONNECTIONS: u32 = 2;

/// The pool's size: `DB_MAX_CONNECTIONS` (the platform's database budget sets it on the task, so a wider scale-out or
/// pool moves the budget), required in production, a positive whole number.
pub fn db_max_connections(value: Option<String>, is_production: bool) -> Result<u32, StartupError> {
    let name = "DB_MAX_CONNECTIONS";
    match optional_setting(value) {
        None if is_production => Err(StartupError::MissingEnv { name }),
        None => Ok(DEV_DB_MAX_CONNECTIONS),
        Some(value) => match value.parse::<u32>() {
            Ok(size) if size > 0 => Ok(size),
            _ => Err(production_config_error(format!(
                "{name} must be a positive whole number, not {value:?}"
            ))),
        },
    }
}

pub async fn connect_postgres(
    database_url: &str,
    max_connections: u32,
) -> Result<sqlx::PgPool, StartupError> {
    PgPoolOptions::new()
        .max_connections(max_connections)
        .connect(database_url)
        .await
        .map_err(|source| StartupError::PostgresConnect {
            source: Box::new(source),
        })
}

pub fn is_production_env() -> bool {
    let settings = Settings::from_env();
    settings.app_env.as_deref() == Some("production")
        || settings.node_env.as_deref() == Some("production")
}

#[allow(clippy::disallowed_types)] // JWKS client is owned by the auth boundary, not Catalog integration.
pub fn build_verifier(dev_mode: bool, is_production: bool) -> Result<Arc<Verifier>, StartupError> {
    if dev_mode {
        if is_production {
            return Err(production_config_error(
                "AUTH_DEV_MODE=true is forbidden in production because it enables mock DEV.<sub> tokens",
            ));
        }
        tracing::warn!(
            "AUTH_DEV_MODE=true — using mock verifier (DEV.<sub> tokens). Production must NOT set this."
        );
        return Ok(Arc::new(Verifier::Dev));
    }
    let issuer = required_setting(Settings::from_env().zitadel_issuer, "ZITADEL_ISSUER")?;
    let audience = required_setting(Settings::from_env().zitadel_audience, "ZITADEL_AUDIENCE")?;
    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(5))
        .build()
        .map_err(|source| StartupError::JwksHttpClient {
            source: Box::new(source),
        })?;
    // The keys come from the issuer's discovery document (jwks_cache.rs).
    let jwks = Arc::new(JwksCache::new(&issuer, http));
    Ok(Arc::new(Verifier::Real(JwtVerifier::new(
        issuer, audience, jwks,
    ))))
}

/// The front door's client-address source (`http::client_address`).
///
/// Production names it explicitly: the API cannot know which proxy is in front of it, and a wrong
/// guess either trusts a header the caller writes or keys every client on the proxy's address.
/// Elsewhere it defaults to `ConnectInfo`, the socket peer.
///
/// # Errors
///
/// Returns a startup error when production leaves `CLIENT_IP_SOURCE` unset or it names no source.
pub fn build_client_ip_source(is_production: bool) -> Result<ClientIpSource, StartupError> {
    client_ip_source_from(
        is_production,
        optional_setting(Settings::from_env().client_ip_source).as_deref(),
    )
}

fn client_ip_source_from(
    is_production: bool,
    value: Option<&str>,
) -> Result<ClientIpSource, StartupError> {
    match value {
        Some(value) => parse_client_ip_source(value).map_err(production_config_error),
        None if is_production => Err(production_config_error(format!(
            "{CLIENT_IP_SOURCE_ENV} 미설정 — 앞문이 쓰는 주소 출처(CfConnectingIp, \
             CloudFrontViewerAddress, RightmostXForwardedFor …)를 명시해야 한다"
        ))),
        None => Ok(ClientIpSource::ConnectInfo),
    }
}

pub fn build_internal_auth_secret(is_production: bool) -> Result<Arc<str>, StartupError> {
    if let Some(secret) = optional_setting(Settings::from_env().internal_auth_secret) {
        return Ok(Arc::<str>::from(secret));
    }
    if is_production {
        return Err(production_config_error(
            "INTERNAL_AUTH_SECRET 미설정 — /internal/auth/event 무인증 차단 위해 필수",
        ));
    }
    tracing::warn!(
        "INTERNAL_AUTH_SECRET 미설정 (dev) — random fallback 사용. Next.js \
         측 동일 값 설정 필요 (apps/web/.env.local)."
    );
    Ok(Arc::<str>::from(format!(
        "dev-random-{}",
        ulid::Ulid::new()
    )))
}

/// The member API client, and who answers which member a sign-in token is: the member API, or the
/// dev verifier's synthetic members. Without the member API a dev server still signs in, but has no
/// bookmarks or notifications.
///
/// # Errors
///
/// Returns a startup error when a real verifier has no member API, or the member API endpoint
/// fails validation.
pub fn build_members(
    dev_mode: bool,
) -> Result<(routes::members::Members, Arc<dyn MemberDirectory>), StartupError> {
    let settings = Settings::from_env();
    let members = match optional_setting(settings.foundation_platform_member_api_url) {
        Some(base_url) => {
            let client = MemberApiClient::new(&base_url).map_err(|error| {
                production_config_error(format!(
                    "FOUNDATION_PLATFORM_MEMBER_API_URL invalid: {error}"
                ))
            })?;
            Some(Arc::new(client))
        }
        None => None,
    };
    let directory: Arc<dyn MemberDirectory> = if dev_mode {
        Arc::new(DevMembers)
    } else {
        members.clone().ok_or_else(|| {
            production_config_error(
                "FOUNDATION_PLATFORM_MEMBER_API_URL must be set because a sign-in is a member of the platform member service",
            )
        })?
    };
    Ok((members, directory))
}

/// The clients of the listing API, where a member's listings are, and of the member API, where their claims,
/// memberships and papers are; none in a dev server without them.
///
/// # Errors
///
/// Returns a startup error when an endpoint fails validation.
pub fn build_platform(
) -> Result<(routes::platform::Platform, routes::platform::Platform), StartupError> {
    let settings = Settings::from_env();
    Ok((
        platform_client(
            settings.foundation_platform_listing_api_url,
            "FOUNDATION_PLATFORM_LISTING_API_URL",
        )?,
        platform_client(
            settings.foundation_platform_member_api_url,
            "FOUNDATION_PLATFORM_MEMBER_API_URL",
        )?,
    ))
}

fn platform_client(
    base_url: Option<String>,
    name: &str,
) -> Result<routes::platform::Platform, StartupError> {
    optional_setting(base_url)
        .map(|base_url| {
            PlatformApiClient::new(&base_url)
                .map(Arc::new)
                .map_err(|error| production_config_error(format!("{name} invalid: {error}")))
        })
        .transpose()
}

#[cfg(test)]
mod tests;
