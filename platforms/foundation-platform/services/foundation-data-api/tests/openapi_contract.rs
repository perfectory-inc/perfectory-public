//! The committed data API `OpenAPI` document is exactly what the code generates.
//!
//! The SDK and the documentation site are generated from this file (root ADR-0655 decision 7), so a
//! route or schema change that is not re-exported fails here. Read at run time (cargo runs a test
//! from its package directory), so it costs no compile-time read. Regenerate with
//! `cargo run -p foundation-data-api --bin export-data-openapi -- docs/openapi/data.v1.json` from the
//! platform root.

use std::error::Error;

#[test]
fn committed_data_openapi_is_the_exact_generated_document() -> Result<(), Box<dyn Error>> {
    let committed: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string("../../docs/openapi/data.v1.json")?)?;
    let generated = serde_json::to_value(foundation_data_api::openapi_document())?;
    assert_eq!(committed, generated);
    Ok(())
}
