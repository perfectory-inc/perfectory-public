//! Lakehouse application use cases and outbound ports.

#![deny(missing_docs)]

/// Silver normalization helpers for official building-register floor rows.
pub mod building_register_floor_silver_plan;

pub mod building_register_basis;
/// Building-register main title parsing for floor-count and building-link witnesses.
pub mod building_register_row_identity;
pub mod building_register_title;

/// Silver normalization helpers for official building-register unit-area rows.
pub mod building_register_title_silver_plan;
pub mod building_register_unit_area_silver_plan;

/// Silver normalization helpers for official building-register unit rows.
pub mod building_register_unit_silver_plan;

/// Use case for building canonical industrial-complex Silver handoff JSONL.
pub mod build_industrial_complex_silver_handoff;

/// Derivation of the injected address resolution for the industrial-complex producer.
pub mod industrial_complex_address_resolution_plan;

/// Silver normalization helpers for industrial-complex boundary rows.
pub mod industrial_complex_boundary_silver_plan;

/// Bronze JSONL normalization helpers for the industrial-complex profile source.
pub mod industrial_complex_bronze_raw_plan;

/// Where an industrial complex sits in ILIS's tree: its level and its parent.
pub mod industrial_complex_hierarchy_plan;

/// Silver handoff helpers for canonical industrial-complex rows.
pub mod industrial_complex_silver_plan;

/// Outbound ports implemented by Lakehouse infrastructure.
pub mod ports;

/// Polygonal geometry primitives shared by the Silver boundary normalizers.
pub mod polygonal_geometry;

/// Use case for selecting validated Lakehouse batch promotion candidates.
pub mod get_lakehouse_promotion_candidate;

/// Industrial-complex Gold pointer publication.
pub mod publish_industrial_complex_gold_pointer;

/// Use case for recording validated Lakehouse batch run summaries.
pub mod record_lakehouse_batch_run;

/// Governed Registry artifact registration.
pub mod register_lakehouse_object_artifact;

/// Silver normalization helpers for `VWorld` cadastral parcel-boundary rows.
pub mod vworld_cadastral_silver_plan;

