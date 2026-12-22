//! The listings domain of the API platform.
//!
//! No listing field is spelled here. `config/listing.contract.json` declares them: every write is
//! validated with it, the `OpenAPI` document publishes it, and a listing is stored as its shape in the
//! `attributes` object beside the few columns no field redesign touches (`COLUMNS`). A read joins the
//! two back into the contract's shape in the database, so a new field reaches the API by the contract
//! alone. Postgres is the record, every version kept; each goes out with its outbox event to the
//! member service. A listing and the list are read from Postgres, so a write is seen at once; the list takes each
//! listing's point and place attributes from memory, which the background fills from the lakehouse (`places`).

pub mod activity;
pub mod erase;
pub mod filter;
pub mod hold;
pub mod members;
pub mod photo;
mod places;
pub mod placing;
mod purge;
pub mod rehome;
pub mod report;
pub mod write;
pub mod write_openapi;

use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    path::PathBuf,
    sync::Arc,
};

use anyhow::{anyhow, bail, Context};
use axum::{
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use foundation_shared_kernel::{limits, panics::in_background, settings::non_blank};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sqlx::{postgres::PgPoolOptions, PgConnection, PgPool};
use tower_http::{catch_panic::CatchPanicLayer, timeout::TimeoutLayer};
use uuid::Uuid;

/// The one definition of a listing's fields.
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

pub use places::{Listed, ListingPlaces, Located, Page};

/// What the public sees of the listings in `versions`.
///
/// Each one's newest published, paused or closed version, when that one is published, narrowed by `and`
/// (` AND …` or empty). A revision in draft or review never hides it; a pause or a close does. The one statement of the rule: the store's read of one
/// listing and the list both run it.
#[must_use]
pub fn shown(versions: &str, and: &str) -> String {
    format!(
        "SELECT * FROM (SELECT DISTINCT ON (listing_id) * FROM {versions} \
         WHERE status IN ('published', 'paused', 'closed'){and} ORDER BY listing_id, version DESC) AS newest \
         WHERE status = 'published'"
    )
}

/// Who reads, and so which visibilities of a shown listing they see.
///
/// The contract's `visibility`, and the one rule every read applies over [`shown`]. The list keeps a page to what its caller sees, the one read answers
/// `404` for any other, and the photos the edge serves are those [`Audience::Anyone`] sees. A listing's holders (its
/// owner, a member of its office, a representative of its business) and reviewers see it whatever its visibility, on
/// the one read; a version that names no visibility is seen by none but them.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Audience {
    /// Anyone, signed in or not.
    Anyone,
    /// A member who represents a tax-office-verified business now; a broker of an office alone is not one.
    VerifiedBusiness,
}

impl Audience {
    /// The visibilities this audience sees.
    #[must_use]
    pub const fn visibilities(self) -> &'static [&'static str] {
        match self {
            Self::Anyone => &["public"],
            Self::VerifiedBusiness => &["public", "verified_business"],
        }
    }

    /// Whether this audience sees `listing` (a version in the contract's shape).
    #[must_use]
    pub fn sees(self, listing: &Value) -> bool {
        listing["visibility"]
            .as_str()
            .is_some_and(|visibility| self.visibilities().contains(&visibility))
    }
}

/// A listing's newest version, whatever its stage: the one its owner edits.
const NEWEST: &str = concat!(
    "SELECT ",
    shaped!(),
    " FROM listing.listing_current WHERE listing_id = $1"
);

/// The type of the event every version is written with.
pub const VERSION_APPENDED: &str = foundation_outbox::LISTING_VERSION_APPENDED;

/// A listing's next version and its outbox event, in one statement: its columns from the document, the rest
/// as `attributes`, and who holds it (its owner and office or business, never published; the newest version's when not given,
/// and no owner at all when the owner is let go: an office's listing handed over when its owner left);
/// the event carries the whole version and its owner to the member service, which tells
/// them what review made of it (the listing service writes nothing of a member). Nothing is written unless the version is one past the listing's newest (the first is 1).
const APPEND: &str = "WITH input AS (SELECT $1::jsonb AS l),
    appended AS (
        INSERT INTO listing.listing_version
            (listing_id, version, status, published_at, updated_at, primary_pnu, place_id, contract, attributes,
             owner_member_id, brokerage_id, business_id, written_by, written_as, action)
        SELECT (l->>'listing_id')::uuid, (l->>'version')::integer, l->>'status',
            (l->>'published_at')::timestamptz, (l->>'updated_at')::timestamptz, l->>'primary_pnu',
            l->>'place_id', $5, l - $2::text[],
            CASE WHEN $9 THEN NULL ELSE coalesce($6::uuid, newest.owner_member_id) END, coalesce($7::uuid, newest.brokerage_id),
            coalesce($8::uuid, newest.business_id), $10::uuid, $11, $12
        FROM input LEFT JOIN listing.listing_current AS newest ON newest.listing_id = (l->>'listing_id')::uuid
        WHERE (l->>'version')::integer = 1 + coalesce(
            (SELECT max(version) FROM listing.listing_version WHERE listing_id = (l->>'listing_id')::uuid), 0)
        RETURNING listing_id, version, status, contract, recorded_at, owner_member_id)
    INSERT INTO listing.outbox_event (event_id, type, payload, occurred_at)
    SELECT $3, $4, jsonb_build_object('listing_id', listing_id, 'version', version, 'status', status,
        'contract', contract, 'recorded_at', recorded_at, 'owner_member_id', owner_member_id,
        'listing', (SELECT l FROM input)), recorded_at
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

