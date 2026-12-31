//! The listings domain of the API platform: its record, its rules and its API.
//!
//! What a listing says is declared once, in `config/listing.contract.json` ([`fields`]). Where it stands is two words,
//! what is out and what is being changed, and every step between them is one table ([`listing::state`]) under one set
//! of rules ([`listing::rules`]). The `listing` schema of the platform's `foundation` database keeps every version;
//! one row a listing says what it is now, and whether it is seen is asked of the member service's own views each time
//! ([`visible`]).

use std::{str::FromStr as _, sync::Arc, time::Duration};

use anyhow::{anyhow, Context as _};
use foundation_identity_token::IdentityTokenVerifier;
use foundation_shared_kernel::{
    industry_codes::{industry_codes, IndustryCodes},
    panics::in_background,
    settings::{names, non_blank},
};
use service_shell::{Identities, Problem, RoleToken};
use sqlx::{
    postgres::{PgConnectOptions, PgPoolOptions},
    PgPool,
};

pub mod audit;
mod charge;
mod co_brokerage;
pub mod entrust;
pub mod erase;
pub mod fields;
pub mod list;
pub mod listing;
pub mod members;
mod openapi;
pub mod ownership;
pub mod photo;
pub mod place;
pub mod purge;
mod refusal;
pub mod report;
mod restore;
mod review;
mod routes;
pub mod validity;
pub mod visible;
pub mod wind_up;

pub use refusal::Reason;
pub use routes::{openapi_document, router};

use fields::Contract;
use list::filter::Properties;
use members::{MemberService, StoredMembers};
use photo::Photos;
use place::Places;

/// What a handler answers, or the refusal.
type Answer<T> = Result<T, Problem>;

/// What every handler has.
#[derive(Clone)]
pub struct AppState {
    /// The store.
    pub pool: PgPool,
    /// What a listing says.
    pub contract: Arc<Contract>,
    /// What an industry's code is called.
    pub industries: Arc<IndustryCodes>,
    /// What a filter may name.
    pub properties: Arc<Properties>,
    /// The member service.
    pub members: Arc<MemberService>,
    /// Where parcels are looked up; without it every new parcel waits.
    pub places: Option<Arc<Places>>,
    /// The photo store; without it no photo is taken.
    pub photos: Option<Arc<Photos>>,
}

/// Where the service listens: the server's own setting, and all its health check reads.
#[derive(Debug, clap::Args)]
pub struct Listen {
    /// The address and port.
    #[arg(long = "listen", env = "FOUNDATION_PLATFORM_LISTING_API_LISTEN", value_parser = non_blank, default_value = "127.0.0.1:8080")]
    pub listen: String,
}

/// The service's settings.
#[derive(Debug, clap::Args)]
pub struct ListingApiSettings {
    /// Where it listens.
    #[command(flatten)]
    pub at: Listen,
    /// The `foundation` database, whose `listing` schema is the store.
    #[arg(long = "database-url", env = names::LISTING_API_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// The store pool's most connections; the task sets it from the platform's one connection budget
    /// (aws-platform.contract.json `database.connection_budget.clients.listing_api`), counted at the service's `max_tasks`.
    #[arg(long = "db-max-connections", env = "FOUNDATION_PLATFORM_LISTING_API_DB_MAX_CONNECTIONS", value_parser = clap::value_parser!(u32).range(1..))]
    pub db_max_connections: u32,
    /// The issuer of the callers' sign-in tokens.
    #[arg(long = "oidc-issuer", env = "FOUNDATION_PLATFORM_LISTING_API_OIDC_ISSUER", value_parser = non_blank)]
    pub oidc_issuer: String,
    /// The audience of members' tokens (contract identity.audiences).
    #[arg(long = "oidc-audience", env = "FOUNDATION_PLATFORM_LISTING_API_OIDC_AUDIENCE", value_parser = non_blank)]
    pub oidc_audience: String,
    /// The audience of staff's tokens.
    #[arg(long = "staff-audience", env = "FOUNDATION_PLATFORM_LISTING_API_STAFF_AUDIENCE", value_parser = non_blank)]
    pub staff_audience: String,
    /// The member service's origin inside the VPC (contract `member_api.internal`).
    #[arg(long = "member-api-url", env = "FOUNDATION_PLATFORM_LISTING_API_MEMBER_API_URL", value_parser = non_blank)]
    pub member_api_url: String,
    /// The secret this service sends as its bearer on the member service's routes only it asks, when its role token is
    /// not taken.
    #[arg(long = "member-caller", env = "FOUNDATION_PLATFORM_LISTING_API_MEMBER_CALLER", hide_env_values = true, value_parser = non_blank)]
    pub member_caller: String,
    /// The data API's origin inside the VPC (contract `data_api.internal`), which says where a parcel is. Without it every
    /// new parcel waits.
    #[arg(long = "data-api-url", env = "FOUNDATION_PLATFORM_LISTING_API_DATA_API_URL", value_parser = non_blank)]
    pub data_api_url: Option<String>,
    /// The origin of the parcels' served documents, when it is not the edge contract's.
    #[arg(long = "documents-url", env = "FOUNDATION_PLATFORM_LISTING_API_DOCUMENTS_URL", value_parser = non_blank)]
    pub documents_url: Option<String>,
    /// The R2 credential vendor's function name; with the alias, the service takes photo uploads.
    #[arg(long = "photo-vendor", env = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_VENDOR", value_parser = non_blank)]
    pub photo_vendor: Option<String>,
    /// The vendor's alias of the listing API (`listing_api.photos.vend_alias` of the AWS contract).
    #[arg(long = "photo-vendor-alias", env = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_VENDOR_ALIAS", value_parser = non_blank)]
    pub photo_vendor_alias: Option<String>,
    /// The photo purge queue's URL (`listing_api.photo_purge` of the AWS contract); with the zone, the token and the
    /// prefixes, a photo no published listing names any longer is purged from the edge cache.
    #[arg(long = "photo-purge-queue", env = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_QUEUE", value_parser = non_blank)]
    pub photo_purge_queue: Option<String>,
    /// The Cloudflare zone id of the photo hosts.
    #[arg(long = "photo-purge-zone", env = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_ZONE", value_parser = non_blank)]
    pub photo_purge_zone: Option<String>,
    /// The Cloudflare token that may purge that zone's cache.
    #[arg(long = "photo-purge-token", env = "FOUNDATION_PLATFORM_EDGE_CACHE_WRITER_TOKEN", hide_env_values = true, value_parser = non_blank)]
    pub photo_purge_token: Option<String>,
    /// A JSON array of the URL prefixes a photo's key is purged at.
    #[arg(long = "photo-purge-prefixes", env = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_PREFIXES", value_parser = non_blank)]
    pub photo_purge_prefixes: Option<String>,
}

