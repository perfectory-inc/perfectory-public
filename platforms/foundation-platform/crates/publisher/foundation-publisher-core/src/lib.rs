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

//! What every outbox-publisher lane shares.
//!
//! Control-plane support, the R2 key layout, the gateway contracts, handoff manifests, lakehouse
//! snapshot scans, the Gold profile store and building link evidence. This crate depends on no lane;
//! a module two lanes need comes down here.

pub mod acceptance_gates;
pub mod building_link_evidence;
pub mod by_pnu_gateway_contract;
pub mod code_change;
pub mod compose_labels;
pub mod free_space;
// Generated from the schema registry, laid out by its generator (scripts/schema_registry.py).
#[rustfmt::skip]
pub mod host_document_schemas;
pub mod industrial_complex_gold_profile_store;
pub mod json_values;
pub mod lakehouse_catalog;
pub mod lakehouse_data_commit;
pub mod lakehouse_rest_catalog;
pub mod lakehouse_role;
pub mod lakehouse_snapshot_scan;
pub mod ledger_pool;
pub mod legal_dong_table;
pub mod partition_states;
pub mod pipes;
pub mod profile_gateway_contract;
pub mod provider_outcome;
pub mod public_data_control_support;
pub mod r2_layout;
pub mod refusal;
pub mod runtime_environment;
pub mod schema_registry;
pub mod serving_edition;
pub mod serving_store;
pub mod source_editions;
pub mod table_release;
pub mod wkb_polygons;
