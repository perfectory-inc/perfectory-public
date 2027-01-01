//! Foundation Platform HTTP request and response DTOs.
//!
//! This crate is the Rust source for wire contracts shared by Foundation Platform services,
//! `OpenAPI` documents, and generated consumers. Domain validation remains in the owning
//! capability; this crate owns only stable transport shapes.

#![deny(missing_docs)]

/// Catalog context DTOs for industrial complex, file, spatial, and vector-tile APIs.
pub mod catalog;

/// Shared Foundation Platform HTTP error envelopes.
pub mod error;

/// Independently baked public buildings, floors and units.
pub mod building_panel;

/// The industrial complexes.
pub mod complexes;

/// What land, shops and offices, and factories sold for.
pub mod deals;

/// The registered factories on the map.
pub mod factories;

/// Parcel-lineage steward review items, decisions and approvals.
pub mod lineage_review;

/// Staff data catalog read contract.
pub mod data_catalog;