/// Who calls: a member or staff by a token of the one issuer.
fn identities(settings: &ListingApiSettings, pool: &PgPool) -> anyhow::Result<Identities> {
    let verifier = |audience: &str| {
        IdentityTokenVerifier::new(
            &settings.oidc_issuer,
            audience,
            Duration::from_secs(2),
            Duration::from_secs(5),
        )
        .map_err(|error| anyhow!("the sign-in token issuer: {error}"))
    };
    Ok(Identities {
        member_tokens: Some(Arc::new(verifier(&settings.oidc_audience)?)),
        staff_tokens: Some(Arc::new(verifier(&settings.staff_audience)?)),
        members: Some(Arc::new(StoredMembers(pool.clone()))),
        ..Identities::default()
    })
}

/// The photo purge, its queue taken in the background, or `None` when the settings name none of it (a setting missing
/// or wrong is logged: photos then stay in the edge cache until it expires them).
async fn photo_purge(settings: &ListingApiSettings) -> Option<Arc<purge::Purge>> {
    let (Some(queue), Some(zone), Some(token), Some(prefixes)) = (
        &settings.photo_purge_queue,
        &settings.photo_purge_zone,
        &settings.photo_purge_token,
        &settings.photo_purge_prefixes,
    ) else {
        tracing::warn!("no photo purge: a hidden photo stays in the edge cache until it expires");
        return None;
    };
    match purge::Purge::new(queue, zone, token, prefixes).await {
        Ok(purge) => {
            let purge = Arc::new(purge);
            let taking = Arc::clone(&purge);
            in_background(async move { taking.run().await });
            Some(purge)
        }
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "no photo purge");
            None
        }
    }
}

/// The photo store, or `None` when the settings name none or it does not answer: every upload is then refused.
async fn photos(settings: &ListingApiSettings) -> Option<Arc<Photos>> {
    let (vendor, alias) = settings
        .photo_vendor
        .as_ref()
        .zip(settings.photo_vendor_alias.as_ref())?;
    match Photos::from_vendor(vendor, alias).await {
        Ok(mut photos) => {
            photos.purge = photo_purge(settings).await;
            Some(Arc::new(photos))
        }
        Err(error) => {
            tracing::error!(error = format!("{error:#}"), "no photo store");
            None
        }
    }
}

/// The longest the service waits for its first look at the listings' land: ECS gives a new task 75 seconds to be healthy
/// (`startPeriod` and four checks 15 seconds apart), and the task before answers until then.
const FIRST_ROUND: Duration = Duration::from_secs(45);
/// The statements a connection keeps prepared, each in the store's memory, and each way to filter a list is another: a
/// busy connection held 42 MB with the 100 sqlx keeps, and holds 26 MB with these at the same cost a request.
const STATEMENTS: usize = 40;

/// Serves until a stop signal.
///
/// # Errors
/// The store does not connect, a setting is no address the service may call, or the server fails.
pub async fn serve(settings: &ListingApiSettings) -> anyhow::Result<()> {
    // The views of who is open cost so much on paper that PostgreSQL would compile each query, a second for a tile that
    // takes a fifth of one.
    let store = PgConnectOptions::from_str(&settings.database_url)
        .context("the listing store's address does not read")?
        .statement_cache_capacity(STATEMENTS)
        .options([("jit", "off")]);
    let pool = PgPoolOptions::new()
        .max_connections(settings.db_max_connections)
        .connect_with(store)
        .await
        .context("the listing store does not connect")?;
    let state = AppState {
        contract: Arc::new(Contract::load()?),
        industries: Arc::new(industry_codes()?),
        properties: Arc::new(Properties::declared(&fields::schema()?)?),
        members: Arc::new(MemberService::new(
            &settings.member_api_url,
            RoleToken::of_this_task("member-api").await,
            settings.member_caller.clone(),
        )?),
        places: settings
            .data_api_url
            .as_deref()
            .map(|data_api| Places::new(data_api, settings.documents_url.as_deref()).map(Arc::new))
            .transpose()?,
        photos: photos(settings).await,
        pool: pool.clone(),
    };
    if let Some(places) = state.places.clone() {
        place::values::first_round(&places, &pool, FIRST_ROUND).await;
        in_background(place::keep(state.clone()));
        in_background(place::values::keep(places, pool.clone()));
    }
    if let Some(photos) = state.photos.clone() {
        in_background(photo::keep(photos, pool.clone()));
    }
    let router = router(&state, identities(settings, &pool)?)?;
    service_shell::serve(&settings.at.listen, router).await
}