/// What the public sees of `listing_id` in the contract's shape ([`shown`]), or `None`: no such
/// listing, or none of its versions is published, or it was closed.
///
/// # Errors
/// The store cannot be read.
pub async fn published(pool: &PgPool, listing_id: Uuid) -> anyhow::Result<Option<Value>> {
    let query = format!(
        "SELECT {} FROM ({}) AS shown",
        shaped!(),
        shown("listing.listing_version", " AND listing_id = $1")
    );
    Ok(sqlx::query_scalar(&query)
        .bind(listing_id)
        .fetch_optional(pool)
        .await?)
}

/// One page of the public listings `audience` sees, read from the store.
///
/// The store's [`shown`] versions, newest id first, each with where its place is (`places`; none without them),
/// that `filter` keeps and whose point is in `bbox` (west, south, east, north), after `after` (an id), at most
/// `limit` of them.
///
/// # Errors
/// The store cannot be read.
pub async fn page(
    pool: &PgPool,
    places: Option<&ListingPlaces>,
    audience: Audience,
    after: Option<&str>,
    limit: u32,
    filter: Option<&filter::Filter>,
    bbox: Option<[f64; 4]>,
) -> anyhow::Result<Page> {
    let query = format!(
        "SELECT {} FROM ({}) AS shown ORDER BY listing_id DESC",
        shaped!(),
        shown("listing.listing_version", "")
    );
    let seen: Vec<Value> = sqlx::query_scalar::<_, Value>(&query)
        .fetch_all(pool)
        .await?
        .into_iter()
        .filter(|document| audience.sees(document))
        .collect();
    let wanted: BTreeSet<String> = seen
        .iter()
        .filter_map(|document| document["place_id"].as_str().map(str::to_owned))
        .collect();
    let located = places.map_or_else(BTreeMap::new, |places| places.of(&wanted));
    // shortcut: [scale-ledger S37] the filter judges every public listing in memory, until there are too many for
    // that (then the same filter is served as SQL and tiles).
    let kept: Vec<Listed> = seen
        .into_iter()
        .map(|document| {
            let at = document["place_id"]
                .as_str()
                .and_then(|place| located.get(place))
                .cloned()
                .unwrap_or_default();
            Listed {
                document,
                point: at.point,
                place: at.place,
            }
        })
        .filter(|listed| filter.is_none_or(|filter| filter.keeps(&listed.document, &listed.place)))
        .filter(|listed| {
            bbox.is_none_or(|bbox| listed.point.is_some_and(|at| places::within(at, bbox)))
        })
        .collect();
    Ok(Page {
        number_matched: kept.len() as u64,
        listings: kept
            .into_iter()
            .filter(|listed| {
                after.is_none_or(|after| listed.document["listing_id"].as_str() < Some(after))
            })
            .take(limit as usize)
            .collect(),
    })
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

/// A listing's newest version with who holds it, read by a write.
pub struct Held {
    /// The version in the contract's shape.
    pub document: Value,
    /// The member who owns it.
    pub owner: Option<Uuid>,
    /// The office it is listed by.
    pub brokerage: Option<Uuid>,
    /// The business it is listed by directly.
    pub business: Option<Uuid>,
    /// The contract `$id` it was written under.
    pub contract: String,
}

/// The newest version of `listing_id` with its owner and office or business, or `None`.
///
/// # Errors
/// The store cannot be read.
pub async fn held(pool: &PgPool, listing_id: Uuid) -> anyhow::Result<Option<Held>> {
    let query = concat!(
        "SELECT ",
        shaped!(),
        ", owner_member_id, brokerage_id, business_id, contract FROM listing.listing_current WHERE listing_id = $1"
    );
    Ok(
        sqlx::query_as::<_, (Value, Option<Uuid>, Option<Uuid>, Option<Uuid>, String)>(query)
            .bind(listing_id)
            .fetch_optional(pool)
            .await?
            .map(|(document, owner, brokerage, business, contract)| Held {
                document,
                owner,
                brokerage,
                business,
                contract,
            }),
    )
}

/// The reason of a listing's (`c`) latest rejection while it has not gone back to review since: shown on the rejected
/// version and on the drafts that edit it, until a submit (or a publish) leaves it behind.
const REJECTION: &str = "(SELECT r.reason FROM listing.rejection_reason AS r \
     WHERE r.listing_id = c.listing_id::text AND NOT EXISTS (SELECT FROM listing.listing_version AS later \
         WHERE later.listing_id = c.listing_id AND later.version > r.version AND later.status <> 'draft') \
     ORDER BY r.version DESC LIMIT 1)";

/// Which listings a member's list holds.
#[derive(Clone, Copy, Debug)]
pub enum Mine<'a> {
    /// Those the member owns, of no office or business or of one they still hold (a listing is its office's or
    /// business's: one who left it no longer sees it as theirs).
    Owned(Uuid, &'a [Uuid], &'a [Uuid]),
    /// Those listed by one of these offices or businesses: the member's colleagues'.
    ByOffices(&'a [Uuid], &'a [Uuid]),
}

