//! Shared Catalog unit-of-work doubles for application use-case tests.
//!
//! `CatalogUnitOfWork` has several required methods, so a per-file double meant writing the same
//! stubs in every test binary. One definition lives here instead, and it grows with the trait rather
//! than once per test file.
//!
//! Every required method returns an error naming itself. A test that reaches a method it did not
//! intend to exercise fails instead of quietly passing on a default value.

// Each test binary uses a subset of these doubles and accessors. `mod common` is private in each
// binary, so anything that binary does not touch reads as dead code even though another binary
// depends on it.
#![allow(dead_code)]

use std::collections::BTreeMap;
use std::sync::Mutex;

use async_trait::async_trait;
use catalog_application::ports::{
    CatalogUnitOfWork, PromoteTileLayerStaticCommand, RecordVectorTileBuildResultCommand,
    StartStaticReleaseReaddressCommand, UpsertIndustrialComplexCommand,
};
use catalog_domain::{
    static_release_martin_source_id, static_release_pmtiles_object_key, ActiveTileSource,
    CatalogError, FeatureIdProperty, ManifestGeneration, PublicationUnit, RuntimeTileLayer,
    RuntimeTileLineage, ServingGeneration, StaticPmtilesSource, VectorTileRuntimeManifest,
};
use foundation_shared_kernel::ids::{
    FileAssetId, SourceRecordId, VectorTileBuildJobId, VectorTileDataRevisionId,
    VectorTileReleaseId, VectorTileRuntimeManifestId,
};
use uuid::Uuid;

/// An error naming the method a test reached but did not mean to.
pub fn unused(method: &str) -> CatalogError {
    CatalogError::Infrastructure(format!("{method} is not exercised by this test"))
}

fn poisoned<T>(_error: T) -> CatalogError {
    CatalogError::Infrastructure("recording mutex poisoned".to_owned())
}

/// Unit of work that records the v2 publication commands it is handed.
#[derive(Default)]
pub struct RecordingUnitOfWork {
    started_readdresses: Mutex<Vec<StartStaticReleaseReaddressCommand>>,
    recorded_results: Mutex<Vec<RecordVectorTileBuildResultCommand>>,
    static_promotions: Mutex<Vec<PromoteTileLayerStaticCommand>>,
}

impl RecordingUnitOfWork {
    /// Address corrections started, in order.
    pub fn started_readdresses(
        &self,
    ) -> Result<Vec<StartStaticReleaseReaddressCommand>, CatalogError> {
        Ok(self.started_readdresses.lock().map_err(poisoned)?.clone())
    }

    /// Build results received, in order.
    pub fn recorded_results(
        &self,
    ) -> Result<Vec<RecordVectorTileBuildResultCommand>, CatalogError> {
        Ok(self.recorded_results.lock().map_err(poisoned)?.clone())
    }

    /// Static promotions received, in order.
    pub fn static_promotions(&self) -> Result<Vec<PromoteTileLayerStaticCommand>, CatalogError> {
        Ok(self.static_promotions.lock().map_err(poisoned)?.clone())
    }
}

/// Unit of work that implements only the required methods, inheriting every v2 default.
///
/// Its purpose is to prove those defaults are errors: a double that inherited a silent success
/// would report a publication that never happened.
pub struct SilentUnitOfWork;

