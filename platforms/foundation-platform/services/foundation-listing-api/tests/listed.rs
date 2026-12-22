//! The list, the count and the map's tiles on the migrated store: what each caller sees, what a filter keeps, where a
//! tile puts it, and that ten thousand listings are answered in the store within 100 ms.

use std::io::Write as _;

use foundation_disposable_database::{run_in_disposable_database, TestResult};
use foundation_listing_api::{
    filter::{Filter, Queryables},
    page, schema, tile, Audience,
};
use prost::Message as _;
use serde_json::{json, Value};
use sqlx::PgPool;
use uuid::Uuid;

static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

#[derive(Clone, PartialEq, prost::Message)]
struct Tile {
    #[prost(message, repeated, tag = "3")]
    layers: Vec<Layer>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Layer {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(message, repeated, tag = "2")]
    features: Vec<Feature>,
    #[prost(string, repeated, tag = "3")]
    keys: Vec<String>,
    #[prost(message, repeated, tag = "4")]
    values: Vec<Held>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Feature {
    #[prost(uint32, repeated, tag = "2")]
    tags: Vec<u32>,
}

#[derive(Clone, PartialEq, prost::Message)]
struct Held {
    #[prost(string, optional, tag = "1")]
    text: Option<String>,
    #[prost(int64, optional, tag = "4")]
    int: Option<i64>,
    #[prost(uint64, optional, tag = "5")]
    uint: Option<u64>,
    #[prost(sint64, optional, tag = "6")]
    sint: Option<i64>,
}

/// The features of a tile's one layer, each its properties.
fn features(bytes: &[u8]) -> TestResult<Vec<Value>> {
    let tile = Tile::decode(bytes)?;
    let Some(layer) = tile.layers.first() else {
        return Ok(Vec::new());
    };
    assert_eq!((tile.layers.len(), layer.name.as_str()), (1, "listings"));
    layer
        .features
        .iter()
        .map(|feature| {
            feature
                .tags
                .chunks(2)
                .map(|pair| {
                    let [key, value] = pair else {
                        return Err("a tag without its value".into());
                    };
                    let key = layer.keys.get(*key as usize).ok_or("no such key")?;
                    let held = layer.values.get(*value as usize).ok_or("no such value")?;
                    let number = held
                        .int
                        .or(held.sint)
                        .or_else(|| held.uint.and_then(|uint| uint.try_into().ok()));
                    let value = held
                        .text
                        .as_ref()
                        .map_or_else(|| json!(number), |text| json!(text));
                    Ok((key.clone(), value))
                })
                .collect::<TestResult<serde_json::Map<_, _>>>()
                .map(Value::Object)
        })
        .collect()
}

/// How many listings a tile's features stand for.
fn counted(features: &[Value]) -> i64 {
    features
        .iter()
        .filter_map(|feature| feature["count"].as_i64())
        .sum()
}

/// The `n`th test parcel, of a district no real one has.
fn pnu(n: u32) -> String {
    format!("99999101001{n:08}")
}

/// A listing's version `version` in `status`, on the parcel `on`, with `fields`.
async fn written(
    pool: &PgPool,
    id: Uuid,
    version: i32,
    status: &str,
    on: &str,
    fields: Value,
) -> TestResult<()> {
    sqlx::query(
        "INSERT INTO listing.listing_version (listing_id, version, status, updated_at, primary_pnu, contract, attributes) \
         VALUES ($1, $2, $3, now(), $4, 'test', $5)",
    )
    .bind(id)
    .bind(version)
    .bind(status)
    .bind(on)
    .bind(fields)
    .execute(pool)
    .await?;
    Ok(())
}

/// What the lane writes of a parcel it found.
async fn located(pool: &PgPool, on: &str, at: [f64; 2], attributes: Value) -> TestResult<()> {
    let written = sqlx::query(
        "UPDATE listing.listing_place SET current_pnu = primary_pnu, place_id = 'p' || primary_pnu, \
         point = public.ST_SetSRID(public.ST_MakePoint($2, $3), 4326), attributes = $4, updated_at = now() \
         WHERE primary_pnu = $1",
    )
    .bind(on)
    .bind(at[0])
    .bind(at[1])
    .bind(attributes)
    .execute(pool)
    .await?;
    assert_eq!(written.rows_affected(), 1, "a listing's parcel has its row");
    Ok(())
}

/// The ids `audience` is listed that `filter` keeps in `bbox`, and how many it is told there are.
async fn ids(
    pool: &PgPool,
    audience: Audience,
    filter: Option<&Filter>,
    bbox: Option<[f64; 4]>,
) -> TestResult<(Vec<String>, u64)> {
    let page = page(pool, audience, None, 100, filter, bbox).await?;
    let ids = page
        .listings
        .iter()
        .filter_map(|listed| listed.document["listing_id"].as_str().map(str::to_owned))
        .collect();
    Ok((ids, page.number_matched))
}

#[allow(clippy::too_many_lines)] // one store, read by each caller and each filter
#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn a_caller_is_listed_counted_and_drawn_only_what_they_see_however_they_narrow_it(
) -> TestResult<()> {
    run_in_disposable_database("listing_listed", |pool| async move {
        MIGRATOR.run(&pool).await?;
        let queryables = Queryables::from_contract(&schema()?)?;
        let asked = |filter: Value| Filter::parse(None, &filter.to_string(), &queryables);
        let is = |name: &str, value: Value| json!({"op": "=", "args": [{"property": name}, value]});
        let sale = |visibility: &str, price: i64| {
            json!({"visibility": visibility, "deal_type": "sale", "sale_price_krw": price, "category": null,
                   "description": {"type": "doc"}, "photos": ["a"]})
        };
        // Oldest id first: open, shut (the same parcel as open), quiet, unsaid, private, lost.
        let [open, shut, quiet, unsaid, private, lost] = std::array::from_fn(|_| Uuid::now_v7());
        written(&pool, open, 1, "published", &pnu(1), sale("public", 100)).await?;
        written(&pool, shut, 1, "published", &pnu(1), sale("public", 200)).await?;
        written(&pool, quiet, 1, "published", &pnu(2), sale("verified_business", 300)).await?;
        written(&pool, unsaid, 1, "published", &pnu(3), json!({"deal_type": "sale"})).await?;
        written(&pool, private, 1, "published", &pnu(4), sale("private", 400)).await?;
        written(&pool, lost, 1, "published", &pnu(5), sale("public", 500)).await?;
        located(&pool, &pnu(1), [37.0, 36.0], json!({"pnu": pnu(1), "jimok": "08", "area": 1200.5})).await?;
        for (n, at) in [(2, [37.001, 36.001]), (3, [37.002, 36.002]), (4, [37.003, 36.003])] {
            located(&pool, &pnu(n), at, json!({"pnu": pnu(n), "jimok": "01"})).await?;
        }
        // The draft of a shown one hides nothing; what is paused or closed is shown to nobody.
        written(&pool, open, 2, "draft", &pnu(1), sale("private", 1)).await?;
        written(&pool, shut, 2, "closed", &pnu(1), sale("public", 200)).await?;

        let (anyone, business) = (Audience::Anyone, Audience::VerifiedBusiness);
        let named = |shown: &[Uuid]| (shown.iter().map(Uuid::to_string).collect::<Vec<_>>(), shown.len() as u64);
        assert_eq!(ids(&pool, anyone, None, None).await?, named(&[lost, open]));
        assert_eq!(ids(&pool, business, None, None).await?, named(&[lost, quiet, open]));
        let around = Some([36.9, 35.9, 37.1, 36.1]);
        assert_eq!(ids(&pool, anyone, None, around).await?, named(&[open]));
        assert_eq!(ids(&pool, business, None, around).await?, named(&[quiet, open]));
        // A box's own edge is in it.
        assert_eq!(ids(&pool, anyone, None, Some([37.0, 36.0, 37.0, 36.0])).await?, named(&[open]));

        // No filter that fits only a listing its caller does not see finds it.
        let exact = asked(is("primary_pnu", json!(pnu(2))))?;
        assert_eq!(ids(&pool, anyone, Some(&exact), None).await?, named(&[]));
        assert_eq!(ids(&pool, business, Some(&exact), None).await?, named(&[quiet]));
        let kept = |filter: Value| {
            let (pool, filter) = (&pool, asked(filter));
            async move { ids(pool, business, Some(&filter?), None).await }
        };
        let dear = json!({"op": ">=", "args": [{"property": "sale_price_krw"}, 300]});
        assert_eq!(kept(dear.clone()).await?, named(&[lost, quiet]));
        let not = |filter: &Value| json!({"op": "not", "args": [filter]});
        assert_eq!(kept(not(&dear)).await?, named(&[open]));
        assert_eq!(kept(is("deal_type", json!("lease"))).await?, named(&[]));
        // A value it lacks or holds null is unknown, and so is one of another kind: neither it nor its negation keeps it.
        let rent = json!({"op": "<", "args": [{"property": "monthly_rent_krw"}, 1]});
        let worded = is("sale_price_krw", json!("300"));
        for unknown in [&rent, &worded] {
            assert_eq!(kept(unknown.clone()).await?, named(&[]));
            assert_eq!(kept(not(unknown)).await?, named(&[]));
            assert_eq!(
                kept(json!({"op": "or", "args": [unknown, dear]})).await?,
                named(&[lost, quiet])
            );
        }
        let nothing = json!({"op": "isNull", "args": [{"property": "category"}]});
        assert_eq!(kept(nothing).await?, named(&[lost, quiet, open]));
        // A place attribute is its parcel's; a parcel still looked for has none.
        let factory = json!({"op": "in", "args": [{"property": "jimok"}, ["08", "09"]]});
        let wide = json!({"op": ">=", "args": [{"property": "area_m2"}, 1000]});
        assert_eq!(kept(json!({"op": "and", "args": [factory, wide]})).await?, named(&[open]));
        assert_eq!(kept(not(&factory)).await?, named(&[quiet]));
        let here = |digits: &str| json!({"op": "like", "args": [{"property": "admin_code"}, format!("{digits}%")]});
        assert_eq!(kept(here("99999")).await?, named(&[quiet, open]));
        assert_eq!(kept(here("11")).await?, named(&[]));

        // The whole country in one tile, and each parcel by itself: the same listings, never one the caller is not listed.
        let all = features(&tile(&pool, business, None, (0, 0, 0)).await?)?;
        assert_eq!((all.len(), counted(&all)), (1, 2));
        assert_eq!((all[0].get("listing_id"), all[0].get("pnu")), (None, None));
        let public = features(&tile(&pool, anyone, None, (0, 0, 0)).await?)?;
        assert_eq!(public, [json!({"count": 1, "listing_id": open.to_string(), "pnu": pnu(1)})]);
        // z17 at 37.0E 36.0N, and its neighbour to the west, whose edge it is not on.
        let near = (17_u8, 79_007_u32, 51_470_u32);
        let drawn = features(&tile(&pool, anyone, None, near).await?)?;
        assert_eq!(drawn, public);
        assert!(tile(&pool, anyone, Some(&exact), near).await?.is_empty());
        assert!(tile(&pool, anyone, None, (17, near.1 - 1, near.2)).await?.is_empty());
        // Several on one parcel are one point that names the parcel and no listing.
        written(&pool, shut, 3, "published", &pnu(1), sale("public", 200)).await?;
        let drawn = features(&tile(&pool, anyone, None, near).await?)?;
        assert_eq!(drawn, [json!({"count": 2, "pnu": pnu(1)})]);
        Ok(())
    })
    .await
}

