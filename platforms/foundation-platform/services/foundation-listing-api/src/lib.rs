//! The listings domain of the API platform (root ADR-0655 domain 2, ADR-0658).
//!
//! No listing field is spelled here. `config/listing.contract.json` declares them: every write is
//! validated with it, the `OpenAPI` document publishes it, and a listing is stored as its shape in the
//! `attributes` object beside the few columns no field redesign touches (`COLUMNS`). A read joins the
//! two back into the contract's shape in the database, so a new field reaches the API by the contract
//! alone. Postgres is the write record; every version goes out with its outbox event to the lakehouse,
//! the history and analysis record (root ADR-0658 §1).

use std::net::SocketAddr;

use anyhow::{anyhow, bail, Context};
use axum::{
    extract::{Path, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
    Json, Router,
};
use foundation_shared_kernel::settings::non_blank;
use serde_json::{json, Map, Value};
use sqlx::{postgres::PgPoolOptions, PgPool};
use uuid::Uuid;

/// The one definition of a listing's fields (root ADR-0658 §1).
pub const CONTRACT: &str = include_str!("../../../config/listing.contract.json");

/// The contract's properties stored as columns of `listing.listing_version` (`x-listing.store:
/// column`); every other property is in `attributes`. The contract test holds the two lists equal.
pub const COLUMNS: [&str; 7] = [
    "listing_id",
    "status",
    "version",
    "published_at",
    "updated_at",
    "primary_pnu",
    "place_id",
];

/// A version in the contract's shape: its columns over its `attributes`.
macro_rules! shaped {
    () => {
        "jsonb_build_object('listing_id', listing_id, 'status', status, 'version', version,
            'published_at', published_at, 'updated_at', updated_at, 'primary_pnu', primary_pnu,
            'place_id', place_id) || attributes"
    };
}

/// What the public sees of a listing (root ADR-0658 §5): its newest published or closed version, when that
/// one is published. A revision in draft or review never hides it; a close does.
const PUBLISHED: &str = concat!(
    "SELECT ",
    shaped!(),
    " FROM (SELECT DISTINCT ON (listing_id) * FROM listing.listing_version
        WHERE listing_id = $1 AND status IN ('published', 'closed') ORDER BY listing_id, version DESC) AS shown
    WHERE status = 'published'"
);

/// A listing's newest version, whatever its stage: the one its owner edits.
const NEWEST: &str = concat!(
    "SELECT ",
    shaped!(),
    " FROM listing.listing_current WHERE listing_id = $1"
);

/// The type of the event every version is written with (root ADR-0658 §4).
pub const VERSION_APPENDED: &str = "listing.version.appended.v1";

/// A listing's next version and its outbox event, in one statement: its columns from the document, the rest
/// as `attributes`; the event carries the whole version to the lakehouse's history. Nothing is written
/// unless the version is one past the listing's newest (the first is 1).
const APPEND: &str = "WITH input AS (SELECT $1::jsonb AS l),
    appended AS (
        INSERT INTO listing.listing_version
            (listing_id, version, status, published_at, updated_at, primary_pnu, place_id, contract, attributes)
        SELECT (l->>'listing_id')::uuid, (l->>'version')::integer, l->>'status',
            (l->>'published_at')::timestamptz, (l->>'updated_at')::timestamptz, l->>'primary_pnu',
            l->>'place_id', $5, l - $2::text[]
        FROM input
        WHERE (l->>'version')::integer = 1 + coalesce(
            (SELECT max(version) FROM listing.listing_version WHERE listing_id = (l->>'listing_id')::uuid), 0)
        RETURNING listing_id, version, status, contract, recorded_at)
    INSERT INTO catalog.outbox_event (event_id, type, payload, occurred_at)
    SELECT $3, $4, jsonb_build_object('listing_id', listing_id, 'version', version, 'status', status,
        'contract', contract, 'recorded_at', recorded_at, 'listing', (SELECT l FROM input)), recorded_at
    FROM appended";

/// The contract as JSON.
///
/// # Errors
/// The contract is not JSON.
pub fn schema() -> anyhow::Result<Value> {
    serde_json::from_str(CONTRACT).context("config/listing.contract.json is not JSON")
}

/// The contract, compiled to check writes.
pub struct Contract {
    /// The contract's `$id`, which every version records.
    pub id: String,
    validator: jsonschema::Validator,
}

impl Contract {
    /// Compiles the contract, formats asserted (`date-time`, `uuid`, `date`).
    ///
    /// # Errors
    /// The contract is not JSON or not a schema.
    pub fn load() -> anyhow::Result<Self> {
        let schema = schema()?;
        let id = schema["$id"]
            .as_str()
            .context("config/listing.contract.json has no $id")?
            .to_owned();
        let validator = jsonschema::options()
            .should_validate_formats(true)
            .build(&schema)
            .map_err(|error| anyhow!("config/listing.contract.json is not a schema: {error}"))?;
        Ok(Self { id, validator })
    }

    /// Every way `listing` breaks the contract.
    #[must_use]
    pub fn violations(&self, listing: &Value) -> Vec<String> {
        self.validator
            .iter_errors(listing)
            .map(|error| error.to_string())
            .collect()
    }
}

/// What the public sees of `listing_id` in the contract's shape (`PUBLISHED`), or `None`: no such
/// listing, or none of its versions is published, or it was closed.
///
/// # Errors
/// The store cannot be read.
pub async fn published(pool: &PgPool, listing_id: Uuid) -> anyhow::Result<Option<Value>> {
    Ok(sqlx::query_scalar(PUBLISHED)
        .bind(listing_id)
        .fetch_optional(pool)
        .await?)
}

