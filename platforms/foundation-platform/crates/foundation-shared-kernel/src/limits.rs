//! How long a public service lets a request wait, inner waits ending before outer ones.
//!
//! The whole ladder, from the database to the browser, is `orchestration/tests/test_aws_request_limits.py`.

use std::time::Duration;

/// A request's wait for one of the pool's connections.
///
/// The statement's own limit is its login's role (`infra/aws/*-bootstrap.sql`).
pub const DB_CONNECTION: Duration = Duration::from_secs(3);

/// A request that asks our own stores only.
pub const REQUEST: Duration = Duration::from_secs(9);

/// A request that also waits for somebody else.
///
/// The identity agency, the tax office, Zitadel, Textract or an object store's copy.
pub const LONG_REQUEST: Duration = Duration::from_secs(20);
