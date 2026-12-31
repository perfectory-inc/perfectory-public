//! Writing a map: the archives a run bakes, each of some of the things drawn, and the squares made of them.
//!
//! What was baked is kept in a list of its own, so a run bakes the things that changed and no others, and of the
//! squares it makes those again that one of these lies in. What a square is made of alone says what is in it: a map
//! changed many times is the one made at once of the last archives.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Cursor;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{bail, ensure, Context as _};
use bytes::Bytes;
use futures_util::future::try_join_all;
use futures_util::stream::{self, StreamExt as _, TryStreamExt as _};
use pmtiles::{
    AsyncBackend, AsyncPmTilesReader, BackendResponse, Compression, PmTilesWriter, PmtError,
    PmtResult, TileCoord, TileId, TileType,
};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest as _, Sha256};
use tokio::task::spawn_blocking;

use super::{Held, Store, Writer, Written, TRIES};
use crate::mvt::{gunzip, gzip, merge_tiles};
use crate::read::{slice, NEAR_BYTES};
use crate::shape::{file_key, Built, Fact, FileLine, Layer, List, Name};
use crate::tiles::{key_of, place_of, square_of};

#[cfg(test)]
mod tests;

/// How many squares are made at a time. The densest of a nation's parcels has some hundred MB, and is in memory twice.
const SQUARES_AT_ONCE: usize = 4;

/// How much of an archive is read at a time, but for a tile larger than this.
const READ_BYTES: u64 = 32 * 1024 * 1024;

/// The version of how a square is made of its archives. Another one makes them all again.
const HOW: u32 = 1;

/// An archive as a run baked it.
#[derive(Clone, Debug)]
pub struct Baked {
    /// The fingerprint of the rows and of how they were baked.
    pub made_of: String,
    /// Where it lies; none where the list has the one made of the same.
    pub archive: Option<PathBuf>,
    /// The name of the layer its things are in.
    pub layer: String,
    /// How that is drawn.
    pub drawn: Layer,
    /// Which of that layer's things: those of a 시도, say. The list has it under their [`archive_key`].
    pub region: String,
    /// What the rows were built from.
    pub built: Built,
}

/// How a map is cut into squares, and by what its editions differ.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Squares {
    /// The zoom whose tiles they are; at 0 the map is one file.
    pub zoom: u8,
    /// The most bytes a tile may have; none where nothing is said.
    #[serde(default)]
    pub most_tile_bytes: Option<u64>,
    /// The table whose snapshot an edition of the map is made by. The map's list says which it is, so that an edition with
    /// a map of another one is not [put in service](Writer::switch).
    #[serde(default)]
    pub edition_by: Option<String>,
}

/// The key of the archive of a layer's things of `region`.
#[must_use]
pub fn archive_key(layer: &str, region: &str) -> String {
    format!("{layer}/{region}")
}

/// Some tiles of an archive that are the same bytes: their numbers, and where the bytes lie.
#[derive(Clone, Debug)]
struct Stored {
    tiles: Range<u64>,
    bytes: Range<u64>,
}

/// What an archive has of one square: its tiles, and the blocks of it that hold them.
type Share = (Vec<Stored>, Vec<(u64, Bytes)>);

impl Held {
    /// The fingerprint of what the file of `key` was made of; none when there is no such file.
    #[must_use]
    pub fn made_of(&self, key: &str) -> Option<&str> {
        Some(self.list.file_at(key)?.made_of.as_str())
    }

    /// The keys of its files, in order.
    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.list.files().iter().map(|file| file.first_key.as_str())
    }
}

impl<S: Store> Writer<S> {
    /// Puts an archive in the list of those baked, in the place of the one of its key.
    ///
    /// # Errors
    ///
    /// No archive is given and the list has none made of the same; another run put one of this key meanwhile; or the
    /// store fails.
    pub async fn baked(&self, held: &Held, baked: &Baked) -> anyhow::Result<Written> {
        let key = archive_key(&baked.layer, &baked.region);
        let there = held.list.file_at(&key);
        let mut written = Written::default();
        let line = if let Some(path) = &baked.archive {
            let path = path.clone();
            let (key, line) = self
                .whole_file(&held.dataset, there, key.clone(), path)
                .await?;
            let mut line = line.with_context(|| format!("{key} is an empty file"))?;
            if there.is_none_or(|there| there.name != line.name) {
                (written.files, written.bytes) = (1, line.bytes);
            }
            line.made_of.clone_from(&baked.made_of);
            line
        } else {
            let same = there.filter(|there| there.made_of == baked.made_of);
            let same = same.with_context(|| format!("{key} was baked of something else"))?;
            same.clone()
        };
        let lines = BTreeMap::from([(key, Some(line))]);
        self.relist(held, &lines, |facts| {
            let fact = facts.entry(baked.layer.clone()).or_default();
            fact.layer = Some(baked.drawn.clone());
            fact.built.insert(baked.region.clone(), baked.built.clone());
        })
        .await?;
        Ok(written)
    }

