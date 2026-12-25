//! Collection application use cases and outbound ports.
//!
//! This crate owns Bronze commit/recovery and provider collection planning. It deliberately has no
//! dependency on Catalog packages; infrastructure adapters implement the ports declared here.

#![deny(missing_docs)]

/// Single-seam Bronze commit boundary.
pub mod bronze_committer;
/// Asking 법원경매정보 through a pool of browser sessions until it answers.
pub mod court_auction_asking;
/// Outbound ports implemented by Collection infrastructure.
pub mod ports;
/// Generic planning helpers for immutable public-data bulk files.
pub mod public_data_bulk_plan;

pub use bronze_committer::{
    BronzeCommitError, BronzeCommitOutcome, BronzeCommitter, BronzePayload, BronzeRawObjectWriter,
    BronzeStorageError, BronzeStreamingRawObjectWriter, BronzeStreamingWriteOutcome,
    BronzeStreamingWriteRequest, BronzeWriteMode, BronzeWriteOutcome, BronzeWriteRequest,
    PlannedBronzeObject, PlannedStreamingBronzeObject, StreamedObjectRehash,
    StreamingBronzeCommitOutcome, StreamingBronzeRecord,
};
pub use court_auction_asking::{
    ask, AskCounts, AskRules, AskTally, Asked, CourtAuctionSessions, PaceGate, PacePermit,
    SessionRecord, SessionTicket, SiteMethod, SiteReply, SiteRequest, TransportError,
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
