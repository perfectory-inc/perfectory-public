//! The listings a caller sees, as the list, the count and the map's tiles read them.
//!
//! Who sees which listing is `listing.listed` in the store, the one statement of that rule: every read here names it,
//! so a listing its caller does not see is in no page, no count and no tile, however the filter or the box is narrowed.
//! A listing's point and place attributes are its parcel's row (`listing.listing_place`), which the lane
//! `listing_place_load` keeps; no read here waits for the lakehouse.

use std::collections::BTreeSet;

use serde_json::Value;
use sqlx::{PgPool, Postgres, QueryBuilder, Row as _};
use uuid::Uuid;

use crate::filter::Filter;

/// Who reads. What each one sees is the store's rule (`listing.listed`).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Audience {
    /// Anyone, signed in or not.
    Anyone,
    /// A member who represents a tax-office-verified business now and holds no place in a broker's office.
    VerifiedBusiness,
}

impl Audience {
    /// Its name in the store's rule.
    const fn name(self) -> &'static str {
        match self {
            Self::Anyone => "anyone",
            Self::VerifiedBusiness => "verified_business",
        }
    }
}

/// A listing and where it is.
pub struct Listed {
    /// Its version's whole document.
    pub document: Value,
    /// Its parcel's point, `[longitude, latitude]` (EPSG:4326): `None` while it is looked for, or when the parcel has
    /// none.
    pub point: Option<[f64; 2]>,
}

/// One page of the listings, newest id first.
pub struct Page {
    /// The listings.
    pub listings: Vec<Listed>,
    /// How many listings the filter and the box keep.
    pub number_matched: u64,
}

/// A question of the listings `audience` sees: ` FROM listing.listed(…) AS l WHERE …`, kept by `filter` and in `bbox`
/// (west, south, east, north; edges included).
fn asked(
    query: &mut QueryBuilder<'_, Postgres>,
    audience: Audience,
    filter: Option<&Filter>,
    bbox: Option<[f64; 4]>,
) {
    query
        .push(" FROM listing.listed(")
        .push_bind(audience.name())
        .push(") AS l WHERE TRUE");
    if let Some([west, south, east, north]) = bbox {
        // The index's box is rounded outwards; the comparison after it is the box asked.
        query.push(" AND l.point OPERATOR(public.&&) public.ST_MakeEnvelope(");
        let mut corners = query.separated(", ");
        for corner in [west, south, east, north] {
            corners.push_bind(corner);
        }
        query.push(", 4326) AND public.ST_X(l.point) BETWEEN ");
        query.push_bind(west).push(" AND ").push_bind(east);
        query.push(" AND public.ST_Y(l.point) BETWEEN ");
        query.push_bind(south).push(" AND ").push_bind(north);
    }
    if let Some(filter) = filter {
        query.push(" AND ");
        filter.condition(query);
    }
}

