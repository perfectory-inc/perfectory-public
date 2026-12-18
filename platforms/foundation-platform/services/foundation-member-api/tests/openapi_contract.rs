//! The committed member API `OpenAPI` document is exactly what the contract generates (root ADR-0664 §2).
//!
//! Regenerate with `cargo run -p foundation-member-api --bin export-member-openapi -- docs/openapi/member.v1.json`
//! from the platform root.

use std::error::Error;

#[test]
fn committed_member_openapi_is_the_exact_generated_document() -> Result<(), Box<dyn Error>> {
    let committed: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(
        "../../docs/openapi/member.v1.json",
    )?)?;
    assert_eq!(committed, foundation_member_api::openapi_document()?);
    Ok(())
}
