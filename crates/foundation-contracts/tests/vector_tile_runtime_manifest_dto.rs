//! Contract tests for the strict v2 runtime manifest DTO.

use foundation_contracts::catalog::VectorTileRuntimeManifestResponse;
use serde_json::json;

fn valid_v2() -> serde_json::Value {
    json!({
        "schema_version": 2,
        "current_version": "0196e7e0-3c20-7000-8000-000000000052",
        "manifest_generation": 108,
        "published_at": "2026-07-24T00:00:00Z",
        "publication_units": {
            "parcels": {
                "data_revision": "0196e7e0-3c20-7000-8000-000000000061",
                "serving_generation": 42,
                "active_release_id": "0196e7e0-3c20-7000-8000-000000000062",
                "canonical_iceberg_snapshot_id": "70000000000000001",
                "source": {
                    "kind": "static_pmtiles",
                    "martin_source_id": "parcels-0196e7e0-3c20-7000-8000-000000000062",
                    "tiles_url_template": "https://tiles.example.com/parcels-0196e7e0-3c20-7000-8000-000000000062/{z}/{x}/{y}",
                    "pmtiles_object_key": "gold/vector-tiles/releases/parcels-0196e7e0-3c20-7000-8000-000000000062.pmtiles",
                    "pmtiles_file_asset_id": "0196e7e0-3c20-7000-8000-000000000063",
                    "pmtiles_sha256": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                    "pmtiles_bytes": 987_654_321
                },
                "layers": {
                    "parcels": {
                        "source_layer": "parcels",
                        "feature_id_property": "pnu",
                        "tile_min_zoom": 8,
                        "tile_max_zoom": 16,
                        "render_min_zoom": 10,
                        "render_max_zoom": 22,
                        "feature_filter_properties": {"pnu": "pnu"}
                    }
                },
                "lineage": {
                    "source_record_id": "0196e7e0-3c20-7000-8000-000000000064",
                    "source_file_asset_ids": ["0196e7e0-3c20-7000-8000-000000000065"]
                }
            }
        }
    })
}

#[test]
fn the_runtime_manifest_round_trips_and_refuses_any_other_version_or_an_invalid_one(
) -> Result<(), String> {
    let manifest: VectorTileRuntimeManifestResponse =
        serde_json::from_value(valid_v2()).map_err(|error| error.to_string())?;
    manifest.validate()?;
    assert_eq!(
        serde_json::to_value(&manifest).map_err(|error| error.to_string())?["schema_version"],
        2
    );

    // One version before launch: neither an older nor a newer one is read.
    for version in [1, 3] {
        let mut other = valid_v2();
        other["schema_version"] = json!(version);
        let read = serde_json::from_value::<VectorTileRuntimeManifestResponse>(other);
        assert!(
            !read.is_ok_and(|manifest| manifest.validate().is_ok()),
            "{version}"
        );
    }

    let mut invalid = valid_v2();
    invalid["publication_units"] = json!({});
    let read = serde_json::from_value::<VectorTileRuntimeManifestResponse>(invalid);
    assert!(!read.is_ok_and(|manifest| manifest.validate().is_ok()));
    Ok(())
}

#[test]
fn dto_validation_is_available_before_endpoint_publish() -> Result<(), String> {
    let value: VectorTileRuntimeManifestResponse =
        serde_json::from_value(valid_v2()).map_err(|error| error.to_string())?;
    value.validate()?;
    Ok(())
}