/// The newest version of `listing_id` in the contract's shape, whatever its stage, or `None`.
///
/// # Errors
/// The store cannot be read.
pub async fn newest(pool: &PgPool, listing_id: Uuid) -> anyhow::Result<Option<Value>> {
    Ok(sqlx::query_scalar(NEWEST)
        .bind(listing_id)
        .fetch_optional(pool)
        .await?)
}

/// Appends `listing` as its listing's next version with its event, after the contract checks it.
///
/// # Errors
/// The listing breaks the contract, its version is not one past its listing's newest, or the store
/// refuses the write.
pub async fn append(pool: &PgPool, contract: &Contract, listing: &Value) -> anyhow::Result<()> {
    let violations = contract.violations(listing);
    if !violations.is_empty() {
        bail!("the listing breaks its contract: {}", violations.join("; "));
    }
    let written = sqlx::query(APPEND)
        .bind(listing)
        .bind(COLUMNS.as_slice())
        .bind(Uuid::now_v7())
        .bind(VERSION_APPENDED)
        .bind(&contract.id)
        .execute(pool)
        .await?
        .rows_affected();
    if written == 0 {
        bail!(
            "listing {} version {} is not one past its newest version",
            listing["listing_id"],
            listing["version"]
        );
    }
    Ok(())
}

/// The routes.
pub fn router(pool: PgPool) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/listings/{listing_id}", get(listing))
        .with_state(pool)
}

/// `GET /v1/listings/{listing_id}`: a published listing, `404` for any other (root ADR-0658 §5, §8).
async fn listing(State(pool): State<PgPool>, Path(listing_id): Path<Uuid>) -> Response {
    match published(&pool, listing_id).await {
        Ok(Some(listing)) => Json(listing).into_response(),
        Ok(None) => StatusCode::NOT_FOUND.into_response(),
        Err(error) => {
            tracing::error!(%listing_id, error = format!("{error:#}"), "a listing read failed");
            StatusCode::INTERNAL_SERVER_ERROR.into_response()
        }
    }
}

/// The listing API's `OpenAPI` 3.1 document (`docs/openapi/listing.v1.json`).
///
/// Its `Listing` schema is the contract with its `x-` keys and notes left out and its `$defs` lifted into the components
/// (root ADR-0658 §2): `OpenAPI` 3.1 schemas are JSON Schema 2020-12.
///
/// # Errors
/// The contract is not a JSON object.
pub fn openapi_document() -> anyhow::Result<Value> {
    let Value::Object(mut listing) = schema()? else {
        bail!("config/listing.contract.json is not an object");
    };
    let mut schemas = match listing.remove("$defs") {
        Some(Value::Object(defs)) => defs,
        _ => Map::new(),
    };
    listing.remove("$schema");
    listing.remove("$id");
    schemas.insert("Listing".to_owned(), Value::Object(listing));
    let mut document = json!({
        "openapi": "3.1.0",
        "info": { "title": "Perfectory listing API", "version": "1" },
        "paths": {
            "/v1/listings/{listing_id}": {
                "get": {
                    "operationId": "listing",
                    "summary": "게시된 매물 하나.",
                    "parameters": [{
                        "name": "listing_id",
                        "in": "path",
                        "required": true,
                        "schema": { "type": "string", "format": "uuid" }
                    }],
                    "responses": {
                        "200": {
                            "description": "게시된 매물.",
                            "content": { "application/json": { "schema": { "$ref": "#/components/schemas/Listing" } } }
                        },
                        "404": { "description": "그런 매물이 없거나 게시되지 않았다." }
                    }
                }
            }
        },
        "components": { "schemas": schemas }
    });
    publish(&mut document);
    Ok(document)
}

/// Leaves out the contract's `x-` keys and notes and points its `$defs` references at the components.
fn publish(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.retain(|key, _| !key.starts_with("x-") && key != "$comment");
            if let Some(Value::String(reference)) = map.get_mut("$ref") {
                *reference = reference.replace("#/$defs/", "#/components/schemas/");
            }
            map.values_mut().for_each(publish);
        }
        Value::Array(items) => items.iter_mut().for_each(publish),
        _ => {}
    }
}

/// The service's settings.
#[derive(Debug, clap::Args)]
pub struct ListingApiSettings {
    /// Where the service listens.
    #[arg(long = "listen", env = "FOUNDATION_PLATFORM_LISTING_API_LISTEN", value_parser = non_blank, default_value = "127.0.0.1:8080")]
    pub listen: String,
    /// The `foundation` database, whose `listing` schema is the store.
    #[arg(long = "database-url", env = "FOUNDATION_PLATFORM_LISTING_API_DATABASE_URL", value_parser = non_blank)]
    pub database_url: String,
}

/// Serves until the process is stopped.
///
/// # Errors
/// The store does not connect, the address does not parse or bind, or the server fails.
pub async fn serve(settings: &ListingApiSettings) -> anyhow::Result<()> {
    let pool = PgPoolOptions::new()
        .connect(&settings.database_url)
        .await
        .context("the listing store does not connect")?;
    let address: SocketAddr = settings
        .listen
        .parse()
        .with_context(|| format!("{} is not an address to listen on", settings.listen))?;
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "the listing API listens");
    // shortcut: no graceful shutdown (a stop drops reads in flight), until the service is deployed.
    axum::serve(listener, router(pool)).await?;
    Ok(())
}