/// A page of a member's listings (`mine`), at most `limit` after `after`.
///
/// Each one's newest version, the latest written first, with the reason of its rejection ([`REJECTION`]) and the key
/// the next page starts after (its `updated_at` in microseconds, its id).
///
/// # Errors
/// The store refuses the read.
pub async fn members_listings(
    pool: &PgPool,
    mine: Mine<'_>,
    after: Option<(i64, Uuid)>,
    limit: i64,
) -> anyhow::Result<Vec<(Value, Option<String>, i64, Uuid)>> {
    let (owner, offices, businesses): (Option<Uuid>, &[Uuid], &[Uuid]) = match mine {
        Mine::Owned(owner, offices, businesses) => (Some(owner), offices, businesses),
        Mine::ByOffices(offices, businesses) => (None, offices, businesses),
    };
    let query = format!(
        "SELECT {}, {REJECTION}, stamp, listing_id FROM (SELECT *, \
         floor(extract(epoch FROM updated_at) * 1000000)::bigint AS stamp FROM listing.listing_current \
         WHERE CASE WHEN $1::uuid IS NULL THEN brokerage_id = ANY($2) OR business_id = ANY($6) \
         ELSE owner_member_id = $1 AND coalesce(brokerage_id = ANY($2), true) \
         AND coalesce(business_id = ANY($6), true) END) AS c \
         WHERE $3::bigint IS NULL OR (stamp, listing_id) < ($3, $4) ORDER BY stamp DESC, listing_id DESC LIMIT $5",
        shaped!()
    );
    Ok(sqlx::query_as(&query)
        .bind(owner)
        .bind(offices)
        .bind(after.map(|(stamp, _)| stamp))
        .bind(after.map(|(_, id)| id))
        .bind(limit)
        .bind(businesses)
        .fetch_all(pool)
        .await?)
}

/// The reason review gave when the newest version of `listing_id` is a rejection, or `None`.
///
/// # Errors
/// The store refuses the read.
pub async fn rejection(pool: &PgPool, listing_id: Uuid) -> anyhow::Result<Option<String>> {
    let query =
        format!("SELECT {REJECTION} FROM listing.listing_current AS c WHERE listing_id = $1");
    Ok(sqlx::query_scalar::<_, Option<String>>(&query)
        .bind(listing_id)
        .fetch_optional(pool)
        .await?
        .flatten())
}

/// The listings waiting for review: a page of at most `limit` after `after`.
///
/// Each one's newest version, in review, the longest waiting first, with the key the next page starts after (its
/// `updated_at` in microseconds, its id).
///
/// # Errors
/// The store refuses the read.
pub async fn in_review(
    pool: &PgPool,
    after: Option<(i64, Uuid)>,
    limit: i64,
) -> anyhow::Result<Vec<(Value, i64, Uuid)>> {
    let query = concat!(
        "SELECT ",
        shaped!(),
        ", waited, listing_id FROM (SELECT *, floor(extract(epoch FROM updated_at) * 1000000)::bigint AS waited \
         FROM listing.listing_current WHERE status = 'in_review') AS waiting \
         WHERE $1::bigint IS NULL OR (waited, listing_id) > ($1, $2) ORDER BY waited, listing_id LIMIT $3"
    );
    Ok(sqlx::query_as(query)
        .bind(after.map(|(waited, _)| waited))
        .bind(after.map(|(_, id)| id))
        .bind(limit)
        .fetch_all(pool)
        .await?)
}

/// Who writes a version and as what: the member (`None` for staff and the system), their `part` (`representative`,
/// `broker`, `assistant`, `business`, `staff` or `system`) and the lifecycle `action`.
pub struct Writer<'a> {
    /// The member who writes it.
    pub member: Option<Uuid>,
    /// What they write it as.
    pub part: &'a str,
    /// The lifecycle action.
    pub action: &'a str,
}

/// Appends `listing` in `connection` as its listing's next version with its event, after the contract checks it.
///
/// It is held by `owner` and `brokerage` or `business` (each the newest version's when `None`; no owner when
/// `owner_let_go`), and records `recorded` as its contract (an erasure keeps the closed version's), this contract's
/// `$id` when `None`, and `writer`; `false` when its version is not one past its listing's newest.
///
/// # Errors
/// The listing breaks the contract, or the store refuses the write.
#[allow(clippy::too_many_arguments)] // one statement's binds, each the version's own
pub async fn append_in(
    connection: &mut PgConnection,
    contract: &Contract,
    listing: &Value,
    owner: Option<Uuid>,
    brokerage: Option<Uuid>,
    business: Option<Uuid>,
    recorded: Option<&str>,
    owner_let_go: bool,
    writer: &Writer<'_>,
) -> anyhow::Result<bool> {
    let violations = contract.violations(listing);
    if !violations.is_empty() {
        bail!("the listing breaks its contract: {}", violations.join("; "));
    }
    let written = sqlx::query(APPEND)
        .bind(listing)
        .bind(COLUMNS.as_slice())
        .bind(Uuid::now_v7())
        .bind(VERSION_APPENDED)
        .bind(recorded.unwrap_or(&contract.id))
        .bind(owner)
        .bind(brokerage)
        .bind(business)
        .bind(owner_let_go)
        .bind(writer.member)
        .bind(writer.part)
        .bind(writer.action)
        .execute(connection)
        .await?
        .rows_affected();
    Ok(written > 0)
}

