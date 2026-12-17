//! Writes the deterministic Gongzzang API `OpenAPI` document.
//!
//! `packages/api-types` generates the web's TypeScript types from the committed
//! `services/gongzzang-api/openapi.json`, so the listing value lists are spelled once, in Rust, and
//! the listing filters once, in the listings section of `platforms/foundation-platform/config/filter-catalog.contract.json`
//! (published as `components.schemas.ListingFilter`; root ADR-0655 E4, SSOT item 4).
//! Regenerate from the area root with
//! `cargo run -p gongzzang-api --bin export-gongzzang-openapi -- services/gongzzang-api/openapi.json`.

use std::path::PathBuf;

use clap::Parser as _;

use listing_domain::filter_catalog::LISTING_FILTER_CATALOG;
use listing_domain::repository::{
    CardSearchSort, LISTING_MARKER_TILE_EXACT_MIN_ZOOM, LISTING_MARKER_TILE_MAX_ZOOM,
    LISTING_MARKER_TILE_MIN_ZOOM,
};
use shared_kernel::contact_visibility::ContactVisibility;
use shared_kernel::description::Description;
use shared_kernel::land_use_type::LandUseType;
use shared_kernel::listing_status::ListingStatus;
use shared_kernel::listing_title::ListingTitle;
use shared_kernel::listing_type::ListingType;
use shared_kernel::transaction_type::TransactionType;
use utoipa::OpenApi;

#[derive(OpenApi)]
#[openapi(
    info(title = "Gongzzang API", version = "0.1.0"),
    components(schemas(
        ListingType,
        TransactionType,
        ListingStatus,
        ContactVisibility,
        CardSearchSort,
        LandUseType
    ))
)]
struct GongzzangApiDoc;

/// The catalog's filter names in the order its document writes them.
#[derive(serde::Deserialize)]
struct CatalogOrder {
    properties: indexmap::IndexMap<String, serde::de::IgnoredAny>,
}

/// `export-gongzzang-openapi <output>`.
#[derive(clap::Parser)]
#[command(name = "export-gongzzang-openapi")]
struct Cli {
    /// Where the document is written.
    output: PathBuf,
}

