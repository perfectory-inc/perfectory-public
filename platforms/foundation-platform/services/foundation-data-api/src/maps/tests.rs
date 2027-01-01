//! A made-up map of one tile, over HTTP.

use std::io::Cursor;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use axum::body::{to_bytes, Body};
use axum::http::{header, HeaderMap, HeaderName, Request, StatusCode};
use axum::Router;
use bytes::Bytes;
use foundation_serving_files::shape::{
    file_key, list_key, DatasetEdition, FileLine, List, Name, Pointer,
};
use pmtiles::{Compression, PmTilesWriter, TileCoord, TileType};
use serde_json::{json, Value};
use tower::ServiceExt as _;

use super::MAPS;
use crate::routes::{router, Named};
use crate::serving::shelf::{Shelf, CLOSED_KEY};
use crate::serving::{Bucket, Keeper};

const MAP: &str = "map_places";

/// Puts a map in service whose one tile is these bytes, at 1/1/0. The name of its list.
async fn publish(shelf: &Shelf, tile: &'static [u8]) -> Result<Name> {
    let mut archive = Cursor::new(Vec::new());
    let mut writer = PmTilesWriter::new(TileType::Mvt)
        .precompressed(Compression::Gzip)
        .create(&mut archive)?;
    writer.add_tile(TileCoord::new(1, 1, 0)?, tile)?;
    writer.finalize()?;
    let archive = archive.into_inner();
    let line = FileLine {
        first_key: String::new(),
        last_key: String::new(),
        name: Name::of(&archive, "run1"),
        bytes: archive.len().try_into()?,
        tail_bytes: 0,
        made_of: String::new(),
    };
    shelf.put(&file_key(MAP, &line.name), archive).await;
    let facts = serde_json::from_value(json!({ "complex": { "sources": [], "layer": {
        "feature_id_property": "complex_id",
        "tile_min_zoom": 1, "tile_max_zoom": 2, "render_min_zoom": 1, "render_max_zoom": 3,
        "feature_filter_properties": {},
    } } }))?;
    let list = serde_json::to_vec(&List::new(vec![line], facts)?)?;
    let name = Name::of(&list, "run1");
    shelf.put(&list_key(MAP, &name), list).await;
    let list = DatasetEdition { list: name.clone() };
    let change = |pointer: &mut Pointer| {
        pointer.edition.datasets.insert(MAP.to_owned(), list);
    };
    shelf.point(change).await?;
    Ok(name)
}

/// A bucket with an edition of no map, and the client of the service on it.
async fn open() -> Result<(Arc<Shelf>, Bucket)> {
    let (shelf, bucket) = Shelf::open().await?;
    shelf.close(&json!({})).await;
    shelf.publish("first", Vec::new()).await?;
    Ok((shelf, bucket))
}

/// A service just started.
async fn start(bucket: &Bucket) -> (Keeper, Router) {
    let (keeper, serving) = Keeper::new(bucket.clone(), CLOSED_KEY.to_owned());
    keeper.look().await;
    let named = Named {
        served: HeaderName::from_static("foundation-parcel-edition"),
        coming: HeaderName::from_static("foundation-coming-edition"),
    };
    (keeper, router(serving, Router::new(), named))
}

async fn get(app: &Router, path: &str) -> Result<(StatusCode, HeaderMap, Bytes)> {
    let request = Request::get(path).body(Body::empty())?;
    let (parts, body) = app.clone().oneshot(request).await?.into_parts();
    Ok((parts.status, parts.headers, to_bytes(body, 1 << 20).await?))
}

/// Where `/v1/maps` says the map's tiles are.
async fn tiles(app: &Router) -> Result<String> {
    let (status, _, body) = get(app, "/v1/maps").await?;
    assert_eq!(status, StatusCode::OK);
    let answer: Value = serde_json::from_slice(&body)?;
    let tiles = answer["maps"][MAP]["tiles"].as_str();
    Ok(tiles.context("no tiles")?.to_owned())
}

