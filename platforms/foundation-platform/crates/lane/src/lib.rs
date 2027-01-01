#![allow(
    clippy::nursery,
    clippy::pedantic,
    clippy::print_stderr,
    clippy::print_stdout,
    clippy::result_large_err,
    clippy::too_many_arguments,
    clippy::type_complexity,
    // Written as modules of an executable, where nothing was public API.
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

//! What a lane's command reports and reads: its outcome and gates (Dagster Pipes), its code version, its settings
//! and the ledger's pool. It knows no lane.

pub mod acceptance_gates;
pub mod building_link_evidence;
pub mod code_change;
pub mod compose_labels;
pub mod free_space;
pub mod industrial_complex_gold_profile_store;
pub mod json_values;
pub mod ledger_pool;
pub mod legal_dong_table;
pub mod pipes;
pub mod provider_outcome;
pub mod public_data_control_support;
pub mod refusal;
pub mod runtime_environment;
pub mod serving_edition;
pub mod serving_store;
pub mod wkb_polygons;
