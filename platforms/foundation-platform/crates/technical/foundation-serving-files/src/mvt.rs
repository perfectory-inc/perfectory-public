//! One vector tile (`vector_tile.proto` 2.1) and the one made of several: what a border tile of two archives is.
//!
//! MVT is protobuf, decoded with `prost`; a feature's geometry stays the bytes it was.

use std::collections::HashMap;
use std::io::{Read as _, Write as _};

use anyhow::{ensure, Context as _};
use flate2::read::MultiGzDecoder;
use flate2::write::GzEncoder;
use prost::Message as _;

#[cfg(test)]
pub(crate) mod tests;

/// A tile larger than this, stored or decompressed, is not something tippecanoe writes; refuse
/// instead of allocating whatever a corrupt archive says.
pub const MAX_TILE_BYTES: u64 = 512 << 20;
/// The extent a layer has when it names none (`vector_tile.proto`: `[default = 4096]`).
pub const DEFAULT_EXTENT: u32 = 4096;

/// A whole MVT tile (`vector_tile.proto` 2.1). Every field the spec declares is declared here, so
/// decoding and encoding a tile loses nothing the spec names.
#[derive(Clone, PartialEq, prost::Message)]
pub struct Tile {
    #[prost(message, repeated, tag = "3")]
    pub layers: Vec<Layer>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Layer {
    #[prost(string, tag = "1")]
    pub name: String,
    #[prost(message, repeated, tag = "2")]
    pub features: Vec<Feature>,
    #[prost(string, repeated, tag = "3")]
    pub keys: Vec<String>,
    /// Each `Value` message as its encoded bytes: a value is only moved and compared, and its
    /// bytes say exactly which value and type it is.
    #[prost(bytes = "vec", repeated, tag = "4")]
    pub values: Vec<Vec<u8>>,
    #[prost(uint32, optional, tag = "5")]
    pub extent: Option<u32>,
    #[prost(uint32, optional, tag = "15")]
    pub version: Option<u32>,
}

#[derive(Clone, PartialEq, prost::Message)]
pub struct Feature {
    #[prost(uint64, optional, tag = "1")]
    pub id: Option<u64>,
    #[prost(uint32, repeated, tag = "2")]
    pub tags: Vec<u32>,
    /// `GeomType`, as its number.
    #[prost(int32, optional, tag = "3")]
    pub kind: Option<i32>,
    /// The packed command stream, as bytes: the merge never reads a geometry.
    #[prost(bytes = "vec", tag = "4")]
    pub geometry: Vec<u8>,
}

/// One layer of the merged tile and where its keys and values already are.
struct MergedLayer {
    layer: Layer,
    keys: HashMap<String, u32>,
    values: HashMap<Vec<u8>, u32>,
}

impl MergedLayer {
    fn first(layer: Layer) -> anyhow::Result<Self> {
        let mut keys = HashMap::with_capacity(layer.keys.len());
        for (index, key) in layer.keys.iter().enumerate() {
            keys.entry(key.clone()).or_insert(u32::try_from(index)?);
        }
        let mut values = HashMap::with_capacity(layer.values.len());
        for (index, value) in layer.values.iter().enumerate() {
            values.entry(value.clone()).or_insert(u32::try_from(index)?);
        }
        for feature in &layer.features {
            ensure!(
                feature.tags.len().is_multiple_of(2),
                "a feature of layer {} has an odd number of tags",
                layer.name
            );
            for pair in feature.tags.as_chunks::<2>().0 {
                ensure!(
                    usize::try_from(pair[0])? < layer.keys.len()
                        && usize::try_from(pair[1])? < layer.values.len(),
                    "a tag of layer {} names no key or no value",
                    layer.name
                );
            }
        }
        Ok(Self {
            layer,
            keys,
            values,
        })
    }

    /// Appends another archive's layer of the same name: its features as they are, their tags
    /// pointing at this layer's keys and values.
    fn append(&mut self, other: Layer) -> anyhow::Result<()> {
        ensure!(
            other.extent.unwrap_or(DEFAULT_EXTENT) == self.layer.extent.unwrap_or(DEFAULT_EXTENT)
                && other.version == self.layer.version,
            "layer {} has extent {:?} version {:?} in one archive and extent {:?} version {:?} in \
             another: the partitions were not baked alike",
            other.name,
            self.layer.extent,
            self.layer.version,
            other.extent,
            other.version
        );
        let mut key_at = Vec::with_capacity(other.keys.len());
        for key in other.keys {
            let next = u32::try_from(self.layer.keys.len())?;
            let at = match self.keys.get(&key) {
                Some(at) => *at,
                None => {
                    self.keys.insert(key.clone(), next);
                    self.layer.keys.push(key);
                    next
                }
            };
            key_at.push(at);
        }
        let mut value_at = Vec::with_capacity(other.values.len());
        for value in other.values {
            let next = u32::try_from(self.layer.values.len())?;
            let at = match self.values.get(&value) {
                Some(at) => *at,
                None => {
                    self.values.insert(value.clone(), next);
                    self.layer.values.push(value);
                    next
                }
            };
            value_at.push(at);
        }
        for mut feature in other.features {
            ensure!(
                feature.tags.len().is_multiple_of(2),
                "a feature of layer {} has an odd number of tags",
                self.layer.name
            );
            for pair in feature.tags.as_chunks_mut::<2>().0 {
                pair[0] = *key_at
                    .get(usize::try_from(pair[0])?)
                    .with_context(|| format!("a tag of layer {} names no key", self.layer.name))?;
                pair[1] = *value_at.get(usize::try_from(pair[1])?).with_context(|| {
                    format!("a tag of layer {} names no value", self.layer.name)
                })?;
            }
            self.layer.features.push(feature);
        }
        Ok(())
    }
}

/// The tile that holds every feature of `parts` (decompressed MVT tiles of one tile id, in the
/// archives' order): layers in the order they first appear, a layer's features in the archives'
/// order.
///
/// # Errors
/// Returns an error when a part is not MVT, or when two archives disagree on a layer's extent or
/// version.
pub fn merge_tiles(parts: &[Vec<u8>]) -> anyhow::Result<Vec<u8>> {
    let mut layers: Vec<MergedLayer> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for part in parts {
        let tile = Tile::decode(part.as_slice()).context("a tile is not MVT")?;
        for layer in tile.layers {
            match at.get(&layer.name) {
                Some(index) => layers[*index].append(layer)?,
                None => {
                    at.insert(layer.name.clone(), layers.len());
                    layers.push(MergedLayer::first(layer)?);
                }
            }
        }
    }
    Ok(Tile {
        layers: layers.into_iter().map(|merged| merged.layer).collect(),
    }
    .encode_to_vec())
}

/// A stored tile decompressed: every gzip member of it, and no more than [`MAX_TILE_BYTES`].
///
/// # Errors
/// It is no gzip, or larger than that.
pub fn gunzip(bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut out = Vec::new();
    MultiGzDecoder::new(bytes)
        .take(MAX_TILE_BYTES + 1)
        .read_to_end(&mut out)
        .context("a tile is not gzip")?;
    ensure!(
        u64::try_from(out.len())? <= MAX_TILE_BYTES,
        "a tile decompresses to more than {MAX_TILE_BYTES} bytes"
    );
    Ok(out)
}

/// `bytes` as the archives store a tile.
///
/// # Errors
/// The encoder fails, which one in memory does not.
pub fn gzip(bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(bytes)?;
    Ok(encoder.finish()?)
}
