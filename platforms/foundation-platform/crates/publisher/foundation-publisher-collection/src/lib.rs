#![allow(
    clippy::nursery,
    clippy::pedantic,
    clippy::print_stderr,
    clippy::print_stdout,
    clippy::result_large_err,
    clippy::too_many_arguments,
    clippy::type_complexity,
    // These modules lived inside the publisher executable, where nothing was public API; they keep
    // that lint posture across the move. Documenting the public surface is per-lane
    // follow-up work, not part of a behaviour-preserving move.
    missing_docs
)]
#![cfg_attr(
    test,
    allow(
        clippy::err_expect,
        clippy::expect_used,
        clippy::panic,
        clippy::unwrap_used
    )
)]

//! The outbox-publisher national collection lane.
//!
//! Bronze collection from the public providers (VWorld, HUB, MOLIT real transactions, public data
//! APIs): plans, ledgers, page and bulk ingest, rate control, provider acquisition and Bronze
//! catalog recovery. It depends on `foundation-publisher-core` and on no other lane.

use foundation_publisher_core::public_data_control_support;

// The Bronze landing is the collection engine's; the sources that have not moved there reach it by these names.
#[cfg(any(test, feature = "test-fixtures"))]
pub use collect::recording_ledger;
pub use collect::{
    bronze_file_landing, bronze_line_objects, bronze_object_members, bronze_object_storage,
    bulk_streaming_bronze, content_spool,
};

pub mod bronze_schema_profile;
/// One hub.go.kr bulk collection job (an endpoint's own_job) in one command: plan, ingest, members.
pub mod building_hub_bulk_collect;
pub mod building_hub_bulk_collection_plan;
pub mod building_hub_bulk_ingest;
#[cfg(test)]
mod old_vworld;
pub mod page_collector;
pub mod provider_acquisition_import;
pub mod vworld_cadastral_silver_shard_export;
