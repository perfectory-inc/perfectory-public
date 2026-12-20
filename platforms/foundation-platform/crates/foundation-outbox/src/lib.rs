//! Outbox publishing primitives for foundation-platform.
//!
//! The crate polls the Catalog outbox table and publishes events through
//! pluggable broadcaster adapters. The tile release writes the vector tile
//! runtime manifest to object storage through [`vector_tile_manifest`].

#![deny(missing_docs)]

/// Event envelope and broadcaster abstractions.
pub mod broadcaster;
/// Runtime configuration for outbox polling.
pub mod config;
/// Error types returned by publisher adapters and workers.
pub mod errors;
/// Lakehouse lineage event HTTP publisher.
pub mod lineage;
/// Object storage adapters used by Catalog runtime artifact publishing.
pub mod object_storage;
/// Writing the active v2 runtime manifest for the tile edge.
pub mod vector_tile_manifest;
/// HTTP webhook broadcaster for outbox fan-out.
pub mod webhook;
/// Database outbox polling worker.
pub mod worker;

pub use broadcaster::{EventBroadcaster, EventEnvelope, LoggingBroadcaster};
pub use config::PublisherConfig;
pub use errors::PublishError;
pub use lineage::LakehouseLineagePublisher;
pub use object_storage::{
    EvidenceByteReader, FileObjectStorage, LoggingObjectStorage, ObjectStorageService,
    ObjectStorageStreamingService, R2ObjectStorage,
};
pub use webhook::WebhookBroadcaster;
pub use worker::{OutboxScope, OutboxWorker};

/// The type of the event the listing service writes every version with to its outbox (`OutboxScope::Listing`).
pub const LISTING_VERSION_APPENDED: &str = "listing.version.appended.v1";

/// The type of the event the listing service writes a report's decision with to its outbox (`OutboxScope::Listing`).
pub const LISTING_REPORT_DECIDED: &str = "listing_report.decided.v1";