/// One page of the listings `audience` sees that `filter` keeps and whose point is in `bbox`.
///
/// Newest id first, after `after` (an id), at most `limit` of them, with how many there are in all.
///
/// # Errors
/// The store cannot be read.
pub async fn page(
    pool: &PgPool,
    audience: Audience,
    after: Option<Uuid>,
    limit: u32,
    filter: Option<&Filter>,
    bbox: Option<[f64; 4]>,
) -> anyhow::Result<Page> {
    let mut query =
        QueryBuilder::new("WITH kept AS MATERIALIZED (SELECT l.listing_id, l.version, l.point");
    asked(&mut query, audience, filter, bbox);
    query
        .push("), one_page AS (SELECT * FROM kept WHERE listing_id < coalesce(")
        .push_bind(after)
        .push("::uuid, 'ffffffff-ffff-ffff-ffff-ffffffffffff') ORDER BY listing_id DESC LIMIT ")
        .push_bind(i64::from(limit))
        .push(concat!(
            ") SELECT counted.matched, listing.document, listing.lon, listing.lat \
             FROM (SELECT count(*) AS matched FROM kept) AS counted LEFT JOIN \
             (SELECT ",
            shaped!(),
            " AS document, listing_id, public.ST_X(point) AS lon, public.ST_Y(point) AS lat \
               FROM one_page JOIN listing.listing_version USING (listing_id, version)) AS listing ON true \
             ORDER BY listing.listing_id DESC"
        ));
    let rows = query.build().fetch_all(pool).await?;
    let mut page = Page {
        listings: Vec::with_capacity(rows.len()),
        number_matched: 0,
    };
    for row in rows {
        page.number_matched = u64::try_from(row.try_get::<i64, _>("matched")?)?;
        // The count's own row when the page is empty.
        let Some(document) = row.try_get("document")? else {
            continue;
        };
        let (lon, lat): (Option<f64>, Option<f64>) = (row.try_get("lon")?, row.try_get("lat")?);
        page.listings.push(Listed {
            document,
            point: lon.zip(lat).map(Into::into),
        });
    }
    Ok(page)
}

/// Whether `audience` sees `listing_id`.
///
/// # Errors
/// The store cannot be read.
pub async fn sees(pool: &PgPool, audience: Audience, listing_id: Uuid) -> anyhow::Result<bool> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM listing.listed($1) AS l WHERE l.listing_id = $2)",
    )
    .bind(audience.name())
    .bind(listing_id)
    .fetch_one(pool)
    .await?)
}

/// The published version of `listing_id` in the contract's shape, whoever may see it, or `None`: no such listing, or
/// its newest published, paused or closed version is not a published one.
///
/// # Errors
/// The store cannot be read.
pub async fn published(pool: &PgPool, listing_id: Uuid) -> anyhow::Result<Option<Value>> {
    let query = concat!(
        "SELECT ",
        shaped!(),
        " FROM listing.listing_version WHERE (listing_id, version) = \
          (SELECT s.listing_id, s.version FROM listing.shown_listing AS s WHERE s.listing_id = $1)"
    );
    Ok(sqlx::query_scalar(query)
        .bind(listing_id)
        .fetch_optional(pool)
        .await?)
}

/// Where the parcel `primary_pnu` is, for who reviews a listing on it: `status` `found` with its `point`, `looking`
/// while the lane has not looked yet, else why there is none (`no_parcel`, `no_marker`).
///
/// # Errors
/// The store cannot be read.
pub async fn location(pool: &PgPool, primary_pnu: &str) -> anyhow::Result<Option<Value>> {
    Ok(sqlx::query_scalar(
        "SELECT jsonb_build_object( \
             'status', CASE WHEN updated_at IS NULL THEN 'looking' ELSE coalesce(missing_reason, 'found') END, \
             'point', CASE WHEN point IS NOT NULL \
                 THEN jsonb_build_array(public.ST_X(point), public.ST_Y(point)) END) \
         FROM listing.listing_place WHERE primary_pnu = $1",
    )
    .bind(primary_pnu)
    .fetch_optional(pool)
    .await?)
}

/// The photos among `keys` (all when `None`) that a listing `audience` sees names.
///
/// # Errors
/// The store cannot be read.
pub async fn photos(
    pool: &PgPool,
    audience: Audience,
    keys: Option<&[String]>,
) -> anyhow::Result<BTreeSet<String>> {
    Ok(sqlx::query_scalar::<_, String>(
        "SELECT DISTINCT photo FROM listing.listed($1) AS l JOIN listing.listing_version AS v USING (listing_id, version), \
         jsonb_array_elements_text(coalesce(v.attributes -> 'photos', '[]')) AS photo \
         WHERE $2::text[] IS NULL OR photo = ANY($2)",
    )
    .bind(audience.name())
    .bind(keys)
    .fetch_all(pool)
    .await?
    .into_iter()
    .collect())
}