/// Appends `listing` as its listing's next version with its event, after the contract checks it.
///
/// # Errors
/// The listing breaks the contract, its version is not one past its listing's newest, or the store
/// refuses the write.
pub async fn append(pool: &PgPool, contract: &Contract, listing: &Value) -> anyhow::Result<()> {
    if !append_in(
        &mut *pool.acquire().await?,
        contract,
        listing,
        None,
        None,
        None,
        None,
        false,
        &Writer {
            member: None,
            part: "system",
            // Its one caller is the old gongzzang listings' import.
            action: "import",
        },
    )
    .await?
    {
        bail!(
            "listing {} version {} is not one past its newest version",
            listing["listing_id"],
            listing["version"]
        );
    }
    Ok(())
}

/// What every request reads: the store, and the places when the service has a catalog.
#[derive(Clone)]
pub struct AppState {
    /// The listing store.
    pub pool: PgPool,
    /// Where the listed listings are; `None` lists every listing without a point or place attributes.
    pub places: Option<Arc<ListingPlaces>>,
    /// What the list's filter may name (the contract's filters).
    pub queryables: Arc<filter::Queryables>,
    /// What the writes need; `None` answers every write `503`.
    pub writes: Option<Arc<write::Writes>>,
    /// The photo store; `None` answers every photo upload `503`.
    pub photos: Option<Arc<photo::Photos>>,
}

/// The routes.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/listings", get(listings).post(write::create))
        .route("/v1/listings/queryables", get(queryables))
        .route("/v1/listings/mine", get(write::mine))
        .route("/v1/listings/activity", get(activity::activity))
        .route("/v1/listings/photos", post(photo::upload))
        // POST is a transition, `{listing_id}:{action}` (write::act): one segment, as places:lookup.
        .route(
            "/v1/listings/{listing_id}",
            get(listing).put(write::edit).post(write::act),
        )
        .route("/v1/listings/{listing_id}/newest", get(write::newest_one))
        .route("/v1/listings/{listing_id}/photos", get(write::shown_photos))
        .route("/v1/listings/{listing_id}/reports", post(report::file))
        .route("/v1/review/listings", get(write::review_queue))
        .route("/v1/review/listings/{listing_id}", get(write::review_one))
        .route("/v1/review/reports", get(report::review_queue))
        // POST is the decision, `{report_id}:decide` (report::decide), as a listing's transition.
        .route(
            "/v1/review/reports/{report_id}",
            get(report::review_one).post(report::decide),
        )
        .layer(TimeoutLayer::with_status_code(
            StatusCode::GATEWAY_TIMEOUT,
            limits::REQUEST,
        ))
        // Copies the put file in the object store.
        .route("/v1/listings/photos/{upload_id}", post(photo::confirm))
        .layer(TimeoutLayer::with_status_code(
            StatusCode::GATEWAY_TIMEOUT,
            limits::LONG_REQUEST,
        ))
        .layer(CatchPanicLayer::new())
        .with_state(state)
        // The edge keeps each body and asks again with its tag (foundation_http_validators).
        .layer(axum::middleware::from_fn(
            foundation_http_validators::validate,
        ))
}

/// The most listings one page holds, and how many a page holds unasked.
const LIMIT: (u32, u32) = (100, 20);

/// `GET /v1/listings`'s query.
#[derive(Debug, Deserialize)]
pub struct ListParams {
    /// The page's size, 1 to 100.
    pub limit: Option<u32>,
    /// The `next` of the page before.
    pub after: Option<Uuid>,
    /// A CQL2-JSON filter over the queryables ([`filter`]).
    pub filter: Option<String>,
    /// The filter's language: `cql2-json`, the only one.
    #[serde(rename = "filter-lang")]
    pub filter_lang: Option<String>,
    /// Only the listings whose point is in this box: `west,south,east,north` (EPSG:4326).
    pub bbox: Option<String>,
    /// The answer's form: `json` (the default, a `ListingPage`) or `geojson` (a feature collection
    /// for the map).
    pub f: Option<String>,
}

/// `west,south,east,north`, west not east of east and south not north of north.
fn bbox(text: &str) -> Result<[f64; 4], &'static str> {
    const WHAT: &str = "bbox is west,south,east,north in degrees";
    let values = text
        .split(',')
        .map(|value| value.trim().parse::<f64>().map_err(|_| WHAT))
        .collect::<Result<Vec<_>, _>>()?;
    match values.as_slice() {
        [west, south, east, north] if west <= east && south <= north => {
            Ok([*west, *south, *east, *north])
        }
        _ => Err(WHAT),
    }
}

/// A page as a `GeoJSON` feature collection: each listing a feature at its point (none when it has
/// none), its document the feature's properties.
fn feature_collection(listings: &[Listed], number_matched: u64, next: &Value) -> Value {
    let features: Vec<Value> = listings
        .iter()
        .map(|listed| {
            json!({
                "type": "Feature",
                "id": listed.document["listing_id"],
                "geometry": listed.point.map(|point| json!({ "type": "Point", "coordinates": point })),
                "properties": listed.document,
            })
        })
        .collect();
    json!({
        "type": "FeatureCollection",
        "features": features,
        "numberMatched": number_matched,
        "numberReturned": listings.len(),
        "next": next,
    })
}

