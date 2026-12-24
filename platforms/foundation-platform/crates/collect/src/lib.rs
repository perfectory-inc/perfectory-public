#![allow(
    clippy::nursery,
    clippy::pedantic,
    clippy::print_stderr,
    clippy::print_stdout,
    clippy::result_large_err,
    clippy::too_many_arguments,
    clippy::type_complexity,
    // The posture of foundation-publisher-collection, whose Bronze landing moved here.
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

//! The collection engine: from a provider to Bronze, the same way for every source.
//!
//! A source is its description (`datasets/sources/<source>/source.yaml`, read by [`spec`]) and only the code no other
//! source needs ([`sources`]). What it plans, fetches and calls whole is a [`source::Source`], and the shapes that
//! recur are written once ([`mode`]). [`run`] plans, fetches and reports; [`seen`] remembers what was received, and
//! [`bronze`] is the one way in.

use foundation_publisher_core::runtime_environment;

mod body_retry;
pub mod bronze;
pub mod bronze_file_landing;
pub mod bronze_line_objects;
pub mod bronze_object_members;
pub mod bronze_object_storage;
pub mod bulk_streaming_bronze;
pub mod content_spool;
pub mod data_go_kr;
pub mod http;
pub mod lane;
pub mod media_store;
pub mod mode;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod recording_ledger;
pub mod run;
pub mod seen;
pub mod source;
pub mod sources;
pub mod spec;
pub mod vworld_credentials;

#[cfg(test)]
mod old_dong;
#[cfg(test)]
mod old_hub;
#[cfg(test)]
mod old_rtms;
#[cfg(test)]
mod old_vworld;
