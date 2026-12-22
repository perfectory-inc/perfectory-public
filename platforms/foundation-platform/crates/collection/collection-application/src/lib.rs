//! Collection application use cases and outbound ports.
//!
//! This crate owns Bronze commit/recovery and provider collection planning. It deliberately has no
//! dependency on Catalog packages; infrastructure adapters implement the ports declared here.

#![deny(missing_docs)]

/// Single-seam Bronze commit boundary.
pub mod bronze_committer;
/// Planning helpers for catalog-driven `hub.go.kr` bulk collection.
pub mod building_hub_bulk_collection_plan;
/// Asking 법원경매정보 through a pool of browser sessions until it answers.
pub mod court_auction_asking;
/// Planning helpers for ILIS industrial-complex Bronze ingestion pages.
pub mod ilis_industrial_complex_bronze_plan;
/// Outbound ports implemented by Collection infrastructure.
pub mod ports;
/// Landing-key contract for provider acquisition workers.
pub mod provider_acquisition_landing;
/// Planning helpers for provider acquisition jobs.
pub mod provider_acquisition_plan;
/// Generic planning helpers for JSON public-data Bronze ingestion pages.
pub mod public_data_bronze_plan;
/// Generic planning helpers for immutable public-data bulk files.
pub mod public_data_bulk_plan;
/// Planning helpers for `rt.molit.go.kr` real-transaction CSV export Bronze files.
pub mod rt_molit_real_transaction_export_plan;
/// Planning helpers for `VWorld` provider dataset-file collection.
pub mod vworld_dataset_collection_plan;

pub use bronze_committer::{
    BronzeCommitError, BronzeCommitOutcome, BronzeCommitter, BronzePayload, BronzeRawObjectWriter,
    BronzeStorageError, BronzeStreamingRawObjectWriter, BronzeStreamingWriteOutcome,
    BronzeStreamingWriteRequest, BronzeWriteMode, BronzeWriteOutcome, BronzeWriteRequest,
    PlannedBronzeObject, PlannedStreamingBronzeObject, PublicDataPageCommitInput,
    PublicDataPageCommitOutcome, StreamedObjectRehash, StreamingBronzeCommitOutcome,
    StreamingBronzeRecord,
};
pub use building_hub_bulk_collection_plan::{
    plan_building_hub_bulk_collection, BuildingHubBulkCollectionJob, BuildingHubBulkCollectionPlan,
    BuildingHubBulkCollectionPlanError, BuildingHubBulkEndpoint, BuildingHubBulkInventoryFile,
    BuildingHubBulkInventorySelector,
};
pub use court_auction_asking::{
    ask, AskCounts, AskRules, AskTally, Asked, CourtAuctionSessions, PaceGate, PacePermit,
    SessionRecord, SessionTicket, SiteMethod, SiteReply, SiteRequest, TransportError,
};
pub use ilis_industrial_complex_bronze_plan::{
    plan_ilis_industrial_complex_bronze_page, IlisIndustrialComplexBronzePagePlan,
    IlisIndustrialComplexBronzePagePlanInput, IlisIndustrialComplexPageRequest,
};
pub use provider_acquisition_landing::{
    provider_landing_key, ProviderLandingError, ProviderLandingObject,
};
pub use provider_acquisition_plan::{
    plan_vworld_raon_acquisition, ProviderAcquisitionPlan, ProviderBlockedVWorldFile,
};
pub use public_data_bronze_plan::{
    build_public_data_bronze_object_key, plan_public_data_bronze_page, PublicDataBronzePagePlan,
    PublicDataBronzePagePlanInput, PublicDataBronzePageRequest, PublicDataBronzePlanError,
    PublicDataFixedQueryParam, PublicDataPageRequest, PublicDataPartitionField,
    PublicDataSchemaObservation,
};
pub use public_data_bulk_plan::{
    plan_public_data_bulk_file, plan_public_data_bulk_file_metadata,
    plan_public_data_bulk_file_storage_location, public_data_bulk_file_dedupe_key,
    public_data_bulk_file_request_params, public_data_bulk_file_source_identity_key,
    public_data_bulk_file_source_partition_key, PublicDataBulkFileIdentity,
    PublicDataBulkFileMetadataInput, PublicDataBulkFileMetadataPlan, PublicDataBulkFilePlan,
    PublicDataBulkFilePlanError, PublicDataBulkFilePlanInput,
    PublicDataBulkFileSourcePartitionKeyInput, PublicDataBulkFileStorageLocationInput,
    PublicDataBulkFileStorageLocationPlan,
};
pub use rt_molit_real_transaction_export_plan::{
    plan_rt_molit_real_transaction_export, plan_rt_molit_real_transaction_export_content_addressed,
    RtMolitExportScope, RtMolitRealTransactionExportPlanError,
    RtMolitRealTransactionExportPlanInput, RtMolitRealTransactionExportRequest,
};
pub use vworld_dataset_collection_plan::{
    plan_vworld_dataset_collection, VWorldDatasetCollectionEndpoint, VWorldDatasetCollectionJob,
    VWorldDatasetCollectionPlan, VWorldDatasetCollectionPlanError, VWorldDatasetInventoryDataset,
    VWorldDatasetInventorySelector,
};