/// `GET /v1/listings`: the published listings its caller sees ([`Audience`]), newest id first, in pages (slice 5).
async fn listings(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(params): Query<ListParams>,
) -> Response {
    let limit = params.limit.unwrap_or(LIMIT.1);
    if !(1..=LIMIT.0).contains(&limit) {
        return (StatusCode::BAD_REQUEST, "limit is 1 to 100").into_response();
    }
    let lang = params.filter_lang.as_deref();
    let filter = match params
        .filter
        .as_deref()
        .map(|text| filter::Filter::parse(lang, text, &state.queryables))
        .transpose()
    {
        Ok(filter) => filter,
        Err(why) => return (StatusCode::BAD_REQUEST, why).into_response(),
    };
    let bbox = match params.bbox.as_deref().map(bbox).transpose() {
        Ok(bbox) => bbox,
        Err(why) => return (StatusCode::BAD_REQUEST, why).into_response(),
    };
    let geojson = match params.f.as_deref() {
        None | Some("json") => false,
        Some("geojson") => true,
        Some(_) => return (StatusCode::BAD_REQUEST, "f is json or geojson").into_response(),
    };
    let audience = match write::audience(&state, &headers).await {
        Ok(audience) => audience,
        Err(refusal) => return refusal,
    };
    match page(
        &state.pool,
        state.places.as_deref(),
        audience,
        params.after.map(|id| id.to_string()).as_deref(),
        limit,
        filter.as_ref(),
        bbox,
    )
    .await
    {
        Ok(Page {
            listings,
            number_matched,
        }) => {
            let next = listings
                .last()
                .filter(|_| listings.len() == limit as usize)
                .map_or(Value::Null, |last| last.document["listing_id"].clone());
            if geojson {
                return (
                    [(axum::http::header::CONTENT_TYPE, "application/geo+json")],
                    Json(feature_collection(&listings, number_matched, &next)),
                )
                    .into_response();
            }
            let documents: Vec<&Value> = listings.iter().map(|listed| &listed.document).collect();
            Json(json!({ "listings": documents, "number_matched": number_matched, "next": next }))
                .into_response()
        }
        Err(error) => {
            tracing::error!(
                error = format!("{error:#}"),
                "the listing store did not answer the list"
            );
            StatusCode::SERVICE_UNAVAILABLE.into_response()
        }
    }
}

/// `GET /v1/listings/queryables`: what the list's filter may name (OGC API Features Part 3).
async fn queryables(State(state): State<AppState>) -> Response {
    (
        [(axum::http::header::CONTENT_TYPE, "application/schema+json")],
        Json(state.queryables.document.clone()),
    )
        .into_response()
}

/// `GET /v1/listings/{listing_id}`: a published listing its caller sees ([`write::seen`]), `404` for any other.
async fn listing(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(listing_id): Path<Uuid>,
) -> Response {
    match write::seen(&state, &headers, listing_id).await {
        Ok(listing) => Json(listing).into_response(),
        Err(refusal) => refusal,
    }
}

