//! `GET /v1/maps` and `/v1/maps/{map}/{list}/{z}/{x}/{y}`: the maps in service, and their vector tiles, read from the
//! serving files.

use std::collections::BTreeMap;

use axum::{
    extract::{Path, State},
    http::{header, HeaderValue, StatusCode},
    response::{IntoResponse, Response},
    Extension,
};
use foundation_serving_files::{
    shape::{Layer, Name},
    tiles::TileCoord,
};
use serde::Serialize;
use utoipa::ToSchema;

use crate::{
    refusal::Refusal,
    routes::{told, Named},
    serving::Serving,
};

#[cfg(test)]
mod tests;

/// The maps, by their datasets' names. An edition may be without one: the others are answered from it all the same.
const MAPS: [&str; 3] = ["map_parcels", "map_places", "map_zoning"];

/// A tile's address names what it is made of, so it never changes.
const FOR_EVER: HeaderValue = HeaderValue::from_static("public, max-age=31536000, immutable");

/// The maps in service.
#[derive(Debug, Serialize, ToSchema)]
pub struct ServedMaps {
    /// By their names. One that was not drawn yet is not among them.
    maps: BTreeMap<&'static str, ServedMap>,
}

/// One map.
#[derive(Debug, Serialize, ToSchema)]
pub struct ServedMap {
    /// The path of its tiles on this host, with `{z}`, `{x}` and `{y}` for the tile's. A newer map has another.
    #[schema(example = "/v1/maps/map_places/<list>/{z}/{x}/{y}")]
    tiles: String,
    /// Its layers, by the name each has in the tiles.
    layers: BTreeMap<String, MapLayer>,
}

/// One layer of a map.
#[derive(Debug, Serialize, ToSchema)]
pub struct MapLayer {
    /// The property that says which thing a shape is.
    feature_id_property: String,
    /// The first zoom it has tiles of.
    tile_min_zoom: u8,
    /// The last one. Deeper, these are drawn larger.
    tile_max_zoom: u8,
    /// The first zoom it is drawn at.
    render_min_zoom: u8,
    /// The last one.
    render_max_zoom: u8,
    /// The properties it may be filtered by, with the type of each.
    feature_filter_properties: BTreeMap<String, String>,
}

impl From<Layer> for MapLayer {
    fn from(layer: Layer) -> Self {
        Self {
            feature_id_property: layer.feature_id_property,
            tile_min_zoom: layer.tile_min_zoom,
            tile_max_zoom: layer.tile_max_zoom,
            render_min_zoom: layer.render_min_zoom,
            render_max_zoom: layer.render_max_zoom,
            feature_filter_properties: layer.feature_filter_properties,
        }
    }
}

/// The maps in service: where each one's tiles are, and what is drawn of them.
///
/// # Errors
/// No edition was read yet, or a map's list cannot be read now (503).
#[utoipa::path(
    get,
    path = "/v1/maps",
    security(()),
    responses(
        (status = 200, description = "The maps in service", body = ServedMaps),
        (status = 503, description = "The files cannot be read now")
    )
)]
pub async fn maps(
    State(serving): State<Serving>,
    Extension(named): Extension<Named>,
) -> Result<Response, Refusal> {
    let reading = serving.reading().ok_or_else(Refusal::opening)?;
    let mut maps = BTreeMap::new();
    for map in MAPS {
        let Some(name) = reading.list_named(map) else {
            continue;
        };
        let list = serving.maps().list(map, name).await;
        let list = list.map_err(|error| Refusal::unread(&error))?;
        let layers = list.facts().iter().filter_map(|(layer, fact)| {
            let drawn = fact.layer.clone()?;
            Some((layer.clone(), drawn.into()))
        });
        let served = ServedMap {
            tiles: format!("/v1/maps/{map}/{name}/{{z}}/{{x}}/{{y}}"),
            layers: layers.collect(),
        };
        maps.insert(map, served);
    }
    Ok(told(&reading, named, ServedMaps { maps }))
}

/// One vector tile of a map (Mapbox Vector Tile 2.1, gzip).
///
/// # Errors
/// There is no such tile (400), the map has no such list any more (404), or it cannot be read now (503).
#[utoipa::path(
    get,
    path = "/v1/maps/{map}/{list}/{z}/{x}/{y}",
    security(()),
    params(
        ("map" = String, Path, description = "The map's name, as `/v1/maps` has it"),
        ("list" = String, Path, description = "What the map was made of, as the path in `/v1/maps` has it"),
        ("z" = u8, Path, description = "The tile's zoom"),
        ("x" = u32, Path, description = "Its column"),
        ("y" = u32, Path, description = "Its row")
    ),
    responses(
        (status = 200, description = "The tile", body = [u8], content_type = "application/x-protobuf"),
        (status = 204, description = "Nothing is drawn there"),
        (status = 400, description = "There is no such tile"),
        (status = 404, description = "The map has another list now: ask `/v1/maps` again"),
        (status = 503, description = "It cannot be read now")
    )
)]
pub async fn tile(
    State(serving): State<Serving>,
    Path((map, list, z, x, y)): Path<(String, String, u8, u32, u32)>,
) -> Result<Response, Refusal> {
    let gone = || {
        let told = "the map has no such list: ask /v1/maps again".to_owned();
        Refusal(StatusCode::NOT_FOUND, told)
    };
    let tile = TileCoord::new(z, x, y)
        .map_err(|_| Refusal(StatusCode::BAD_REQUEST, "no such tile".to_owned()))?;
    let map = MAPS
        .into_iter()
        .find(|name| *name == map)
        .ok_or_else(gone)?;
    let list: Name = list.parse().map_err(|_| gone())?;
    match serving.maps().tile(map, &list, tile).await {
        Ok(Some(bytes)) => {
            let protobuf = HeaderValue::from_static("application/x-protobuf");
            let headers = [
                (header::CONTENT_TYPE, protobuf),
                (header::CONTENT_ENCODING, HeaderValue::from_static("gzip")),
                (header::CACHE_CONTROL, FOR_EVER),
            ];
            Ok((headers, bytes).into_response())
        }
        Ok(None) => {
            let headers = [(header::CACHE_CONTROL, FOR_EVER)];
            Ok((StatusCode::NO_CONTENT, headers).into_response())
        }
        Err(error) => {
            // Only what is in service is sure to be there: another list is cleared away a day after it stepped down.
            let reading = serving.reading();
            let named = reading.as_ref().and_then(|now| now.list_named(map));
            Err(if named == Some(&list) {
                Refusal::unread(&error)
            } else {
                gone()
            })
        }
    }
}
