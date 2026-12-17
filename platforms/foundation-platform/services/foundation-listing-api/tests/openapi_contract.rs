//! The committed listing API `OpenAPI` document is exactly what the contract generates (root ADR-0658 §2).
//!
//! Clients generate their types from this file, so a contract change that is not re-exported fails here.
//! Regenerate with `cargo run -p foundation-listing-api --bin export-listing-openapi -- docs/openapi/listing.v1.json`
//! from the platform root.

use std::error::Error;

#[test]
fn committed_listing_openapi_is_the_exact_generated_document() -> Result<(), Box<dyn Error>> {
    let committed: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        "../../docs/openapi/listing.v1.json",
    )?)?;
    assert_eq!(committed, foundation_listing_api::openapi_document()?);
    Ok(())
}
