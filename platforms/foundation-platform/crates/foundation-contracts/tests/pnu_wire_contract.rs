//! Published Catalog PNU wire-contract parity tests.

use foundation_contracts::catalog::ParcelResponse;
use utoipa::PartialSchema;

type TestResult = Result<(), Box<dyn std::error::Error>>;

/// `pnu.contract.json`'s form, anchored as `OpenAPI` writes it: the `utoipa` attribute takes only a
/// literal, so this holds it to the one definition.
fn standard_pnu_pattern() -> String {
    format!("^{}$", foundation_shared_kernel::pnu::pattern())
}

#[test]
fn parcel_response_schema_carries_the_standard_pnu_pattern() -> TestResult {
    let schema = serde_json::to_value(ParcelResponse::schema())?;

    assert_eq!(
        schema["properties"]["pnu"]["pattern"],
        standard_pnu_pattern()
    );
    assert_eq!(schema["properties"]["pnu"]["minLength"], 19);
    assert_eq!(schema["properties"]["pnu"]["maxLength"], 19);
    Ok(())
}

#[test]
fn catalog_openapi_uses_the_standard_pnu_pattern_everywhere() -> TestResult {
    let catalog_openapi: serde_json::Value =
        serde_json::from_str(include_str!("../../../docs/openapi/catalog.v1.json"))?;

    // No route takes a PNU path parameter since the by-PNU reads left (root ADR-0194 §3).
    assert_eq!(
        catalog_openapi["components"]["schemas"]["ParcelResponse"]["properties"]["pnu"]["pattern"],
        standard_pnu_pattern()
    );
    Ok(())
}
