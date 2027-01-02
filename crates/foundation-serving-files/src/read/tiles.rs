//! Reading a map: one tile, by the list its address names.
//!
//! The address names a list and not the edition: who looks at the map while an edition changes goes on with the tiles
//! of the list they began with, and whoever keeps a tile may keep it for ever.
//!
//! An archive is read by the format's own reader (`pmtiles`). Its cache is taken over a table of our own because it is
//! made for many archives with one limit in bytes, and asks once for a directory that many tiles wait for.

use std::fmt;
use std::sync::Arc;

use anyhow::{anyhow, Context as _};
use bytes::Bytes;
use moka::future::Cache;
use pmtiles::{
    AsyncBackend, AsyncPmTilesReader, BackendResponse, MokaCache, PmtError, PmtResult,
    SharedMokaCache, TileCoord, TileId,
};

use super::{Files, Store};
use crate::shape::{file_key, list_key, FileLine, List, Name};
use crate::tiles::key_of;

/// How many lists are kept: those in service, and those somebody still looks at.
const LISTS: u64 = 16;

/// How many archives stay open, each with its first directory, which is 16 KB at most as it is stored. The parcels of
/// the nation are some 200.
const ARCHIVES: u64 = 512;

/// An open archive.
type Archive<S> = AsyncPmTilesReader<Object<S>, MokaCache>;

/// The reader of the maps. It keeps lists, open archives and their directories, and no tile.
pub struct Maps<S> {
    files: Arc<Files<S>>,
    lists: Cache<String, Arc<List>>,
    archives: Cache<String, Arc<Archive<S>>>,
    directories: SharedMokaCache,
}

impl<S> fmt::Debug for Maps<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Maps").finish_non_exhaustive()
    }
}

impl<S: Store + 'static> Maps<S> {
    /// A reader that keeps at most about `kept_bytes` of the archives' directories.
    #[must_use]
    pub fn new(store: S, kept_bytes: u64) -> Self {
        Self {
            files: Arc::new(Files::new(store, &[], 0)),
            lists: Cache::new(LISTS),
            archives: Cache::new(ARCHIVES),
            directories: SharedMokaCache::with_max_bytes(kept_bytes),
        }
    }

    /// The list `name` of a map, in service or not.
    ///
    /// # Errors
    ///
    /// It is not there any more, or cannot be read.
    pub async fn list(&self, map: &str, name: &Name) -> anyhow::Result<Arc<List>> {
        let key = list_key(map, name);
        let read = async {
            let bytes = self.files.whole(&key).await?;
            let list: List =
                serde_json::from_slice(&bytes).with_context(|| format!("{key} is no list"))?;
            anyhow::Ok(Arc::new(list))
        };
        let list = self.lists.try_get_with_by_ref(key.as_str(), read).await;
        list.map_err(|error| anyhow!("{error:#}"))
    }

    /// A tile of a map as the list `name` has it, as it is stored; none where nothing is drawn.
    ///
    /// # Errors
    ///
    /// The list or the archive is not there any more, or cannot be read.
    pub async fn tile(
        &self,
        map: &str,
        name: &Name,
        tile: TileCoord,
    ) -> anyhow::Result<Option<Bytes>> {
        let tile = TileId::from(tile);
        let list = self.list(map, name).await?;
        let Some(line) = list.file_over(&key_of(tile)) else {
            return Ok(None);
        };
        let key = file_key(map, &line.name);
        let archive = self
            .archives
            .try_get_with_by_ref(key.as_str(), self.open(&key, line))
            .await
            .map_err(|error| anyhow!("{error:#}"))?;
        let bytes = archive.get_tile(tile).await;
        bytes.with_context(|| format!("read a tile of {key}"))
    }

    async fn open(&self, key: &str, line: &FileLine) -> anyhow::Result<Arc<Archive<S>>> {
        let object = Object {
            files: Arc::clone(&self.files),
            key: key.to_owned(),
            bytes: line.bytes,
        };
        let archive =
            AsyncPmTilesReader::try_from_source_and_cache(object, self.directories.new_cache())
                .await;
        Ok(Arc::new(
            archive.with_context(|| format!("{key} is no archive"))?,
        ))
    }
}

/// An archive's object, as the format's reader reads it.
struct Object<S> {
    files: Arc<Files<S>>,
    key: String,
    bytes: u64,
}

impl<S: Store> AsyncBackend for Object<S> {
    async fn read(&self, offset: u64, length: usize) -> PmtResult<BackendResponse> {
        // The first read asks for more than a small archive has.
        let end = offset.saturating_add(u64::try_from(length).unwrap_or(u64::MAX));
        let range = offset..end.min(self.bytes);
        let read = self.files.read(&self.key, Some(range)).await;
        let refused = |error| PmtError::Reading(std::io::Error::other(error));
        read.map(BackendResponse::new).map_err(refused)
    }
}