/// Ten thousand listings over the country, a tenth of them for verified businesses.
const MANY: &str = "INSERT INTO listing.listing_version \
    (listing_id, version, status, updated_at, primary_pnu, contract, attributes) \
    SELECT gen_random_uuid(), 1, 'published', now(), '99999101001' || lpad(n::text, 8, '0'), 'test', \
           jsonb_build_object('visibility', CASE WHEN n % 10 = 0 THEN 'verified_business' ELSE 'public' END, \
               'deal_type', CASE WHEN n % 3 = 0 THEN 'lease' ELSE 'sale' END, 'sale_price_krw', n * 100000, \
               'title', repeat('가', 40), 'photos', to_jsonb(array_fill('p'::text, ARRAY[20])), \
               'description', jsonb_build_object('text', repeat('설명 ', 400))) \
      FROM generate_series(1, 10000) AS n";
const THEIR_PLACES: &str = "UPDATE listing.listing_place SET current_pnu = primary_pnu, place_id = 'p', updated_at = now(), \
    point = public.ST_SetSRID(public.ST_MakePoint(36.5 + n % 100 * 0.025, 34.5 + n / 100 * 0.03), 4326), \
    attributes = jsonb_build_object('pnu', primary_pnu, 'jimok', '08', 'area', n) \
    FROM (SELECT primary_pnu AS of, right(primary_pnu, 8)::integer AS n FROM listing.listing_place) AS numbered \
    WHERE of = primary_pnu";