/// The listing API's `OpenAPI` 3.1 document (`generated/openapi/listing.v1.json`).
///
/// Its `Listing` schema is the contract with its `x-` keys and notes left out and its `$defs` lifted into the
/// components: `OpenAPI` 3.1 schemas are JSON Schema 2020-12.
///
/// # Errors
/// The contract is not a JSON object.
// Most of it is the document's own JSON.
#[allow(clippy::too_many_lines)]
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
    let lifecycle = write::Lifecycle::from_contract(&Value::Object(listing.clone()))?;
    schemas.insert(
        "ListingFields".to_owned(),
        write_openapi::fields_schema(&listing),
    );
    schemas.insert("Listing".to_owned(), Value::Object(listing));
    page_schemas(&mut schemas);
    let mut document = json!({
        "openapi": "3.1.0",
        "info": { "title": "Perfectory listing API", "version": "1" },
        "paths": {
            "/v1/listings": {
                "get": {
                    "operationId": "listings",
                    "summary": "게시된 매물 중 부른 이가 보는 것(visibility: 토큰 없으면 public, 인증 사업자 대표면 public 과 verified_business), 필터가 남긴 것을 id 가 새것부터 쪽마다.",
                    "security": [{}, { "member": [] }],
                    "parameters": [
                        {
                            "name": "limit",
                            "in": "query",
                            "schema": { "type": "integer", "minimum": 1, "maximum": LIMIT.0, "default": LIMIT.1 }
                        },
                        {
                            "name": "after",
                            "in": "query",
                            "description": "앞 쪽의 next.",
                            "schema": { "type": "string", "format": "uuid" }
                        },
                        {
                            "name": "filter",
                            "in": "query",
                            "description": "CQL2-JSON 필터: and·or·not, = <> < <= > >=, in, isNull. 속성은 /v1/listings/queryables 의 것만.",
                            "schema": { "type": "string" }
                        },
                        {
                            "name": "filter-lang",
                            "in": "query",
                            "schema": { "type": "string", "enum": [filter::FILTER_LANG], "default": filter::FILTER_LANG }
                        },
                        {"name": "bbox", "in": "query", "description": "위치가 이 상자 안인 매물만: 서,남,동,북 (경위도, EPSG:4326).", "schema": {"type": "string"}},
                        {"name": "f", "in": "query", "description": "답의 모양: json(ListingPage) 또는 geojson(ListingFeatureCollection, 지도용).", "schema": {"type": "string", "enum": ["json", "geojson"], "default": "json"}}
                    ],
                    "responses": {
                        "200": {
                            "description": "한 쪽.",
                            "content": {
                                "application/json": { "schema": { "$ref": "#/components/schemas/ListingPage" } },
                                "application/geo+json": { "schema": { "$ref": "#/components/schemas/ListingFeatureCollection" } }
                            }
                        },
                        "400": { "description": "limit 이 1~100 밖이거나, 필터를 읽을 수 없거나 queryables 밖의 속성을 말하거나, bbox·f 가 틀렸다." },
                        "401": { "description": "로그인 토큰이 맞지 않다." },
                        "503": { "description": "매물 저장소를 읽지 못했거나 토큰 발급자가 답하지 않았다." }
                    }
                }
            },
            "/v1/listings/queryables": {
                "get": {
                    "operationId": "listingQueryables",
                    "summary": "목록 필터가 말할 수 있는 속성 (OGC API Features Part 3 queryables).",
                    "responses": {
                        "200": {
                            "description": "속성마다 하나씩, JSON Schema 객체.",
                            "content": { "application/schema+json": { "schema": { "type": "object" } } }
                        }
                    }
                }
            },
            "/v1/listings/{listing_id}": {
                "get": {
                    "operationId": "listing",
                    "summary": "게시된 매물 하나: 부른 이가 보는 것(목록과 같은 규칙), 그리고 소유자·사무소 소속·사업자 대표·검토자에게는 visibility 와 상관없이.",
                    "security": [{}, { "member": [] }],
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
                        "401": { "description": "로그인 토큰이 맞지 않다." },
                        "404": { "description": "그런 매물이 없거나, 게시되지 않았거나, 부른 이가 볼 수 없다." }
                    }
                }
            }
        },
        "components": {
            "schemas": schemas,
            "securitySchemes": { "member": { "type": "http", "scheme": "bearer", "bearerFormat": "JWT", "description": "회원의 로그인 토큰 (Zitadel)." } }
        }
    });
    write_openapi::operations(&mut document, &lifecycle);
    activity::operations(&mut document["paths"]);
    photo::operations(&mut document);
    publish(&mut document);
    Ok(document)
}