/// Builds the manifest a real transaction would publish for a static promotion.
///
/// The Martin source name and the object key are derived, not taken from the command, exactly as the
/// transaction will derive them — so a promotion the use case let through with a mismatched URL
/// template fails the domain validator here instead of being asserted away.
fn promoted_manifest(
    command: &PromoteTileLayerStaticCommand,
) -> Result<VectorTileRuntimeManifest, CatalogError> {
    let invalid = CatalogError::InvalidVectorTileRuntimeManifest;
    let release_id = VectorTileReleaseId::new(Uuid::now_v7());
    let martin_source_id = static_release_martin_source_id(&command.unit_key, release_id);
    let unit = PublicationUnit {
        data_revision: VectorTileDataRevisionId::new(Uuid::now_v7()),
        serving_generation: ServingGeneration::new(command.expected_serving_generation.value() + 1)
            .map_err(invalid)?,
        active_release_id: release_id,
        canonical_iceberg_snapshot_id: catalog_domain::CanonicalIcebergSnapshotId::new(
            "70000000000000001".to_owned(),
        )
        .map_err(invalid)?,
        source: ActiveTileSource::StaticPmtiles(StaticPmtilesSource {
            martin_source_id: martin_source_id.clone(),
            tiles_url_template: catalog_domain::RuntimeTilesUrlTemplate::new(format!(
                "https://tiles.example.test/{martin_source_id}/{{z}}/{{x}}/{{y}}"
            ))
            .map_err(invalid)?,
            pmtiles_object_key: static_release_pmtiles_object_key(&command.unit_key, release_id),
            pmtiles_file_asset_id: FileAssetId::new(Uuid::now_v7()),
            pmtiles_sha256: "e".repeat(64),
            pmtiles_bytes: 987_654_321,
        }),
        layers: BTreeMap::from([("parcels".to_owned(), promoted_layer()?)]),
        lineage: RuntimeTileLineage {
            source_record_id: SourceRecordId::new(Uuid::now_v7()),
            source_file_asset_ids: vec![FileAssetId::new(Uuid::now_v7())],
        },
    };
    let manifest = VectorTileRuntimeManifest {
        schema_version: 2,
        current_version: VectorTileRuntimeManifestId::new(Uuid::now_v7()),
        manifest_generation: ManifestGeneration::new(2).map_err(invalid)?,
        published_at: chrono::Utc::now(),
        publication_units: BTreeMap::from([(command.unit_key.clone(), unit)]),
    };
    manifest.validate().map_err(invalid)?;
    Ok(manifest)
}

fn promoted_layer() -> Result<RuntimeTileLayer, CatalogError> {
    Ok(RuntimeTileLayer {
        source_layer: "parcels".to_owned(),
        feature_id_property: FeatureIdProperty::new("pnu".to_owned())
            .map_err(CatalogError::InvalidVectorTileRuntimeManifest)?,
        tile_min_zoom: 8,
        tile_max_zoom: 16,
        render_min_zoom: 10,
        render_max_zoom: 22,
        feature_filter_properties: BTreeMap::new(),
    })
}

/// Implements `CatalogUnitOfWork` for one double: the required methods as self-naming errors, plus
/// whatever methods the caller supplies.
///
/// A macro rather than a shared base type because Rust traits have no inheritance. The macro has to
/// generate the whole `impl` including `#[async_trait]`: an invocation *inside* an already-attributed
/// impl block expands after `async_trait` has rewritten its neighbours, leaving raw `async fn` in a
/// desugared impl and seven `E0195` lifetime mismatches.
macro_rules! catalog_unit_of_work_double {
    ($double:ty { $($overrides:tt)* }) => {
#[async_trait]
impl CatalogUnitOfWork for $double {
        async fn upsert_complexes_by_official_code(
            &self,
            _commands: &[UpsertIndustrialComplexCommand],
        ) -> Result<
            Vec<catalog_application::ports::UpsertIndustrialComplexOutcome>,
            CatalogError,
        > {
            Err(unused("upsert_complexes_by_official_code"))
        }


        $($overrides)*
}
    };
}

catalog_unit_of_work_double!(RecordingUnitOfWork {
    async fn start_static_release_readdress(
        &self,
        command: StartStaticReleaseReaddressCommand,
    ) -> Result<VectorTileBuildJobId, CatalogError> {
        self.started_readdresses
            .lock()
            .map_err(poisoned)?
            .push(command);
        Ok(VectorTileBuildJobId::new(Uuid::now_v7()))
    }

    async fn record_vector_tile_build_result(
        &self,
        command: RecordVectorTileBuildResultCommand,
    ) -> Result<(), CatalogError> {
        self.recorded_results
            .lock()
            .map_err(poisoned)?
            .push(command);
        Ok(())
    }

    async fn promote_tile_layer_static(
        &self,
        command: PromoteTileLayerStaticCommand,
    ) -> Result<VectorTileRuntimeManifest, CatalogError> {
        self.static_promotions
            .lock()
            .map_err(poisoned)?
            .push(command.clone());
        promoted_manifest(&command)
    }
});

// No overrides: the v2 methods keep the trait's default error, which is the thing under test.
catalog_unit_of_work_double!(SilentUnitOfWork {});