/// The photos among `keys` (all when `None`) of the member flow probe's published listings, which no audience sees.
///
/// # Errors
/// The store cannot be read.
pub async fn probe_photos(pool: &PgPool, keys: Option<&[String]>) -> anyhow::Result<Vec<String>> {
    Ok(sqlx::query_scalar(
        "SELECT DISTINCT photo FROM listing.shown_listing AS s \
         JOIN listing.listing_version AS v USING (listing_id, version), \
         jsonb_array_elements_text(coalesce(v.attributes -> 'photos', '[]')) AS photo \
         WHERE s.visibility = 'probe' AND ($1::text[] IS NULL OR photo = ANY($1))",
    )
    .bind(keys)
    .fetch_all(pool)
    .await?)
}

/// The deepest zoom a tile is asked at.
pub const MAX_ZOOM: u8 = 22;

/// The zoom from which a tile holds each parcel by itself; before it, the listings of one cell are one feature.
const PARCELS_FROM_ZOOM: u8 = 14;

/// A tile's side in its own units, and a cell's: eight cells across, about 64 pixels each.
const EXTENT: i32 = 4096;
const CELL: i32 = EXTENT / 8;

/// The tile `z`/`x`/`y` (Web Mercator) of the listings `audience` sees that `filter` keeps, as a Mapbox vector tile.
///
/// Its layer `listings` holds a point per cell, or per parcel from [`PARCELS_FROM_ZOOM`]: `count`, its `listing_id`
/// when it is one listing, and its `pnu` when all are on one parcel. A listing is in exactly one tile of a zoom, so
/// the counts of a view add up. The bytes are empty for a tile with no listing.
///
/// # Errors
/// The store cannot be read.
pub async fn tile(
    pool: &PgPool,
    audience: Audience,
    filter: Option<&Filter>,
    (z, x, y): (u8, u32, u32),
) -> anyhow::Result<Vec<u8>> {
    let mut query = QueryBuilder::new("WITH tile AS (SELECT public.ST_TileEnvelope(");
    query
        .push_bind(i32::from(z))
        .push(", ")
        .push_bind(i32::try_from(x)?)
        .push(", ")
        .push_bind(i32::try_from(y)?)
        .push(
            ") AS box), kept AS (SELECT l.listing_id, l.fields ->> 'primary_pnu' AS pnu, \
             public.ST_X(l.point) AS lon, public.ST_Y(l.point) AS lat",
        );
    asked(&mut query, audience, filter, None);
    let by = if z < PARCELS_FROM_ZOOM {
        format!("floor(across / {CELL}), floor(down / {CELL})")
    } else {
        "pnu".to_owned()
    };
    // Web Mercator written out, so a wide tile asks PROJ for no listing.
    let tiles = 1_u64 << z;
    query.push(format!(
        " AND l.point OPERATOR(public.&&) (SELECT public.ST_Transform(box, 4326) FROM tile)), \
         placed AS (SELECT listing_id, pnu, \
             ((lon + 180) / 360 * {tiles} - {x}) * {EXTENT} AS across, \
             ((1 - ln(tan(pi() / 4 + radians(lat) / 2)) / pi()) / 2 * {tiles} - {y}) * {EXTENT} AS down \
             FROM kept), \
         feature AS (SELECT public.ST_MakePoint(round(avg(across)), round(avg(down))) AS geom, count(*)::integer AS count, \
             CASE WHEN count(*) = 1 THEN min(listing_id::text) END AS listing_id, \
             CASE WHEN min(pnu) = max(pnu) THEN min(pnu) END AS pnu \
             FROM placed WHERE across >= 0 AND across < {EXTENT} AND down >= 0 AND down < {EXTENT} GROUP BY {by}) \
         SELECT coalesce(public.ST_AsMVT(feature, 'listings', {EXTENT}, 'geom'), '') FROM feature"
    ));
    Ok(query.build_query_scalar().fetch_one(pool).await?)
}
