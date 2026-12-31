//! What customers read, as files on S3: their shape, the one way to read them and the one way to write them.
//!
//! One pointer, [`shape::Edition`], names a list for each dataset; a list names its files in key order; a file is
//! Parquet whose rows are in key order and whose blocks can be read one at a time. Files and lists are written once and
//! named by their own fingerprint, so an edition that changes a town writes that town's file, the list and the pointer.
//!
//! [`read::Files`] answers a question by key: edition, list, the file's index (kept once read), one block.
//! [`write::Writer`] puts a run's rows where their keys lie: files, list, pointer. Files that are handed on whole lie in
//! lists of the same kind, each under a key of its own.
//!
//! The files of a map are no Parquet but `PMTiles` archives ([`tiles`]), each with the tiles of one square; their lists
//! and the pointer are the same. [`read::tiles::Maps`] answers with one tile.

pub mod check;
pub mod customer;
pub mod datasets;
mod mvt;
pub mod read;
pub mod shape;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod shelf;
#[cfg(test)]
mod synthetic;
pub mod tiles;
pub mod write;
