//! Raw-data collection domain contracts and invariants.

/// Bronze ingestion metadata and object-key contracts.
pub mod bronze;

/// 법원경매정보 collection rules that hold without I/O (root ADR-0289, ADR-0290).
pub mod court_auction;

/// Collection domain errors shared by application ports and adapters.
pub mod errors;

/// Provider operation to canonical dataset-slug mappings.
pub mod operation_dataset_slug;

/// Provider-side acquisition jobs for non-plain-HTTP sources.
pub mod provider_acquisition;

/// The run stamp a Bronze leaf may not carry (root ADR-0626 G5).
pub mod run_stamp;

/// Canonical Collection source-slug generator.
pub mod source_slug;

/// `VWorld` cadastral feature reconciliation rules.
pub mod vworld_cadastral;

pub use bronze::{
    bronze_content_object_key_checksum, build_bronze_content_object_key, build_bronze_object_key,
    validate_bronze_object_key_contract, BronzeObject, BronzeObjectKeyError, BronzeObjectKeyParts,
    BronzeSnapshotMetadataError, IngestionRun, IngestionRunStatus, IngestionTrigger,
    ParseIngestionRunStatusError, ParseIngestionTriggerError, ParseSchemaObservedTypeError,
    ParseSourceAuthKindError, ParseSourcePayloadFormatError, SchemaObservedType, SchemaProfile,
    SnapshotBasis, SnapshotGranularity, SourceAuthKind, SourceCatalogEntry, SourcePayloadFormat,
    BRONZE_CONTENT_KEY_SEPARATOR,
};
pub use errors::CollectionError;
pub use operation_dataset_slug::{
    building_register_dataset_slug, canonical_page_size, file_data_dataset_slug,
    lh_land_notice_dataset_slug, onbid_dataset_slug, open_api_snapshot_dataset_slug,
    operation_collapses_into_slug, real_transaction_dataset_slug, standard_code_dataset_slug,
    vworld_ned_dataset_slug,
};
pub use provider_acquisition::{
    ProviderAcquisitionError, ProviderAcquisitionEvidence, ProviderAcquisitionJob,
    ProviderAcquisitionMethod, ProviderAcquisitionResource,
};
pub use run_stamp::run_stamp_range;
pub use source_slug::{
    assert_canonical_source_slug, former_source_slugs, is_canonical_source_slug, provider_id,
    provider_registry_error, providers, renamed_source_slugs, source_slug, Provider,
    SourceSlugError,
};
pub use vworld_cadastral::{
    dedupe_vworld_cadastral_features_by_pnu, VWorldCadastralDedupedFeature,
    VWorldCadastralFeatureDedupeAccumulator, VWorldCadastralFeatureDedupeReport,
    VWorldCadastralFeatureError,
};