    /// Takes the archives that are not among `of` out of the list: nothing is there to draw in them any more.
    ///
    /// # Errors
    ///
    /// Another run baked one of them meanwhile, or the store fails.
    pub async fn baked_only(&self, held: &Held, of: &BTreeSet<String>) -> anyhow::Result<()> {
        let gone = held.keys().filter(|key| !of.contains(*key));
        let gone = gone.map(|key| (key.to_owned(), None)).collect();
        self.relist(held, &gone, |facts| {
            for (layer, fact) in &mut *facts {
                fact.built
                    .retain(|region, _| of.contains(&archive_key(layer, region)));
            }
            facts.retain(|_, fact| !fact.built.is_empty());
        })
        .await
    }

    /// Makes the map `held` of the archives `of` that `baked` lists: the squares again that are not made of these, and
    /// away with those none of them has a tile in.
    ///
    /// # Errors
    ///
    /// An archive of `of` is not there, or holds a tile that lies in no square; a tile is larger than it may be; another
    /// run made the map meanwhile; or the store fails. Then nothing changes for a reader.
    pub async fn squares(
        &self,
        held: &Held,
        baked: &Held,
        of: &BTreeSet<String>,
        cut: &Squares,
    ) -> anyhow::Result<Written> {
        ensure!(!of.is_empty(), "a map is made of something");
        let archives = of
            .iter()
            .map(|key| {
                let line = baked.list.file_at(key);
                line.with_context(|| format!("{key} is not baked yet"))
            })
            .collect::<anyhow::Result<Vec<_>>>()?;
        let layers = layers_of(&baked.list, cut.edition_by.as_deref());
        let metadata = Arc::new(metadata(&layers));

        let held_in = archives
            .iter()
            .map(|line| self.tiles_of(&baked.dataset, line, usize::from(cut.zoom)));
        // An archive goes by its place in `archives`: a borrowed line in the stream below would keep its future from
        // being `Send`.
        let mut parts: BTreeMap<TileId, Vec<(usize, Vec<Stored>)>> = BTreeMap::new();
        for (archive, squares) in try_join_all(held_in).await?.into_iter().enumerate() {
            for (square, tiles) in squares {
                parts.entry(square).or_default().push((archive, tiles));
            }
        }

        let mut lines: BTreeMap<String, Option<FileLine>> =
            held.keys().map(|key| (key.to_owned(), None)).collect();
        let mut anew = Vec::new();
        for (square, parts) in parts {
            let key = key_of(square);
            let its = parts.iter().map(|(archive, _)| archives[*archive]);
            let its: Vec<_> = its
                .map(|line| (&line.first_key, &line.name.sha256))
                .collect();
            let made_of = json!([HOW, &*metadata, its]).to_string();
            let made_of = format!("{:x}", Sha256::digest(made_of));
            if held.made_of(&key) == Some(made_of.as_str()) {
                lines.remove(&key);
            } else {
                anew.push((key, made_of, parts));
            }
        }
        let made: Vec<(FileLine, bool)> = stream::iter(anew)
            .map(|(key, made_of, parts)| {
                let (metadata, archives) = (Arc::clone(&metadata), &archives);
                async move {
                    let shares = parts.into_iter().map(|(archive, tiles)| async move {
                        let blocks = self.blocks(&baked.dataset, archives[archive], &tiles);
                        let blocks = blocks.await?;
                        anyhow::Ok((tiles, blocks))
                    });
                    let shares = try_join_all(shares).await?;
                    let most = cut.most_tile_bytes;
                    let bytes =
                        spawn_blocking(move || square_file(&metadata, &shares, most)).await??;
                    let name = Name::of(&bytes, &self.run);
                    let size = u64::try_from(bytes.len())?;
                    let there = held.list.file_at(&key);
                    if let Some(there) = there.filter(|there| there.name.sha256 == name.sha256) {
                        return anyhow::Ok((line(&key, there.name.clone(), size, made_of), false));
                    }
                    self.store
                        .put(&file_key(&held.dataset, &name), bytes)
                        .await?;
                    Ok((line(&key, name, size, made_of), true))
                }
            })
            .buffer_unordered(SQUARES_AT_ONCE)
            .try_collect()
            .await?;
        let mut written = Written::default();
        for (line, new) in made {
            if new {
                written.files += 1;
                written.bytes += line.bytes;
            }
            lines.insert(line.first_key.clone(), Some(line));
        }
        self.relist(held, &lines, |facts| facts.clone_from(&layers))
            .await?;
        Ok(written)
    }

