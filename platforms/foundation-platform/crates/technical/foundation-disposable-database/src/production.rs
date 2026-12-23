//! A disposable database as the AWS rollout makes it, reached by the logins production gives its services.
//!
//! A test that connects as the administrator never meets a missing grant: the listing relay delivered nothing in
//! production while its tests passed. Here the rollout's own files (infra/aws-base/foundation-database.tf: bootstrap,
//! open, every migration as the migrator, grants, finalize) make one template database per version of those files, each
//! test copies it, and a service's code is given [`login`] as that service's role. The administrator's pool is for what
//! another service would have written and for the test's own reading.
//!
//! The one seed made once per digest of the schema and copied by each test is oxidecomputer/omicron's
//! `test-utils/src/dev/seed.rs` (at 14d89dca89).

use std::{
    future::Future,
    path::{Path, PathBuf},
    process::Command,
};

use aws_lc_rs::digest;
use sqlx::{
    migrate::Migrator, postgres::PgPoolOptions, Connection, Executor, PgConnection, PgPool,
};

use crate::{admin_options, connection_url, database_url, run_in, DisposableDatabase, TestResult};

/// Every login's password on the test server.
const PASSWORD: &str = "test-login";

/// Held while a template is made: the tests are processes of their own and share one server.
const TEMPLATE_LOCK: i64 = 0x666f_756e_6461;

/// The schema's owner, which every migration and grant runs as.
const MIGRATOR: &str = "foundation_migrator";

const BOOTSTRAP: &str = "infra/aws-base/foundation-bootstrap.sql";
/// The rollout's files, in its order; the migrations run after the third.
const FILES: [&str; 6] = [
    "infra/aws-base/role-password.sql",
    BOOTSTRAP,
    "infra/aws-base/foundation-migrate-open.sql",
    "infra/compose/grant-foundation-runtime.sql",
    "infra/aws-base/foundation-runtime-grants-aws.sql",
    "infra/compose/finalize-foundation.sql",
];

/// Runs `body` on the administrator's pool of a copy of the production database named after `label`, and drops the copy.
///
/// # Errors
///
/// As [`crate::run_in_disposable_database`], and when `psql` is missing or one of the rollout's files fails.
pub async fn run_in_production_database<T, F, Fut>(label: &str, body: F) -> TestResult<T>
where
    T: Send + 'static,
    F: FnOnce(PgPool) -> Fut + Send + 'static,
    Fut: Future<Output = TestResult<T>> + Send + 'static,
{
    let template = template().await?;
    run_in(
        DisposableDatabase::create(label, Some(&template)).await?,
        body,
    )
    .await
}

