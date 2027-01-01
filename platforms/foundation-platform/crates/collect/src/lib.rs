#![allow(
    clippy::nursery,
    clippy::pedantic,
    clippy::print_stderr,
    clippy::print_stdout,
    clippy::result_large_err,
    clippy::too_many_arguments,
    clippy::type_complexity,
    // These modules lived inside the publisher executable, where nothing was public API.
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
//! recur are written once ([`mode`]). [`run`] plans, fetches and reports; [`bronze`] is the one way in, [`received`] writes
//! down what came, and [`seen`] is what a run knows of it.

use foundation_publisher_core::runtime_environment;

mod body_retry;
pub mod bronze;
pub mod bronze_line_objects;
pub mod bronze_object_members;
pub mod bronze_object_storage;
pub mod complex_profile;
pub mod content_spool;
pub mod data_go_kr;
pub mod decided;
mod html;
pub mod http;
pub mod lane;
pub mod media_store;
pub mod mode;
pub mod put;
pub mod received;
pub mod run;
pub mod seen;
pub mod source;
pub mod sources;
pub mod spec;