/// The document: the derived components, the filter catalog as `ListingFilter`, and the listing
/// marker tiles' zoom ranges (SSOT item 15: the web reads them here, the tile API enforces them).
///
/// The catalog goes out whole: its `x-filter.column` is also the marker tile's feature property,
/// which the web's instant map filter reads. `x-order` adds the order the contract writes its
/// filters in, which the document's sorted keys lose; the web draws its filter panel in it.
fn document() -> Result<serde_json::Value, Box<dyn std::error::Error>> {
    let mut document = serde_json::to_value(GongzzangApiDoc::openapi())?;
    let mut catalog: serde_json::Value = serde_json::from_str(LISTING_FILTER_CATALOG)?;
    let order: CatalogOrder = serde_json::from_str(LISTING_FILTER_CATALOG)?;
    catalog["x-order"] = serde_json::json!(order.properties.keys().collect::<Vec<_>>());
    let schemas = document
        .pointer_mut("/components/schemas")
        .and_then(serde_json::Value::as_object_mut)
        .ok_or("the derived document has no components.schemas")?;
    schemas.insert("ListingFilter".to_owned(), catalog);
    schemas.insert(
        "ListingMarkerTileZoom".to_owned(),
        serde_json::json!({
            "type": "integer",
            "description": "매물 표지 타일 API 가 받는 줌.",
            "minimum": LISTING_MARKER_TILE_MIN_ZOOM,
            "maximum": LISTING_MARKER_TILE_MAX_ZOOM,
        }),
    );
    schemas.insert(
        "ListingMarkerExactZoom".to_owned(),
        serde_json::json!({
            "type": "integer",
            "description": "매물 표지 타일이 매물마다 표지 하나를 싣는 줌(그 아래는 묶음).",
            "minimum": LISTING_MARKER_TILE_EXACT_MIN_ZOOM,
            "maximum": LISTING_MARKER_TILE_MAX_ZOOM,
        }),
    );
    // SSOT 27: the form counts characters like the value objects do; `maxLength` is characters too.
    schemas.insert(
        "ListingTitle".to_owned(),
        serde_json::json!({
            "type": "string",
            "description": "매물 제목. 앞뒤 공백을 뺀 글자 수로 센다.",
            "minLength": 1,
            "maxLength": ListingTitle::MAX_CHARS,
        }),
    );
    schemas.insert(
        "ListingDescription".to_owned(),
        serde_json::json!({
            "type": "string",
            "description": "매물 설명. 글자 수로 센다.",
            "maxLength": Description::MAX_CHARS,
        }),
    );
    // SSOT 33: the amounts each transaction type takes; the form checks the domain's rule, not a copy.
    let amounts: serde_json::Map<String, serde_json::Value> = TransactionType::ALL
        .into_iter()
        .map(|kind| {
            let required = serde_json::json!({
                "deposit_krw": kind.requires_deposit(),
                "monthly_rent_krw": kind.requires_monthly_rent(),
            });
            (kind.as_str().to_owned(), required)
        })
        .collect();
    schemas
        .get_mut("TransactionType")
        .ok_or("the derived document has no TransactionType schema")?["x-required-amounts"] =
        serde_json::Value::Object(amounts);
    Ok(document)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let Cli { output } = Cli::parse();
    let mut document = serde_json::to_string(&document()?)?;
    document.push('\n');
    std::fs::write(output, document)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::error::Error;

    use super::*;

    /// The web types are generated from the committed file; a stale file is a stale web.
    /// Read at run time (cargo runs a test from its package directory).
    #[test]
    fn committed_openapi_is_the_exact_generated_document() -> Result<(), Box<dyn Error>> {
        let committed: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string("openapi.json")?)?;
        let generated = document()?;
        assert_eq!(
            committed, generated,
            "openapi.json is stale: rerun export-gongzzang-openapi"
        );
        Ok(())
    }

    /// The schema spells the serde names; the parsers and the database read `as_str`.
    #[test]
    fn every_schema_enum_is_the_as_str_list() -> Result<(), Box<dyn Error>> {
        let document = document()?;
        let expected: [(&str, Vec<&str>); 6] = [
            (
                "ListingType",
                ListingType::ALL.map(ListingType::as_str).to_vec(),
            ),
            (
                "TransactionType",
                TransactionType::ALL.map(TransactionType::as_str).to_vec(),
            ),
            (
                "ListingStatus",
                ListingStatus::ALL.map(ListingStatus::as_str).to_vec(),
            ),
            (
                "ContactVisibility",
                ContactVisibility::ALL
                    .map(ContactVisibility::as_str)
                    .to_vec(),
            ),
            (
                "CardSearchSort",
                CardSearchSort::ALL.map(CardSearchSort::as_str).to_vec(),
            ),
            (
                "LandUseType",
                LandUseType::all().iter().map(|v| v.as_str()).collect(),
            ),
        ];
        for (name, values) in expected {
            let schema = &document["components"]["schemas"][name]["enum"];
            assert_eq!(schema, &serde_json::json!(values), "{name}");
        }
        Ok(())
    }

    /// Every `$ref` in the published filter resolves to a component of the same document.
    #[test]
    fn every_filter_reference_resolves() -> Result<(), Box<dyn Error>> {
        let document = document()?;
        let filter = serde_json::to_string(&document["components"]["schemas"]["ListingFilter"])?;
        for reference in filter.split("\"$ref\":\"").skip(1) {
            let target = reference.split('"').next().ok_or("unterminated $ref")?;
            let pointer = target
                .strip_prefix('#')
                .ok_or("a $ref outside the document")?;
            assert!(
                document.pointer(pointer).is_some(),
                "{target} does not resolve"
            );
        }
        Ok(())
    }
}
