//! The listing filter catalog: the one declaration of the listing filters (root ADR-0655 E4).
//!
//! `listing-filter-catalog.contract.json` beside this crate's manifest is the source. The
//! `OpenAPI` document publishes it, the web's types are generated from that, and the server
//! reads it from here.

/// The catalog document, a JSON Schema object with one property per filter.
pub const LISTING_FILTER_CATALOG: &str = include_str!("../listing-filter-catalog.contract.json");
