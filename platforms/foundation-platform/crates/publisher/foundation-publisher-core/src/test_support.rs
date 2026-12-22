//! What the publisher's tests share: the embedded migrations.

/// The platform's migrations, embedded once for every test that stands up a disposable
/// database: each embedding site is a compile-time file read the build-coupling guard counts.
pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../../migrations");