pub use build_industrial_complex_silver_handoff::{
    BuildIndustrialComplexSilverHandoff, BuildIndustrialComplexSilverHandoffInput,
};
pub use building_register_basis::{BuildingRegisterBasisIndex, BuildingRegisterUnitParent};
pub use building_register_floor_silver_plan::{
    build_building_register_floor_entity_context_pack_input,
    build_building_register_floor_normalization_proposal_input,
    build_building_register_floor_silver_handoff,
    build_building_register_floor_silver_handoff_from_public_data_bronze_json,
    build_building_register_floor_silver_outputs_from_public_data_bronze_json,
    normalize_building_register_floor_silver_rows,
    normalize_building_register_floor_silver_rows_from_public_data_bronze_json,
    normalize_building_register_floor_silver_rows_with_title_counts,
    parse_building_register_floor_source_row_from_hub_bulk_text_line,
    parse_building_register_floor_source_rows_from_public_data_json,
    write_building_register_floor_entity_context_pack_line,
    BuildingRegisterFloorEntityContextPackInput, BuildingRegisterFloorNormalizationProposalInput,
    BuildingRegisterFloorSilverHandoff, BuildingRegisterFloorSilverOutputs,
    BuildingRegisterFloorSilverPlanError, BuildingRegisterFloorSilverRow,
    BuildingRegisterFloorSilverRowsInput, BuildingRegisterFloorSourceRow,
    PublicDataBuildingRegisterFloorBronzeJsonInput,
};
pub use building_register_title::{
    parse_building_title_building_link_from_hub_bulk_text_line,
    parse_building_title_floor_counts_from_hub_bulk_text_line, BuildingLink, BuildingTitleKeyIndex,
};
pub use building_register_unit_area_silver_plan::{
    building_register_unit_area_silver_part_row_to_jsonl,
    building_register_unit_area_silver_row_to_jsonl,
    normalize_building_register_unit_area_silver_rows,
    parse_building_register_unit_area_source_row_from_hub_bulk_text_line,
    parse_building_register_unit_area_source_row_from_hub_bulk_text_line_via, unit_area_key_rank,
    BuildingRegisterUnitAreaSilverRow, BuildingRegisterUnitAreaSilverRowsInput,
    BuildingRegisterUnitAreaSourceRow,
};
pub use building_register_unit_silver_plan::{
    apply_building_register_unit_silver_overrides,
    building_register_unit_silver_override_from_application_snapshot,
    building_register_unit_silver_row_to_jsonl, normalize_building_register_unit_silver_rows,
    normalize_building_register_unit_silver_rows_with_parent_keys,
    parse_building_register_unit_source_row_from_hub_bulk_text_line,
    parse_building_register_unit_source_row_from_hub_bulk_text_line_via, unit_key_rank,
    BuildingRegisterUnitSilverOverride, BuildingRegisterUnitSilverOverrideIndex,
    BuildingRegisterUnitSilverPlanError, BuildingRegisterUnitSilverRow,
    BuildingRegisterUnitSilverRowsInput, BuildingRegisterUnitSourceRow,
};
pub use industrial_complex_address_resolution_plan::{
    resolve_industrial_complex_addresses, IndustrialComplexAddressResolution,
    IndustrialComplexAddressResolutionError, IndustrialComplexAddressResolutionInput,
    MissingAdministrativeCodeReason, ResolutionTier, ResolvedAdministrativeCode,
    ResolvedComplexAddress, SourceComplexRecord, SourceNoticeRecord, UnresolvedComplex,
    UnresolvedReason, NOTICE_DATASET_SLUG_SUFFIX,
};
pub use industrial_complex_boundary_silver_plan::{
    build_industrial_complex_boundary_silver_handoff,
    industrial_complex_boundary_transport_columns,
    normalize_industrial_complex_boundary_silver_rows, IndustrialComplexBoundarySilverHandoff,
    IndustrialComplexBoundarySilverPlanError, IndustrialComplexBoundarySilverRow,
    IndustrialComplexBoundarySilverRowsInput, IndustrialComplexBoundarySource,
    BOUNDARY_KIND_OFFICIAL, INDUSTRIAL_COMPLEX_BOUNDARY_SRID,
};
pub use industrial_complex_bronze_raw_plan::{
    industrial_complex_bronze_raw_row_to_jsonl, industrial_complex_labels_measured_for,
    normalize_industrial_complex_bronze_raw_rows, IndustrialComplexAddress,
    IndustrialComplexAddressBook, IndustrialComplexAddressGranularity,
    IndustrialComplexBronzeRawPlanError, IndustrialComplexBronzeRawRow,
    IndustrialComplexBronzeRawRowsInput, IndustrialComplexBronzeSourceRecord,
    INDUSTRIAL_COMPLEX_LABELS_MEASURED_SNAPSHOT_PERIOD,
};
pub use industrial_complex_hierarchy_plan::{
    resolve_complex_hierarchy, ComplexHierarchy, ParentMethod, SourceHierarchyRecord,
};
pub use industrial_complex_silver_plan::{
    build_industrial_complex_silver_handoff, normalize_industrial_complex_silver_rows,
    IndustrialComplexSilverHandoff, IndustrialComplexSilverPlanError, IndustrialComplexSilverRow,
    IndustrialComplexSilverRowsInput,
};

pub use get_lakehouse_promotion_candidate::GetLakehousePromotionCandidate;
pub use polygonal_geometry::{
    geometry_area, geometry_bounding_box, geometry_centroid, geometry_to_wkb, ring_winding,
    BoundingBoxAccumulator, GeoPoint, GeometryBoundingBox, LinearRing, ParsedPolygonalGeometry,
    PolygonRings, PolygonalGeometryError, RingWinding,
};
pub use publish_industrial_complex_gold_pointer::{
    PublishIndustrialComplexGoldPointer, PublishIndustrialComplexGoldPointerCommand,
    PublishIndustrialComplexGoldPointerInput,
};
pub use record_lakehouse_batch_run::{RecordLakehouseBatchRun, RecordLakehouseBatchRunInput};
pub use register_lakehouse_object_artifact::{
    RegisterLakehouseObjectArtifact, RegisterLakehouseObjectArtifactCommand,
    RegisterLakehouseObjectArtifactInput, RegisterLakehouseObjectArtifactReceipt,
};
pub use vworld_cadastral_silver_plan::{
    build_vworld_cadastral_silver_parcel_boundary_handoff,
    normalize_vworld_cadastral_silver_parcel_boundary_rows, parse_geojson_polygonal_geometry,
    VWorldCadastralSilverParcelBoundaryHandoff, VWorldCadastralSilverParcelBoundaryRow,
    VWorldCadastralSilverParcelBoundaryRowsInput, VWorldCadastralSilverPlanError,
};
