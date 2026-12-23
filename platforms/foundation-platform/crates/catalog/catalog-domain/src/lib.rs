//! Pure Catalog domain model.
//!
//! This crate owns canonical industrial-complex facts and subresources. It deliberately avoids
//! database, HTTP client, async runtime, and cross-platform Identity dependencies.

/// Building metadata assigned to parcels.
pub mod building;

/// Catalog domain errors.
pub mod errors;

/// Industrial complex aggregate.
pub mod industrial_complex;

/// Polygon edits held until the next bake folds them into the tiles.
pub mod map_edit;

/// Manufacturer metadata assigned to parcels.
pub mod manufacturer;

/// An operator's run_now of an AWS lane and the rule its reason meets.
pub mod operator_action;

/// Request identity for keyed Catalog publication mutations.
pub mod mutation_idempotency;

/// Parcel aggregate.
pub mod parcel;

/// Checking one person against the 부동산중개업 roster.
pub mod real_estate_broker;

/// Reference-date official prices for registered units.
pub mod unit_official_price;

/// Effective-dated membership of a parcel in an industrial complex.
pub mod parcel_complex_membership;

/// Source lineage for imported facts.
pub mod source_record;

/// Static vector tile manifest model.
pub mod vector_tile;

/// Single-source v2 spatial serving publication model.
pub mod serving_publication;

pub use building::{building_id_for_register_pk, building_unit_id_for_register_pk, Building};
pub use errors::CatalogError;
pub use industrial_complex::{
    ComplexMutation, IndustrialComplex, IndustrialComplexDevelopmentStage, IndustrialComplexKind,
    IndustrialComplexLotSalesStatus, IndustrialComplexStatus,
    ParseIndustrialComplexDevelopmentStageError, ParseIndustrialComplexKindError,
    ParseIndustrialComplexLotSalesStatusError, ParseIndustrialComplexStatusError,
};
pub use manufacturer::Manufacturer;
pub use map_edit::{check_unit_takes_edits, MapEditError, MapEditGeometry, MapEditOperation};
pub use mutation_idempotency::{
    CatalogMutationKind, RequestFingerprint, RequestFingerprintBuilder,
    CATALOG_MUTATION_FINGERPRINT_SCHEMA_VERSION,
};
pub use parcel::{parcel_id_for_pnu, Parcel, ParcelKind, ParcelKindEdit, ParseParcelKindError};
pub use parcel_complex_membership::MembershipAssertedBy;
pub use serving_publication::{
    is_publication_unit_key, static_file_asset_id_for_build, static_release_id_for_build,
    static_release_martin_source_id, static_release_pmtiles_object_key, validate_build_promotion,
    validate_build_result_report, validate_build_snapshot_binding, validate_serving_transition,
    ActiveTileSource, BuildEvidenceDigest, CanonicalIcebergSnapshotId, DynamicPostgisSource,
    FeatureIdProperty, ManifestGeneration, PmtilesChecksum, PublicationUnit, RuntimeTileLayer,
    RuntimeTileLineage, RuntimeTilesUrlTemplate, ServingGeneration, ServingSelection,
    ServingSourceKind, StaticPmtilesSource, ValidatedPmtilesArtifact, VectorTileBuildKind,
    VectorTileBuildOutcome, VectorTileBuildPromotionInput, VectorTileBuildPromotionVerdict,
    VectorTileBuildStatus, VectorTileRuntimeManifest, STATIC_RELEASE_OBJECT_ROOT,
    TILE_PATCH_PATH_SEGMENT_PREFIX,
};
pub use source_record::SourceRecord;
pub use unit_official_price::{UnitOfficialPrice, UnitOfficialPriceRow};
pub use vector_tile::{
    vector_tile_feature_filter_properties, TilesUrlTemplate, TilesUrlTemplateError,
    VectorTileArtifact, VectorTileLineage, ZoomRange, ZoomRangeError,
};