/// The two shapes of a page: the list (`ListingPage`) and the map (`ListingFeatureCollection`).
fn page_schemas(schemas: &mut Map<String, Value>) {
    schemas.insert(
        "ListingFeatureCollection".to_owned(),
        json!({"type": "object", "description": "지도용: 매물마다 대표 장소 필지의 중심점에 놓인 지물 하나.", "required": ["type", "features", "numberMatched", "numberReturned", "next"], "properties": {"type": {"const": "FeatureCollection"}, "features": {"type": "array", "items": {"type": "object", "required": ["type", "id", "geometry", "properties"], "properties": {"type": {"const": "Feature"}, "id": {"type": "string", "format": "uuid"}, "geometry": {"oneOf": [{"type": "null"}, {"type": "object", "required": ["type", "coordinates"], "properties": {"type": {"const": "Point"}, "coordinates": {"type": "array", "items": {"type": "number"}, "minItems": 2, "maxItems": 2, "description": "[경도, 위도] (EPSG:4326)."}}}], "description": "장소가 아직 해석되지 않았거나 필지 경계가 없으면 null."}, "properties": {"$ref": "#/components/schemas/Listing"}}}}, "numberMatched": {"type": "integer", "description": "필터와 상자가 남긴 게시된 매물의 수."}, "numberReturned": {"type": "integer"}, "next": {"type": ["string", "null"], "format": "uuid", "description": "다음 쪽의 after. 마지막 쪽이면 null."}}}),
    );
    schemas.insert(
        "ListingPage".to_owned(),
        json!({
            "type": "object",
            "required": ["listings", "number_matched", "next"],
            "properties": {
                "listings": { "type": "array", "items": { "$ref": "#/components/schemas/Listing" } },
                "number_matched": { "type": "integer", "description": "필터가 남긴 게시된 매물의 수." },
                "next": {
                    "type": ["string", "null"],
                    "format": "uuid",
                    "description": "다음 쪽의 after. 마지막 쪽이면 null."
                }
            }
        }),
    );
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
    #[arg(long = "database-url", env = foundation_shared_kernel::settings::names::LISTING_API_DATABASE_URL, value_parser = non_blank)]
    pub database_url: String,
    /// The store pool's most connections; the task sets it from the platform's one connection budget
    /// (aws-platform.contract.json `database.connection_budget.clients.listing_api`), counted at the service's `max_tasks`.
    #[arg(long = "db-max-connections", env = "FOUNDATION_PLATFORM_LISTING_API_DB_MAX_CONNECTIONS", value_parser = clap::value_parser!(u32).range(1..))]
    pub db_max_connections: u32,
    /// Where the places are read (a `DuckDB` stage). The catalog is the service principal's
    /// (`FOUNDATION_PLATFORM_LAKEHOUSE_*`); without one the list answers `503`.
    #[arg(long = "copy-dir", env = "FOUNDATION_PLATFORM_LISTING_API_COPY_DIR", value_parser = non_blank, default_value = "/tmp/listing-copy")]
    pub copy_dir: String,
    /// The issuer of the members' sign-in tokens; with the audience and the member service, the service takes writes.
    #[arg(long = "oidc-issuer", env = "FOUNDATION_PLATFORM_LISTING_API_OIDC_ISSUER", value_parser = non_blank)]
    pub oidc_issuer: Option<String>,
    /// The audiences those tokens may name, comma-separated (contract identity.audiences: the members' project for a
    /// member's write, the staff one for a reviewer's).
    #[arg(long = "oidc-audience", env = "FOUNDATION_PLATFORM_LISTING_API_OIDC_AUDIENCE", value_parser = non_blank)]
    pub oidc_audience: Option<String>,
    /// The member service's origin (`https://member-api.…`).
    #[arg(long = "member-api-url", env = "FOUNDATION_PLATFORM_LISTING_API_MEMBER_API_URL", value_parser = non_blank)]
    pub member_api_url: Option<String>,
    /// The Access service token's client id the member service's hostname admits this service by.
    #[arg(long = "member-api-access-client-id", env = "FOUNDATION_PLATFORM_LISTING_API_MEMBER_API_ACCESS_CLIENT_ID", value_parser = non_blank)]
    pub member_api_access_client_id: Option<String>,
    /// That token's secret.
    #[arg(long = "member-api-access-client-secret", env = "FOUNDATION_PLATFORM_LISTING_API_MEMBER_API_ACCESS_CLIENT_SECRET", value_parser = non_blank)]
    pub member_api_access_client_secret: Option<String>,
    /// The data API's origin as the products read it (the API edge, `https://api.…`): its place lookup places each
    /// listing's PNUs. Without it every new place waits (`pending`).
    #[arg(long = "data-api-url", env = "FOUNDATION_PLATFORM_LISTING_API_DATA_API_URL", value_parser = non_blank)]
    pub data_api_url: Option<String>,
    /// The R2 credential vendor's function name; with the alias, the service takes photo uploads.
    #[arg(long = "photo-vendor", env = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_VENDOR", value_parser = non_blank)]
    pub photo_vendor: Option<String>,
    /// The vendor's alias of the listing API (`listing_api.photos.vend_alias` of the AWS contract).
    #[arg(long = "photo-vendor-alias", env = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_VENDOR_ALIAS", value_parser = non_blank)]
    pub photo_vendor_alias: Option<String>,
    /// The old listings' public photos moved to the private form once at the start (`dry-run` reports only); one-off.
    #[arg(long = "rehome-photos", env = "FOUNDATION_PLATFORM_LISTING_API_REHOME_PHOTOS", value_parser = ["dry-run", "apply"])]
    pub rehome_photos: Option<String>,
    /// The photo purge queue's URL (`listing_api.photo_purge` of the AWS contract); with the zone, the token and the
    /// prefixes, a photo no published listing names any longer is purged from the edge cache.
    #[arg(long = "photo-purge-queue", env = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_QUEUE", value_parser = non_blank)]
    pub photo_purge_queue: Option<String>,
    /// The Cloudflare zone id of the photo hosts.
    #[arg(long = "photo-purge-zone", env = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_ZONE", value_parser = non_blank)]
    pub photo_purge_zone: Option<String>,
    /// The Cloudflare token that may purge that zone's cache.
    #[arg(long = "photo-purge-token", env = "FOUNDATION_PLATFORM_EDGE_CACHE_WRITER_TOKEN", value_parser = non_blank)]
    pub photo_purge_token: Option<String>,
    /// A JSON array of the URL prefixes a photo's key is purged at.
    #[arg(long = "photo-purge-prefixes", env = "FOUNDATION_PLATFORM_LISTING_API_PHOTO_PURGE_PREFIXES", value_parser = non_blank)]
    pub photo_purge_prefixes: Option<String>,
}

