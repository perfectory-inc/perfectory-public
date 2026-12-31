//! A map as serving files: which file a tile lies in.
//!
//! A file is a `PMTiles` archive with every tile of one square and of the smaller squares in it, and its key says which
//! square: from the whole world down, a digit for each zoom, which of the four quarters. The quarters are counted in
//! the order an archive's own tiles lie in, so of one zoom a square's tiles are one row of tile numbers, and a map's
//! files lie in the order of their keys. The key of a map that is one file is empty: all tiles lie in the world.
//!
//! The format is read and written by the crate `pmtiles` (stadiamaps/pmtiles-rs).

use std::ops::Range;

use anyhow::Context as _;
pub use pmtiles::TileCoord;
use pmtiles::{TileId, PYRAMID_SIZE_BY_ZOOM};

#[cfg(test)]
mod tests;

/// The key of a tile: that of the square it is. A file holds it where the file's key begins it.
#[must_use]
pub fn key_of(tile: TileId) -> String {
    let (zoom, place) = place_of(tile.value());
    let quarters = (0..zoom)
        .rev()
        .map(|below| match (place >> (2 * below)) & 3 {
            0 => '0',
            1 => '1',
            2 => '2',
            _ => '3',
        });
    quarters.collect()
}

/// The zoom of a tile's number, and which of that zoom's tiles it is.
pub(crate) fn place_of(tile: u64) -> (usize, u64) {
    let zoom = PYRAMID_SIZE_BY_ZOOM
        .partition_point(|first| *first <= tile)
        .saturating_sub(1);
    (zoom, tile - PYRAMID_SIZE_BY_ZOOM[zoom])
}

/// The square of `zoom` that tile `tile` lies in, by its own tile number, and the numbers of all its tiles of that
/// tile's zoom.
pub(crate) fn square_of(tile: u64, zoom: usize) -> anyhow::Result<(TileId, Range<u64>)> {
    let (own, place) = place_of(tile);
    let below = own
        .checked_sub(zoom)
        .with_context(|| format!("a tile of zoom {own} lies in no square of zoom {zoom}"))?;
    let square = place >> (2 * below);
    let first = PYRAMID_SIZE_BY_ZOOM[own] + (square << (2 * below));
    Ok((
        TileId::new(PYRAMID_SIZE_BY_ZOOM[zoom] + square)?,
        first..first + (1 << (2 * below)),
    ))
}