    /// Puts `lines` in the place of those of their keys, none meaning that there is no such file any more, and lets
    /// `say` tell the facts.
    async fn relist(
        &self,
        held: &Held,
        lines: &BTreeMap<String, Option<FileLine>>,
        say: impl Fn(&mut BTreeMap<String, Fact>) + Send + Sync,
    ) -> anyhow::Result<()> {
        let mut on = held.clone();
        for _ in 0..TRIES {
            let now = self.look(&held.edition, &held.dataset, Some(&on)).await?;
            let there = now.list.files().iter();
            let mut files: BTreeMap<&str, &FileLine> =
                there.map(|line| (line.first_key.as_str(), line)).collect();
            for (key, line) in lines {
                match line {
                    Some(line) => files.insert(key, line),
                    None => files.remove(key.as_str()),
                };
            }
            let mut facts = now.list.facts().clone();
            say(&mut facts);
            let list = List::new(files.into_values().cloned().collect(), facts)?;
            if list == *now.list {
                return Ok(());
            }
            for key in lines.keys() {
                ensure!(
                    now.list.file_at(key) == held.list.file_at(key),
                    "another run wrote the file {key:?} of {} meanwhile",
                    held.dataset
                );
            }
            if self.put_list(&now, &list).await? {
                return Ok(());
            }
            on = now;
        }
        bail!("others moved the pointer {TRIES} times")
    }

    /// The tiles of an archive by the squares of `zoom` they lie in.
    async fn tiles_of(
        &self,
        dataset: &str,
        line: &FileLine,
        zoom: usize,
    ) -> anyhow::Result<BTreeMap<TileId, Vec<Stored>>> {
        let key = file_key(dataset, &line.name);
        let backend = Archive {
            store: &self.store,
            key: &key,
            bytes: line.bytes,
        };
        let archive = AsyncPmTilesReader::try_from_source(backend)
            .await
            .with_context(|| format!("{key} is no archive"))?;
        let header = archive.get_header();
        ensure!(
            header.tile_type == TileType::Mvt && header.tile_compression == Compression::Gzip,
            "{key} holds {:?} tiles compressed as {:?}",
            header.tile_type,
            header.tile_compression
        );
        let data = header.data_offset();
        let mut entries = Arc::new(archive).entries();
        let mut squares: BTreeMap<TileId, Vec<Stored>> = BTreeMap::new();
        while let Some(entry) = entries.try_next().await? {
            let start = data + entry.offset();
            let bytes = start..start + u64::from(entry.length());
            // One entry may tell of tiles of several squares.
            let mut first = entry.tile_id();
            let end = first + u64::from(entry.run_length());
            while first < end {
                let (square, its) = square_of(first, zoom)?;
                let last = end.min(its.end);
                let stored = Stored {
                    tiles: first..last,
                    bytes: bytes.clone(),
                };
                squares.entry(square).or_default().push(stored);
                first = last;
            }
        }
        Ok(squares)
    }

    /// The blocks of an archive that hold `tiles`, in order. An archive stores its tiles in the order of their numbers,
    /// so these are a few reads, about one for each zoom.
    async fn blocks(
        &self,
        dataset: &str,
        line: &FileLine,
        tiles: &[Stored],
    ) -> anyhow::Result<Vec<(u64, Bytes)>> {
        let mut places: Vec<_> = tiles.iter().map(|stored| &stored.bytes).collect();
        places.sort_by_key(|place| place.start);
        let mut reads: Vec<Range<u64>> = Vec::new();
        for place in places {
            match reads.last_mut() {
                Some(read)
                    if place.start <= read.end + NEAR_BYTES
                        && place.end <= read.end.max(read.start + READ_BYTES) =>
                {
                    read.end = read.end.max(place.end);
                }
                _ => reads.push(place.clone()),
            }
        }
        let key = file_key(dataset, &line.name);
        let blocks = reads.into_iter().map(|read| async {
            let start = read.start;
            anyhow::Ok((start, self.store.read(&key, Some(read)).await?))
        });
        try_join_all(blocks).await
    }
}

