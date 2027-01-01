//! Pure deterministic Normalization rules.
//!
//! This crate owns source-value interpretation. It deliberately has no Catalog, Lakehouse, Collection, database, HTTP, or model-runtime dependency.

/// Building-register floor interpretation and entity-context resolution.
pub mod building_register_floor;

/// Building-register unit interpretation.
pub mod building_register_unit;

/// Conservative normalized unit designation frozen by golden vectors.
pub mod unit_designation_normalization;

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
pub use unit_designation_normalization::normalized_unit_designation;
