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

//! The Iceberg tables: the catalog, a snapshot's rows, and the commits that write them.

pub mod catalog;
pub mod data_commit;
pub mod partition_states;
pub mod rest_catalog;
pub mod role;
pub mod snapshot_scan;
pub mod source_editions;
