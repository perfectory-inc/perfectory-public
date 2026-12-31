//! What customers read, as files on S3: their shape and the one way to read them.
//!
//! One pointer, [`shape::Edition`], names a list for each dataset; a list names its files in key order; a file is
//! Parquet whose rows are in key order and whose blocks can be read one at a time. Files and lists are written once and
//! named by their own fingerprint, so an edition that changes a town writes that town's file, the list and the pointer.
//!
//! [`read::Files`] answers a question by key: edition, list, the file's index (kept once read), one block.

pub mod read;
pub mod shape;
#[cfg(test)]
mod synthetic;
