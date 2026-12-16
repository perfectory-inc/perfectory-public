//! The listing filter catalog: the one declaration of the listing filters (root ADR-0655 E4).
//!
//! The source is the listings section of the platform's one filter catalog
//! (`platforms/foundation-platform/config/filter-catalog.contract.json`, SSOT item 4);
//! `scripts/catalog/declared_definitions.py generate` writes it beside this crate's manifest as
//! `listing-filter-catalog.json` (never committed). The `OpenAPI` document publishes it, the web's
//! types are generated from that, and the server reads it from here.

/// The catalog document, a JSON Schema object with one property per filter.
pub const LISTING_FILTER_CATALOG: &str = include_str!("../listing-filter-catalog.json");