impl ListingApiSettings {
    /// What the writes need, or `None` when the service is not set to take them.
    ///
    /// # Errors
    /// The contract declares no lifecycle, the issuer or the member service is no URL the service may call.
    pub fn writes(&self) -> anyhow::Result<Option<write::Writes>> {
        let (Some(issuer), Some(audience), Some(members)) =
            (&self.oidc_issuer, &self.oidc_audience, &self.member_api_url)
        else {
            return Ok(None);
        };
        let access = self
            .member_api_access_client_id
            .clone()
            .zip(self.member_api_access_client_secret.clone());
        Ok(Some(write::Writes {
            contract: Contract::load()?,
            lifecycle: write::Lifecycle::from_contract(&schema()?)?,
            verifier: foundation_identity_token::IdentityTokenVerifier::new(
                issuer,
                audience.as_str(),
                std::time::Duration::from_secs(2),
                std::time::Duration::from_secs(5),
            )
            .map_err(|error| anyhow!("the sign-in token issuer {issuer}: {error}"))?,
            members: write::Members::new(members, access)?,
            lookup: self
                .data_api_url
                .as_deref()
                .map(placing::Lookup::new)
                .transpose()?,
        }))
    }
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

/// Serves until a stop signal.
///
/// # Errors
/// The store does not connect, the address does not parse or bind, or the server fails.
pub async fn serve(settings: &ListingApiSettings) -> anyhow::Result<()> {
    let pool = PgPoolOptions::new()
        .max_connections(settings.db_max_connections)
        .acquire_timeout(limits::DB_CONNECTION)
        .connect(&settings.database_url)
        .await
        .context("the listing store does not connect")?;
    let address: SocketAddr = settings
        .listen
        .parse()
        .with_context(|| format!("{} is not an address to listen on", settings.listen))?;
    let places = match ListingPlaces::from_env(PathBuf::from(&settings.copy_dir)).await {
        Ok(places) => Some(Arc::new(places)),
        Err(error) => {
            tracing::warn!(
                error = format!("{error:#}"),
                "no lakehouse catalog: the list has no points"
            );
            None
        }
    };
    let listener = tokio::net::TcpListener::bind(address).await?;
    tracing::info!(%address, "the listing API listens");
    let queryables = Arc::new(filter::Queryables::from_contract(&schema()?)?);
    let writes = settings.writes()?.map(Arc::new);
    if writes.is_none() {
        tracing::warn!("no sign-in issuer or member service: every write is answered 503");
    }
    if let Some(writes) = &writes {
        placing::ask_again_in_background(pool.clone(), Arc::clone(writes));
    }
    if let Some(places) = &places {
        Arc::clone(places).keep(pool.clone()).await;
    }
    let photos = match (&settings.photo_vendor, &settings.photo_vendor_alias) {
        (Some(vendor), Some(alias)) => match photo::Photos::from_vendor(vendor, alias).await {
            Ok(mut photos) => {
                photos.purge = photo_purge(settings).await;
                let photos = Arc::new(photos);
                let (marking, store) = (Arc::clone(&photos), pool.clone());
                let rehome = settings.rehome_photos.clone();
                // At the start and every hour after: the daily standing run pauses and resumes listings outside this
                // service, so their markers follow within the hour.
                in_background(async move {
                    // Before the first marking, so the moved keys are marked in it.
                    if let Some(mode) = rehome {
                        let done = async {
                            rehome::run(&marking, &store, &Contract::load()?, mode == "apply").await
                        };
                        match done.await {
                            Ok(summary) => tracing::info!(summary = %summary, "rehome-photos"),
                            Err(error) => tracing::error!(
                                error = format!("{error:#}"),
                                "rehome-photos failed"
                            ),
                        }
                    }
                    let mut every = tokio::time::interval(std::time::Duration::from_secs(3600));
                    loop {
                        every.tick().await;
                        match photo::reconcile(&marking, &store).await {
                            Ok((put, deleted)) => {
                                tracing::info!(put, deleted, "the photo markers are the store's");
                            }
                            Err(error) => tracing::error!(
                                error = format!("{error:#}"),
                                "the photo markers were not reconciled"
                            ),
                        }
                    }
                });
                Some(photos)
            }
            Err(error) => {
                tracing::warn!(
                    error = format!("{error:#}"),
                    "no photo store: every photo upload is answered 503"
                );
                None
            }
        },
        _ => None,
    };
    axum::serve(
        listener,
        router(AppState {
            pool,
            places,
            queryables,
            writes,
            photos,
        }),
    )
    .with_graceful_shutdown(foundation_shared_kernel::stop::stopped())
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    use super::{bbox, feature_collection, Audience, Listed};

    #[test]
    fn anyone_sees_a_public_listing_a_verified_business_also_its_own_and_none_one_unsaid() {
        let at = |visibility: Value| json!({ "visibility": visibility });
        let seen = |audience: Audience| {
            [
                json!("public"),
                json!("verified_business"),
                json!("private"),
                Value::Null,
            ]
            .map(|visibility| audience.sees(&at(visibility)))
        };
        assert_eq!(seen(Audience::Anyone), [true, false, false, false]);
        assert_eq!(seen(Audience::VerifiedBusiness), [true, true, false, false]);
    }

    #[test]
    fn a_box_is_four_numbers_west_to_east_south_to_north() {
        assert_eq!(
            bbox("127.1231,36.1231,127.1239,36.1239"),
            Ok([127.1231, 36.1231, 127.1239, 36.1239])
        );
        assert!(bbox("127.1239,36.1231,127.1231,36.1239").is_err());
        assert!(bbox("127.1231,36.1231,127.1239").is_err());
        assert!(bbox("a,b,c,d").is_err());
    }

    #[test]
    fn a_page_for_the_map_is_a_feature_per_listing_at_its_point() {
        let listings = [
            Listed {
                document: json!({"listing_id": "a"}),
                point: Some([127.1235, 36.1235]),
                place: Value::Null,
            },
            Listed {
                document: json!({"listing_id": "b"}),
                point: None,
                place: Value::Null,
            },
        ];
        let collection = feature_collection(&listings, 7, &Value::Null);
        assert_eq!(collection["numberMatched"], 7);
        assert_eq!(collection["numberReturned"], 2);
        assert_eq!(collection["features"][0]["id"], "a");
        assert_eq!(
            collection["features"][0]["geometry"],
            json!({"type": "Point", "coordinates": [127.1235, 36.1235]})
        );
        assert_eq!(collection["features"][1]["geometry"], Value::Null);
        assert_eq!(collection["features"][1]["properties"]["listing_id"], "b");
    }
}