fn at(tiles: &str, tile: &str) -> String {
    tiles.replace("{z}/{x}/{y}", tile)
}

#[test]
fn every_map_that_is_drawn_is_answered() -> Result<()> {
    let contract = std::fs::read_to_string("../../config/tile-bake-containers.contract.json")?;
    let contract: Value = serde_json::from_str(&contract)?;
    let drawn = contract["maps"].as_object().context("no maps")?;
    let mut drawn: Vec<_> = drawn.keys().map(String::as_str).collect();
    drawn.sort_unstable();
    assert_eq!(drawn, MAPS);
    Ok(())
}

#[tokio::test]
async fn a_tile_is_answered_as_it_is_stored_and_kept_for_ever() -> Result<()> {
    let (shelf, bucket) = open().await?;
    let (keeper, app) = start(&bucket).await;
    let (status, _, body) = get(&app, "/v1/maps").await?;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, r#"{"maps":{}}"#, "none is drawn yet");

    let name = publish(&shelf, b"one").await?;
    keeper.look().await;
    let (_, headers, body) = get(&app, "/v1/maps").await?;
    assert_eq!(headers[header::CACHE_CONTROL], "private, no-cache");
    let answer: Value = serde_json::from_slice(&body)?;
    assert_eq!(
        answer["maps"][MAP]["tiles"],
        format!("/v1/maps/{MAP}/{name}/{{z}}/{{x}}/{{y}}")
    );
    let layer = &answer["maps"][MAP]["layers"]["complex"];
    assert_eq!(layer["feature_id_property"], "complex_id");
    assert_eq!(layer["render_max_zoom"], 3);

    let tiles = tiles(&app).await?;
    let (status, headers, body) = get(&app, &at(&tiles, "1/1/0")).await?;
    assert_eq!((status, &body[..]), (StatusCode::OK, &b"one"[..]));
    assert_eq!(headers[header::CONTENT_TYPE], "application/x-protobuf");
    assert_eq!(headers[header::CONTENT_ENCODING], "gzip");
    let for_ever = "public, max-age=31536000, immutable";
    assert_eq!(headers[header::CACHE_CONTROL], for_ever);

    let (status, headers, body) = get(&app, &at(&tiles, "1/0/0")).await?;
    assert_eq!((status, body.len()), (StatusCode::NO_CONTENT, 0));
    assert_eq!(headers[header::CACHE_CONTROL], for_ever);
    let (status, ..) = get(&app, &at(&tiles, "1/2/0")).await?;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    Ok(())
}

#[tokio::test]
async fn an_address_goes_on_after_the_map_changed_until_its_list_is_cleared_away() -> Result<()> {
    let (shelf, bucket) = open().await?;
    let (keeper, app) = start(&bucket).await;
    let first = publish(&shelf, b"one").await?;
    keeper.look().await;
    let before = tiles(&app).await?;
    publish(&shelf, b"two").await?;
    keeper.look().await;
    let after = tiles(&app).await?;
    assert_ne!(before, after);
    let (_, _, body) = get(&app, &at(&before, "1/1/0")).await?;
    assert_eq!(&body[..], b"one");

    shelf.take(&list_key(MAP, &first)).await;
    let (_keeper, cleared) = start(&bucket).await;
    for gone in [
        at(&before, "1/1/0"),
        format!("/v1/maps/{MAP}/none/1/1/0"),
        after.replace(MAP, "map_none"),
    ] {
        let (status, headers, _) = get(&cleared, &at(&gone, "1/1/0")).await?;
        assert_eq!(status, StatusCode::NOT_FOUND, "{gone}");
        assert_eq!(headers[header::CACHE_CONTROL], "no-store", "{gone}");
    }

    // The one in service is there: that it cannot be read now is another answer.
    shelf.refusing.store(true, Ordering::Relaxed);
    let (status, headers, _) = get(&app, &at(&after, "1/1/0")).await?;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(headers[header::CACHE_CONTROL], "no-store");
    Ok(())
}
