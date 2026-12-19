use std::sync::Arc;

use axum_client_ip::ClientIpSource;
use deadpool_redis::{Config as RedisCfg, Runtime as RedisRt};
use parcel_lookup::{NoOpParcelInfoLookup, ParcelInfoLookup};
use product_identity_infrastructure::jwks_cache::JwksCache;
use product_identity_infrastructure::verifier::{JwtVerifier, Verifier};
use sqlx::postgres::PgPoolOptions;

use crate::complex_reader;
use crate::foundation_parcel_lookup;
use crate::http::client_address::{parse_client_ip_source, CLIENT_IP_SOURCE_ENV};
use crate::photo_upload;
use crate::routes;
use crate::settings::Settings;
use foundation_platform_client::{FoundationServiceAuth, MemberApiClient};
use product_identity_infrastructure::middleware::{DevMembers, MemberDirectory};

/// Dev-only industrial-complex reader fallback.
/// Production requires Foundation Platform Catalog because canonical industrial-complex data is
/// owned there, not by the Gongzzang API service.
struct NoOpComplexCatalogReader;

impl routes::complexes::ComplexCatalogReader for NoOpComplexCatalogReader {
    fn find_by_lakehouse_id<'a>(
        &'a self,
        _lakehouse_complex_id: &'a shared_kernel::lakehouse_complex_id::LakehouseComplexId,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<
                        Option<routes::complexes::ComplexCatalogRecord>,
                        routes::complexes::ComplexCatalogError,
                    >,
                > + Send
                + 'a,
        >,
    > {
        Box::pin(async { Ok(None) })
    }

    fn search<'a>(
        &'a self,
        query: &'a routes::complexes::search::ComplexSearchRequest,
    ) -> std::pin::Pin<
        Box<
            dyn std::future::Future<
                    Output = Result<
                        routes::complexes::ComplexCatalogPage,
                        routes::complexes::ComplexCatalogError,
                    >,
                > + Send
                + 'a,
        >,
    > {
        // An empty page with a total of zero, not a fabricated one: a dev fallback that invented
        // rows would make the screen look finished while the Catalog endpoint was unset.
        Box::pin(async move {
            Ok(routes::complexes::ComplexCatalogPage {
                complexes: Vec::new(),
                total: 0,
                page: query.page,
                size: query.size,
                has_next: false,
                sido_facet: Vec::new(),
            })
        })
    }
}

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
    #[error("create Redis pool: {detail}")]
    RedisPool { detail: String },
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

fn create_redis_pool(url: String) -> Result<Arc<deadpool_redis::Pool>, StartupError> {
    let pool = RedisCfg::from_url(url)
        .create_pool(Some(RedisRt::Tokio1))
        .map_err(|source| StartupError::RedisPool {
            detail: source.to_string(),
        })?;
    Ok(Arc::new(pool))
}

pub fn init_tracing() {
    let filter = tracing_subscriber::EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info"));
    let _ = tracing_subscriber::fmt().with_env_filter(filter).try_init();
}