/// The line of a file whose one key is `key`. Its index comes first, so none of its end is kept.
fn line(key: &str, name: Name, bytes: u64, made_of: String) -> FileLine {
    FileLine {
        first_key: key.to_owned(),
        last_key: key.to_owned(),
        name,
        bytes,
        tail_bytes: 0,
        made_of,
    }
}

/// The layers of a map made of the archives `baked` lists, as its own list tells them.
///
/// Of what the rows were built from only the snapshot of `edition_by` is told there too. The rest would give the map
/// another name, and its customers all tiles anew, on days that changed none.
fn layers_of(baked: &List, edition_by: Option<&str>) -> BTreeMap<String, Fact> {
    let kept = |built: &Built| {
        let register = edition_by?;
        let at = *built.tables.get(register)?;
        Some(Built {
            tables: BTreeMap::from([(register.to_owned(), at)]),
            ..Built::default()
        })
    };
    let layers = baked
        .facts()
        .iter()
        .filter(|(_, fact)| fact.layer.is_some());
    layers
        .map(|(name, fact)| {
            let built = fact.built.iter();
            let fact = Fact {
                section: fact.section.clone(),
                built: built
                    .filter_map(|(region, built)| Some((region.clone(), kept(built)?)))
                    .collect(),
                layer: fact.layer.clone(),
                ..Fact::default()
            };
            (name.clone(), fact)
        })
        .collect()
}

/// What the format wants an archive of vector tiles to say of its layers.
fn metadata(layers: &BTreeMap<String, Fact>) -> String {
    let layers = layers.iter().filter_map(|(name, fact)| {
        let layer = fact.layer.as_ref()?;
        let (first, last) = (layer.tile_min_zoom, layer.tile_max_zoom);
        Some(json!({ "id": name, "minzoom": first, "maxzoom": last, "fields": {} }))
    });
    json!({ "vector_layers": layers.collect::<Vec<_>>() }).to_string()
}

/// The archive of one square, of what those it is made of have of it, in their order. A tile only one of them has is
/// the bytes it has there; one that several have holds the things of them all.
fn square_file(metadata: &str, shares: &[Share], most: Option<u64>) -> anyhow::Result<Bytes> {
    let mut tiles: BTreeMap<u64, Vec<Bytes>> = BTreeMap::new();
    for (stored, blocks) in shares {
        for stored in stored {
            let bytes = slice(blocks, &stored.bytes).context("a tile's bytes were not read")?;
            for tile in stored.tiles.clone() {
                tiles.entry(tile).or_default().push(bytes.clone());
            }
        }
    }
    let zoom = |tile: Option<&u64>| {
        let tile = tile.context("a square has a tile")?;
        anyhow::Ok(u8::try_from(place_of(*tile).0)?)
    };
    let mut file = Cursor::new(Vec::new());
    let mut writer = PmTilesWriter::new(TileType::Mvt)
        .precompressed(Compression::Gzip)
        .min_zoom(zoom(tiles.keys().next())?)
        .max_zoom(zoom(tiles.keys().next_back())?)
        .metadata(metadata)
        .create(&mut file)?;
    for (tile, parts) in tiles {
        let at = TileCoord::from(TileId::new(tile)?);
        let named = || format!("tile {}/{}/{}", at.z(), at.x(), at.y());
        let bytes = if let [only] = parts.as_slice() {
            only.clone()
        } else {
            let parts = parts
                .iter()
                .map(|part| gunzip(part))
                .collect::<anyhow::Result<Vec<_>>>();
            let merged = parts.and_then(|parts| gzip(&merge_tiles(&parts)?));
            merged.with_context(named)?.into()
        };
        let size = u64::try_from(bytes.len())?;
        ensure!(
            most.is_none_or(|most| size <= most),
            "{} has {size} bytes, more than a tile of this map may",
            named()
        );
        writer.add_tile(at, &bytes)?;
    }
    writer.finalize()?;
    Ok(file.into_inner().into())
}

/// An archive in the store, as the format's reader reads it.
struct Archive<'a, S> {
    store: &'a S,
    key: &'a str,
    bytes: u64,
}

impl<S: Store> AsyncBackend for Archive<'_, S> {
    async fn read(&self, offset: u64, length: usize) -> PmtResult<BackendResponse> {
        // The first read asks for more than a small archive has.
        let end = offset.saturating_add(u64::try_from(length).unwrap_or(u64::MAX));
        let read = self
            .store
            .read(self.key, Some(offset..end.min(self.bytes)))
            .await;
        let refused = |error| PmtError::Reading(std::io::Error::other(error));
        read.map(BackendResponse::new).map_err(refused)
    }
}
