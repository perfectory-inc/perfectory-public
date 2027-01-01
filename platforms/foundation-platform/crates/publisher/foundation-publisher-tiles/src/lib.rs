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

//! The outbox-publisher tile and static-release lane.
//!
//! The lakehouse tile bake, static-release readdressing and the tile derivative object storage they
//! share. The publisher executable parses the commands and calls `run` here;
//! this crate depends on the base crates and on no other lane.

// The shared modules keep their `crate::` paths in this lane.
use object_store::r2_layout;

pub mod lakehouse_tile_bake;
pub mod static_release_readdress;
mod static_release_url;
pub mod tile_derivative_object_storage;
pub mod vector_tile_manifest;
