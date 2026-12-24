//! Pure deterministic Normalization rules and semantic contracts.
//!
//! This crate owns source-value interpretation and semantic impact decisions. It deliberately has
//! no Catalog, Lakehouse, Collection, database, HTTP, or model-runtime dependency.

/// Building-register floor interpretation and entity-context resolution.
pub mod building_register_floor;

/// Building-register unit interpretation.
pub mod building_register_unit;

/// Entity-impact detection from semantic metadata.
pub mod semantic_entity_impact;

/// Conservative normalized unit designation frozen by golden vectors.
pub mod unit_designation_normalization;

/// Semantic metadata for source fields and consistency domains.
pub mod semantic_metadata;

pub use building_register_floor::{
    building_register_floor_evidence_numbers, building_register_floor_label_is_attic,
    normalize_building_register_floor, resolve_building_floors, BuildingFloorCounts,
    BuildingRegisterFloorKind, BuildingRegisterFloorNormalizationReason,
    BuildingRegisterFloorNormalizationStatus, FloorRowEvidence, NormalizedBuildingRegisterFloor,
    RawBuildingRegisterFloor,
};
pub use building_register_unit::{
    building_register_unit_designation, normalize_building_register_unit,
    BuildingRegisterUnitReason, BuildingRegisterUnitStatus, NormalizedBuildingRegisterUnit,
    RawBuildingRegisterUnit,
};
pub use semantic_entity_impact::{detect_entity_impacts, DetectedEntityImpact};
pub use semantic_metadata::{
    entity_impact_mappings_for_source, field_semantic_mappings_for_source, ConsistencyDomainId,
    EntityImpactMapping, EntityTypeId, FieldSemanticMapping, SemanticConceptId, SourceFieldRef,
};
pub use unit_designation_normalization::normalized_unit_designation;