pub async fn connect_postgres(database_url: &str) -> Result<sqlx::PgPool, StartupError> {
    PgPoolOptions::new()
        .max_connections(5)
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

pub fn build_parcel_lookup(is_production: bool) -> Result<Arc<dyn ParcelInfoLookup>, StartupError> {
    build_parcel_lookup_from_edge_base_url(
        is_production,
        optional_setting(Settings::from_env().foundation_platform_catalog_edge_base_url),
    )
}

fn build_parcel_lookup_from_edge_base_url(
    is_production: bool,
    base_url: Option<String>,
) -> Result<Arc<dyn ParcelInfoLookup>, StartupError> {
    // Parcel detail is read from the public R2 edge, not the catalog/v1 API (root ADR-0109).
    // The edge is a public CDN, so there is no workload token to configure.
    if let Some(base_url) = base_url {
        tracing::info!("parcel_lookup: R2 edge live");
        return foundation_parcel_lookup::build_foundation_platform_parcel_info_lookup(&base_url)
            .map_err(|error| {
                production_config_error(format!(
                    "FOUNDATION_PLATFORM_CATALOG_EDGE_BASE_URL invalid for parcel_lookup: {error}"
                ))
            });
    }
    build_noop_parcel_lookup(is_production)
}

fn build_noop_parcel_lookup(
    is_production: bool,
) -> Result<Arc<dyn ParcelInfoLookup>, StartupError> {
    if is_production {
        return Err(production_config_error(
            "FOUNDATION_PLATFORM_CATALOG_EDGE_BASE_URL must be set for parcel_lookup because parcel detail is served from the R2 edge",
        ));
    }
    tracing::warn!(
        "parcel_lookup: FOUNDATION_PLATFORM_CATALOG_EDGE_BASE_URL missing - NoOp empty result (dev only)"
    );
    Ok(Arc::new(NoOpParcelInfoLookup::new()))
}

fn build_foundation_service_auth(
    workload_identity_token_file: Option<String>,
) -> Result<FoundationServiceAuth, StartupError> {
    let token_file = workload_identity_token_file.ok_or_else(|| {
        production_config_error(
            "FOUNDATION_PLATFORM_WORKLOAD_IDENTITY_TOKEN_FILE must be set because Foundation Platform APIs require a Zitadel workload bearer",
        )
    })?;
    FoundationServiceAuth::from_workload_identity_token_file(token_file.as_str())
        .map_err(|error| production_config_error(error.to_string()))
}

pub fn build_photo_upload_issuer(
    is_production: bool,
) -> Result<Arc<dyn photo_upload::ListingPhotoUploadUrlIssuer>, StartupError> {
    build_photo_upload_issuer_from_config_result(
        is_production,
        photo_upload::ListingPhotoUploadConfig::from_env(),
    )
}

pub fn build_photo_upload_issuer_from_config_result(
    is_production: bool,
    config_result: Result<
        photo_upload::ListingPhotoUploadConfig,
        photo_upload::ListingPhotoUploadConfigError,
    >,
) -> Result<Arc<dyn photo_upload::ListingPhotoUploadUrlIssuer>, StartupError> {
    match config_result {
        Ok(config) => Ok(Arc::new(photo_upload::R2ListingPhotoUploadUrlIssuer::new(
            config,
        ))),
        Err(error) if is_production => Err(production_config_error(format!(
            "listing photo upload R2 config missing — production cannot issue mock upload URLs: {error}"
        ))),
        Err(error) => {
            tracing::warn!(
                error = %error,
                "listing photo upload R2 config missing — upload URL issuing disabled in dev"
            );
            Ok(Arc::new(photo_upload::DisabledListingPhotoUploadUrlIssuer))
        }
    }
}

pub fn build_photo_download_issuer(
    is_production: bool,
) -> Result<Arc<dyn photo_upload::ListingPhotoDownloadUrlIssuer>, StartupError> {
    build_photo_download_issuer_from_config_result(
        is_production,
        photo_upload::ListingPhotoUploadConfig::from_env(),
    )
}

pub fn build_photo_download_issuer_from_config_result(
    is_production: bool,
    config_result: Result<
        photo_upload::ListingPhotoUploadConfig,
        photo_upload::ListingPhotoUploadConfigError,
    >,
) -> Result<Arc<dyn photo_upload::ListingPhotoDownloadUrlIssuer>, StartupError> {
    match config_result {
        Ok(config) => Ok(Arc::new(
            photo_upload::R2ListingPhotoDownloadUrlIssuer::new(config),
        )),
        Err(error) if is_production => Err(production_config_error(format!(
            "listing photo download R2 config missing: {error}"
        ))),
        Err(error) => {
            tracing::warn!(
                error = %error,
                "listing photo download R2 config missing - photo download disabled in dev"
            );
            Ok(Arc::new(
                photo_upload::DisabledListingPhotoDownloadUrlIssuer,
            ))
        }
    }
}

pub fn build_photo_object_verifier(
    is_production: bool,
) -> Result<Arc<dyn photo_upload::ListingPhotoObjectVerifier>, StartupError> {
    build_photo_object_verifier_from_config_result(
        is_production,
        photo_upload::ListingPhotoUploadConfig::from_env(),
    )
}

pub fn build_photo_object_verifier_from_config_result(
    is_production: bool,
    config_result: Result<
        photo_upload::ListingPhotoUploadConfig,
        photo_upload::ListingPhotoUploadConfigError,
    >,
) -> Result<Arc<dyn photo_upload::ListingPhotoObjectVerifier>, StartupError> {
    match config_result {
        Ok(config) => Ok(Arc::new(photo_upload::R2ListingPhotoObjectVerifier::new(
            config,
        ))),
        Err(error) if is_production => Err(production_config_error(format!(
            "listing photo object verifier R2 config missing: {error}"
        ))),
        Err(error) => {
            tracing::warn!(
                error = %error,
                "listing photo object verifier R2 config missing - upload confirmation disabled in dev"
            );
            Ok(Arc::new(photo_upload::DisabledListingPhotoObjectVerifier))
        }
    }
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

pub fn build_redis_pool_shared(
    is_production: bool,
) -> Result<Option<Arc<deadpool_redis::Pool>>, StartupError> {
    let pool = optional_setting(Settings::from_env().redis_url)
        .map(create_redis_pool)
        .transpose()?;
    if pool.is_none() {
        if is_production {
            return Err(production_config_error(
                "REDIS_URL 미설정 — JTI denylist None = revoked token 통과 (fail-open). production 은 Redis 필수.",
            ));
        }
        tracing::warn!(
            "REDIS_URL not set — JTI denylist + readiness Redis check disabled (dev fail-open). production 은 fail-fast 차단됨."
        );
    }
    Ok(pool)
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

/// Builds the industrial-complex reader from the process environment.
///
/// # Errors
///
/// Returns a startup error when production is missing the Foundation Platform endpoint or when the
/// endpoint fails validation.
pub fn build_complex_reader(
    is_production: bool,
) -> Result<Arc<dyn routes::complexes::ComplexCatalogReader>, StartupError> {
    build_complex_reader_from_foundation_config(
        is_production,
        optional_setting(Settings::from_env().foundation_platform_api_base_url),
        optional_setting(Settings::from_env().foundation_platform_workload_identity_token_file),
    )
}

fn build_complex_reader_from_foundation_config(
    is_production: bool,
    base_url: Option<String>,
    workload_identity_token_file: Option<String>,
) -> Result<Arc<dyn routes::complexes::ComplexCatalogReader>, StartupError> {
    if let Some(base_url) = base_url {
        let auth = build_foundation_service_auth(workload_identity_token_file)?;
        tracing::info!("complex_catalog: Foundation Platform Catalog live");
        return complex_reader::build_foundation_platform_complex_catalog_reader(
            &base_url,
            Some(auth),
        )
        .map_err(|error| {
            production_config_error(format!(
                "FOUNDATION_PLATFORM_API_BASE_URL invalid for complex_catalog: {error}"
            ))
        });
    }
    if is_production {
        return Err(production_config_error(
            "FOUNDATION_PLATFORM_API_BASE_URL must be set for complex_catalog because Foundation Platform owns catalog industrial-complex data",
        ));
    }
    tracing::warn!(
        "complex_catalog: FOUNDATION_PLATFORM_API_BASE_URL missing - NoOp empty result (dev only)"
    );
    Ok(Arc::new(NoOpComplexCatalogReader))
}

/// The member API client, and who answers which member a sign-in token is: the member API, or the
/// dev verifier's synthetic members. Without the member API a dev server still signs in, but has no
/// bookmarks or notifications.
///
/// # Errors
///
/// Returns a startup error when a real verifier has no member API, or the member API endpoint or
/// workload token fails validation.
pub fn build_members(
    dev_mode: bool,
) -> Result<(routes::members::Members, Arc<dyn MemberDirectory>), StartupError> {
    let settings = Settings::from_env();
    let members = match optional_setting(settings.foundation_platform_member_api_base_url) {
        Some(base_url) => {
            let auth = build_foundation_service_auth(optional_setting(
                settings.foundation_platform_workload_identity_token_file,
            ))?;
            let client = MemberApiClient::new(&base_url, auth).map_err(|error| {
                production_config_error(format!(
                    "FOUNDATION_PLATFORM_MEMBER_API_BASE_URL invalid: {error}"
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
                "FOUNDATION_PLATFORM_MEMBER_API_BASE_URL must be set because a sign-in is a member of the platform member service",
            )
        })?
    };
    Ok((members, directory))
}

#[cfg(test)]
mod tests;
