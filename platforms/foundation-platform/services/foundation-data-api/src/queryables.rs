//! `GET /v1/queryables`: the attributes `/v1/places` and `:count` filter on, as OGC API Features
//! Part 3 queryables (root ADR-0655 decision 4).
//!
//! The one filter catalog (`config/filter-catalog.contract.json`) declares them; its `places` section
//! is already the JSON Schema object, so the document is that section less what only the platform
//! reads (`$comment`, each property's `x-filter`).

use std::sync::Arc;

use anyhow::Context;
use axum::{
    extract::State,
    http::header,
    response::{IntoResponse, Response},
};

use crate::AppState;

/// The one filter catalog (root ADR-0655 E4).
const FILTER_CATALOG: &str = include_str!("../../../config/filter-catalog.contract.json");
/// The JSON Schema dialect the catalog's sections are written in.
const SCHEMA_DIALECT: &str = "https://json-schema.org/draft/2020-12/schema";
/// The media type of a queryables document (OGC API Features Part 3).
const SCHEMA_MEDIA_TYPE: &str = "application/schema+json";

/// The queryables document, made once from the catalog.
///
/// # Errors
/// The catalog has no `places` object with `properties`.
pub fn document() -> anyhow::Result<Arc<[u8]>> {
    let catalog: serde_json::Value = serde_json::from_str(FILTER_CATALOG)
        .context("config/filter-catalog.contract.json is not JSON")?;
    let mut places = catalog
        .get("places")
        .and_then(serde_json::Value::as_object)
        .cloned()
        .context("the filter catalog has no places section")?;
    places.remove("$comment");
    let properties = places
        .get_mut("properties")
        .and_then(serde_json::Value::as_object_mut)
        .context("the filter catalog's places section has no properties")?;
    for property in properties.values_mut() {
        if let Some(property) = property.as_object_mut() {
            property.remove("x-filter");
        }
    }
    places.insert(
        "$schema".to_owned(),
        serde_json::Value::String(SCHEMA_DIALECT.to_owned()),
    );
    Ok(serde_json::to_vec(&places)?.into())
}

/// The attributes the places routes filter on.
#[utoipa::path(
    get,
    path = "/v1/queryables",
    responses(
        (status = 200, description = "A JSON Schema object, one property per CQL2 attribute", content_type = "application/schema+json", body = Object)
    )
)]
pub async fn queryables(State(state): State<AppState>) -> Response {
    (
        [(header::CONTENT_TYPE, SCHEMA_MEDIA_TYPE)],
        state.queryables.to_vec(),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queryables_are_the_catalog_section_without_the_platform_keys() -> anyhow::Result<()> {
        let document: serde_json::Value = serde_json::from_slice(&document()?)?;
        assert_eq!(document["$schema"], SCHEMA_DIALECT);
        assert_eq!(document["type"], "object");
        assert!(document.get("$comment").is_none());
        let properties = document["properties"]
            .as_object()
            .context("no properties")?;
        assert!(properties.contains_key("admin_code"));
        assert!(properties
            .values()
            .all(|property| property.get("x-filter").is_none()));
        Ok(())
    }
}