/// [`login`] to the one copy that every test calling this shares, for tests that name their own rows and need no copy
/// each. It goes with the test server.
///
/// # Errors
///
/// As [`run_in_production_database`].
pub async fn shared_login(role: &str) -> TestResult<PgPool> {
    let template = template().await?;
    let name = format!("{template}_shared");
    let mut admin = locked_admin().await?;
    if !exists(&mut admin, &name).await? {
        admin
            .execute(format!(r#"CREATE DATABASE "{name}" TEMPLATE "{template}""#).as_str())
            .await?;
    }
    admin.close().await?;
    let shared = PgPoolOptions::new().connect_lazy_with(admin_options()?.database(&name));
    login(&shared, role).await
}

/// A pool of `admin`'s database whose sessions are logged in as `role`, with the rights production gives it and no more.
///
/// # Errors
///
/// Returns an error when the role cannot log in.
pub async fn login(admin: &PgPool, role: &str) -> TestResult<PgPool> {
    let options = admin.connect_options().as_ref().clone();
    Ok(PgPoolOptions::new()
        .max_connections(5)
        .connect_with(options.username(role).password(PASSWORD))
        .await?)
}

/// The name of the template of the files as they are now, made by the first test that asks for it.
async fn template() -> TestResult<String> {
    let migrations =
        Migrator::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../migrations")).await?;
    let mut hash = digest::Context::new(&digest::SHA256);
    for file in FILES {
        hash.update(&std::fs::read(platform().join(file))?);
    }
    for migration in migrations.iter() {
        hash.update(&migration.checksum);
    }
    let mut version = [0; 8];
    version.copy_from_slice(&hash.finish().as_ref()[..8]);
    let name = format!("foundation_production_{:016x}", u64::from_be_bytes(version));

    let mut admin = locked_admin().await?;
    if !exists(&mut admin, &name).await? {
        // Renamed once whole, so a rollout that failed leaves no template behind.
        let making = format!("{name}_making");
        admin
            .execute(format!(r#"DROP DATABASE IF EXISTS "{making}" WITH (FORCE)"#).as_str())
            .await?;
        roll_out(&mut admin, &migrations, &making).await?;
        admin
            .execute(format!(r#"ALTER DATABASE "{making}" RENAME TO "{name}""#).as_str())
            .await?;
    }
    admin.close().await?;
    Ok(name)
}

/// An administrator's session that alone makes databases other tests look for; its end gives the lock back.
async fn locked_admin() -> TestResult<PgConnection> {
    let mut admin = PgConnection::connect_with(&admin_options()?).await?;
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(TEMPLATE_LOCK)
        .execute(&mut admin)
        .await?;
    Ok(admin)
}

async fn exists(admin: &mut PgConnection, database: &str) -> TestResult<bool> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM pg_database WHERE datname = $1)")
            .bind(database)
            .fetch_one(admin)
            .await?,
    )
}

/// Makes `database` with the rollout's steps (infra/aws-base/foundation-database.tf, `migrate_steps`).
async fn roll_out(admin: &mut PgConnection, migrations: &Migrator, database: &str) -> TestResult {
    // The instance's master login, which RDS makes: the grants name it.
    let master: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT FROM pg_roles WHERE rolname = 'platform_admin')")
            .fetch_one(&mut *admin)
            .await?;
    if !master {
        admin.execute("CREATE ROLE platform_admin").await?;
    }
    let [password, bootstrap, open, grants, aws_grants, finalize] = FILES;
    let options = admin_options()?;
    let as_admin = connection_url(database)?;
    psql(
        &["-d", &database_url()?, "-v", &format!("db_name={database}")],
        &[password, bootstrap],
    )?;
    psql(&["-d", &as_admin], &[open])?;

    let as_migrator = options
        .clone()
        .database(database)
        .username(MIGRATOR)
        .password(PASSWORD);
    let mut migrator = PgConnection::connect_with(&as_migrator).await?;
    migrations.run(&mut migrator).await?;
    migrator.close().await?;

    let port = options.get_port().to_string();
    let as_migrator = [
        "-h",
        options.get_host(),
        "-p",
        &port,
        "-U",
        MIGRATOR,
        "-d",
        database,
    ];
    psql(&as_migrator, &[grants, aws_grants])?;
    psql(&["-d", &as_admin], &[finalize])
}

/// Runs the platform's `files` in one psql session, as the rollout's tasks do: they use its own commands.
fn psql(connection: &[&str], files: &[&str]) -> TestResult {
    let mut command = Command::new("psql");
    command
        .args(["-X", "-q"])
        .args(connection)
        .env("PGPASSWORD", PASSWORD)
        .current_dir(platform());
    // Every login's password reaches the bootstrap in the variable it reads.
    for line in std::fs::read_to_string(platform().join(BOOTSTRAP))?.lines() {
        if let Some((_, variable)) = line
            .strip_prefix("\\getenv ")
            .and_then(|rest| rest.split_once(' '))
        {
            command.env(variable.trim(), PASSWORD);
        }
    }
    for file in files {
        command.args(["-f", file]);
    }
    let output = command
        .output()
        .map_err(|error| format!("psql, the PostgreSQL client, did not start: {error}"))?;
    if !output.status.success() {
        return Err(format!("{files:?}: {}", String::from_utf8_lossy(&output.stderr)).into());
    }
    Ok(())
}

/// The platform's folder.
fn platform() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..")
}