#[tokio::test]
#[ignore = "live:postgres: requires PostgreSQL 17 with permission to create disposable databases"]
async fn ten_thousand_listings_are_listed_and_drawn_within_100_ms() -> TestResult<()> {
    run_in_disposable_database("listing_listed_many", |pool| async move {
        MIGRATOR.run(&pool).await?;
        for statement in [
            MANY,
            THEIR_PLACES,
            "ANALYZE listing.shown_listing",
            "ANALYZE listing.listing_place",
        ] {
            sqlx::query(statement).execute(&pool).await?;
        }
        let queryables = Queryables::from_contract(&schema()?)?;
        let filter = Filter::parse(
            None,
            r#"{"op":"and","args":[{"op":"=","args":[{"property":"deal_type"},"sale"]},{"op":"<=","args":[{"property":"sale_price_krw"},900000000]},{"op":"in","args":[{"property":"jimok"},["08","09"]]}]}"#,
            &queryables,
        )?;
        let (anyone, business) = (Audience::Anyone, Audience::VerifiedBusiness);
        let whole = features(&tile(&pool, business, None, (0, 0, 0)).await?)?;
        assert_eq!(counted(&whole), 10_000, "a tile leaves none out");
        // The tiles of one zoom hold each listing once.
        let mut apart = 0;
        for x in 153..=156 {
            for y in 98..=102 {
                apart += counted(&features(&tile(&pool, anyone, None, (8, x, y)).await?)?);
            }
        }
        assert_eq!(apart, 9_000, "the counts of a view add up");

        let mut slow = Vec::new();
        for asked in 0..7_u8 {
            let mut took = Vec::new();
            for _ in 0..5 {
                let start = std::time::Instant::now();
                match asked {
                    0 => drop(page(&pool, anyone, None, 100, None, None).await?),
                    1 => drop(page(&pool, anyone, None, 100, Some(&filter), None).await?),
                    2 => drop(page(&pool, anyone, None, 100, None, Some([37.0, 36.0, 37.5, 36.5])).await?),
                    3 => drop(tile(&pool, anyone, None, (0, 0, 0)).await?),
                    4 => drop(tile(&pool, anyone, Some(&filter), (6, 38, 25)).await?),
                    5 => drop(tile(&pool, business, None, (10, 617, 401)).await?),
                    _ => drop(tile(&pool, anyone, Some(&filter), (14, 9_875, 6_433)).await?),
                }
                took.push(start.elapsed());
            }
            took.sort_unstable();
            writeln!(std::io::stdout(), "read {asked}: median {:?}, slowest {:?}", took[2], took[4])?;
            if took[2] > std::time::Duration::from_millis(100) {
                slow.push(asked);
            }
        }
        assert!(slow.is_empty(), "slower than 100 ms: {slow:?}");
        Ok(())
    })
    .await
}
