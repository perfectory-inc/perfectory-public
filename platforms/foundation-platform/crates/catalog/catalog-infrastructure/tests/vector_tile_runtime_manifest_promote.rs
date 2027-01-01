//! `PostgreSQL` tests for the v2 runtime-manifest compare-and-swap gate.
//!
//! These tests are ignored unless a migrated Foundation database is available. They exercise the
//! database function rather than duplicating its invariants in Rust, so a migration change cannot
//! silently remove the atomic pointer switch.

#![allow(clippy::expect_used, clippy::too_many_lines, clippy::unwrap_used)]

use std::path::Path;

use catalog_application::ports::CatalogUnitOfWork;
use catalog_domain::CatalogError;
use catalog_infrastructure::PgCatalogUnitOfWork;
use foundation_disposable_database::{disposable_database_url, DisposableDatabaseUrl};
use sqlx::{migrate::Migrator, PgPool, Row};
use uuid::Uuid;

struct TestDatabase {
    guard: DisposableDatabaseUrl,
    pool: PgPool,
}

impl TestDatabase {
    async fn create(label: &str) -> Self {
        let guard = disposable_database_url(label)
            .await
            .expect("create disposable runtime-manifest database");
        let pool = guard.pool().await.expect("connect disposable database");
        // Read as they are, not compiled in: the lanes' image holds this crate and no migration.
        Migrator::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../migrations"))
            .await
            .expect("read the migrations")
            .run(&pool)
            .await
            .expect("migrate disposable database");
        Self { guard, pool }
    }

    async fn finish(self) {
        self.pool.close().await;
        self.guard
            .drop_database()
            .await
            .expect("drop disposable runtime-manifest database");
    }
}

#[tokio::test]
#[ignore = "live:postgres: requires a migrated Foundation PostgreSQL database"]
async fn runtime_manifest_cas_switches_one_complete_unit() {
    let database = TestDatabase::create("runtime_manifest_switch").await;
    let pool = database.pool.clone();
    let fixture = Fixture::new();
    fixture.insert(&pool).await;

    let uow = PgCatalogUnitOfWork::new(pool.clone());
    let generation = uow
        .promote_vector_tile_runtime_manifest(None, fixture.manifest_id)
        .await
        .expect("first runtime manifest promotion");
    assert_eq!(generation, 1);

    let row = sqlx::query(
        "SELECT p.manifest_id, u.active_release_id, u.active_data_revision, u.serving_generation
         FROM catalog.vector_tile_runtime_manifest_pointer p
         JOIN catalog.vector_tile_publication_unit u ON u.id = $1
         WHERE p.singleton",
    )
    .bind(fixture.unit_id)
    .fetch_one(&pool)
    .await
    .expect("active pointer and unit");
    assert_eq!(
        row.try_get::<Uuid, _>("manifest_id").unwrap(),
        fixture.manifest_id
    );
    assert_eq!(
        row.try_get::<Option<Uuid>, _>("active_release_id").unwrap(),
        Some(fixture.release_id)
    );
    assert_eq!(
        row.try_get::<Option<Uuid>, _>("active_data_revision")
            .unwrap(),
        Some(fixture.data_revision)
    );
    assert_eq!(row.try_get::<i64, _>("serving_generation").unwrap(), 1);

    database.finish().await;
}

#[tokio::test]
#[ignore = "live:postgres: requires a migrated Foundation PostgreSQL database"]
async fn runtime_manifest_cas_rejects_stale_writer_without_switching_pointer() {
    let database = TestDatabase::create("runtime_manifest_stale").await;
    let pool = database.pool.clone();
    let fixture = Fixture::new();
    fixture.insert(&pool).await;

    let uow = PgCatalogUnitOfWork::new(pool.clone());
    uow.promote_vector_tile_runtime_manifest(None, fixture.manifest_id)
        .await
        .expect("first runtime manifest promotion");
    let stale = uow
        .promote_vector_tile_runtime_manifest(Some(Uuid::now_v7()), fixture.manifest_id)
        .await
        .expect_err("stale writer must fail compare-and-swap");
    assert!(matches!(
        stale,
        CatalogError::InvalidVectorTileRuntimeManifest(message)
            if message.contains("compare-and-swap")
    ));

    let active: Uuid = sqlx::query_scalar(
        "SELECT manifest_id FROM catalog.vector_tile_runtime_manifest_pointer WHERE singleton",
    )
    .fetch_one(&pool)
    .await
    .expect("active pointer");
    assert_eq!(active, fixture.manifest_id);
    database.finish().await;
}

/// A unit is born by the lakehouse bake that registers it, and nothing else may publish one first.
#[tokio::test]
#[ignore = "live:postgres: requires a migrated Foundation PostgreSQL database"]
async fn a_unit_no_lakehouse_bake_registered_cannot_be_published_first() {
    let database = TestDatabase::create("runtime_manifest_unborn_unit").await;
    let pool = database.pool.clone();
    let fixture = Fixture::new();
    fixture.insert(&pool).await;
    sqlx::query("UPDATE catalog.vector_tile_publication_unit SET born_from = NULL WHERE id = $1")
        .bind(fixture.unit_id)
        .execute(&pool)
        .await
        .expect("a unit without a birth");

    let refused = fixture
        .promote_first(&pool)
        .await
        .expect_err("an unborn unit must not publish");
    assert!(
        matches!(&refused, CatalogError::InvalidVectorTileRuntimeManifest(message) if message.contains("first")),
        "got: {refused}"
    );
    assert_eq!(current_pointer(&pool).await, None);
    database.finish().await;
}

/// A revision belongs to the unit it revises: the foreign key refuses a release naming another unit's.
#[tokio::test]
#[ignore = "live:postgres: requires a migrated Foundation PostgreSQL database"]
async fn a_release_cannot_be_written_for_another_units_revision() {
    let database = TestDatabase::create("runtime_manifest_foreign_revision").await;
    let pool = database.pool.clone();
    let fixture = Fixture::new();
    fixture.insert(&pool).await;
    let foreign_unit_id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO catalog.vector_tile_publication_unit (id, unit_key) VALUES ($1, 'foreign')",
    )
    .bind(foreign_unit_id)
    .execute(&pool)
    .await
    .expect("foreign publication unit");

    let refused = sqlx::query(
        "INSERT INTO catalog.vector_tile_release
         SELECT (jsonb_populate_record(
                    release,
                    jsonb_build_object('id', gen_random_uuid(), 'publication_unit_id', $1::uuid)
                )).*
           FROM catalog.vector_tile_release AS release
          WHERE release.id = $2",
    )
    .bind(foreign_unit_id)
    .bind(fixture.release_id)
    .execute(&pool)
    .await
    .expect_err("a release may not claim another unit's revision");
    assert_eq!(
        refused
            .as_database_error()
            .and_then(sqlx::error::DatabaseError::constraint),
        Some("vector_tile_release_data_revision_fkey"),
        "got {refused:?}"
    );
    database.finish().await;
}

/// Registers a revision of a publication unit, through the publisher capability the ledger requires.
///
/// Every release carries a foreign key into this table, so a fixture mints the revision first.
async fn seed_publication_revision(
    pool: &PgPool,
    revision_id: Uuid,
    unit_id: Uuid,
    snapshot_id: &str,
    source_record_id: Uuid,
) {
    let mut tx = pool.begin().await.expect("revision transaction");
    sqlx::query("SELECT set_config('foundation.temporal_publisher', 'on', true)")
        .execute(&mut *tx)
        .await
        .expect("publisher capability");
    sqlx::query(
        "INSERT INTO catalog.publication_revision
            (id, publication_unit_id, canonical_iceberg_snapshot_id, source_record_id)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(revision_id)
    .bind(unit_id)
    .bind(snapshot_id)
    .bind(source_record_id)
    .execute(&mut *tx)
    .await
    .expect("publication revision");
    tx.commit().await.expect("revision transaction commit");
}

/// The manifest the runtime pointer currently selects, or `None` before any publication.
async fn current_pointer(pool: &PgPool) -> Option<Uuid> {
    sqlx::query_scalar::<_, Uuid>(
        "SELECT manifest_id FROM catalog.vector_tile_runtime_manifest_pointer WHERE singleton",
    )
    .fetch_optional(pool)
    .await
    .expect("runtime manifest pointer")
}

struct Fixture {
    unit_id: Uuid,
    release_id: Uuid,
    manifest_id: Uuid,
    data_revision: Uuid,
    source_record_id: Uuid,
    snapshot_id: String,
    file_asset_id: Uuid,
    /// Where the release's file is stored: the folder of `STATIC_RELEASE_OBJECT_ROOT` unless a test moves it.
    object_root: &'static str,
}

impl Fixture {
    fn new() -> Self {
        Self {
            // These are disposable database keys. Use random v4 IDs rather than timestamp-based
            // v7 IDs because Cargo runs ignored test binaries concurrently against one database;
            // test identity must not depend on clock ordering or a shared v7 generator state.
            unit_id: Uuid::new_v4(),
            release_id: Uuid::new_v4(),
            manifest_id: Uuid::new_v4(),
            data_revision: Uuid::new_v4(),
            source_record_id: Uuid::new_v4(),
            snapshot_id: format!("9{}", Uuid::new_v4().as_u128()),
            file_asset_id: Uuid::new_v4(),
            object_root: catalog_domain::STATIC_RELEASE_OBJECT_ROOT,
        }
    }

    async fn promote_first(&self, pool: &PgPool) -> Result<u64, CatalogError> {
        PgCatalogUnitOfWork::new(pool.clone())
            .promote_vector_tile_runtime_manifest(None, self.manifest_id)
            .await
    }

    async fn insert(&self, pool: &PgPool) {
        sqlx::query(
            "INSERT INTO catalog.source_record (id, source, external_id, checksum_sha256)
             VALUES ($1, 'test', $2, repeat('a', 64))
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(self.source_record_id)
        .bind(format!("runtime-manifest-{}", self.source_record_id))
        .execute(pool)
        .await
        .expect("source record");
        let unit_key = format!("cas-{}", &self.unit_id.simple().to_string()[..12]);
        sqlx::query(
            "INSERT INTO catalog.vector_tile_publication_unit (id, unit_key, born_from)
             VALUES ($1, $2, 'lakehouse_bake')",
        )
        .bind(self.unit_id)
        .bind(&unit_key)
        .execute(pool)
        .await
        .expect("publication unit");
        seed_publication_revision(
            pool,
            self.data_revision,
            self.unit_id,
            &self.snapshot_id,
            self.source_record_id,
        )
        .await;
        let martin_source_id = format!("{unit_key}-{}", self.release_id);
        let object_key = format!("{}/{martin_source_id}.pmtiles", self.object_root);
        sqlx::query(
            "INSERT INTO catalog.file_asset (id, object_key, mime_type, size_bytes, visibility)
             VALUES ($1, $2, 'application/vnd.pmtiles', 1, 'private')",
        )
        .bind(self.file_asset_id)
        .bind(&object_key)
        .execute(pool)
        .await
        .expect("pmtiles file asset");
        sqlx::query(
            "INSERT INTO catalog.vector_tile_release
             (id, publication_unit_id, data_revision, canonical_iceberg_snapshot_id,
              source_record_id, martin_source_id, tiles_url_template,
              pmtiles_object_key, pmtiles_file_asset_id, pmtiles_sha256, pmtiles_bytes,
              validated_at, validation_evidence_sha256)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, repeat('b', 64), 1, now(), repeat('c', 64))",
        )
        .bind(self.release_id)
        .bind(self.unit_id)
        .bind(self.data_revision)
        .bind(&self.snapshot_id)
        .bind(self.source_record_id)
        .bind(&martin_source_id)
        .bind(format!(
            "https://tiles.example.test/{martin_source_id}/{{z}}/{{x}}/{{y}}"
        ))
        .bind(&object_key)
        .bind(self.file_asset_id)
        .execute(pool)
        .await
        .expect("release");
        sqlx::query(
            "INSERT INTO catalog.vector_tile_release_layer
             (release_id, layer_id, source_layer, feature_id_property,
              tile_min_zoom, tile_max_zoom, render_min_zoom, render_max_zoom,
              feature_filter_properties)
             VALUES ($1, 'parcels', 'parcels', 'pnu', 14, 16, 14, 22, '{}'::jsonb)",
        )
        .bind(self.release_id)
        .execute(pool)
        .await
        .expect("release layer");
        // `manifest_generation` is globally unique and these tests share one database
        // sequentially. A literal `1` made every fixture depend on every earlier test having
        // cleaned up, so one panic mid-test cascaded into unrelated failures. Deriving the next
        // generation removes that coupling.
        let manifest_generation: i64 = sqlx::query_scalar(
            "SELECT coalesce(max(manifest_generation), 0) + 1
             FROM catalog.vector_tile_runtime_manifest",
        )
        .fetch_one(pool)
        .await
        .expect("next manifest generation");
        sqlx::query(
            "INSERT INTO catalog.vector_tile_runtime_manifest (id, manifest_generation)
             VALUES ($1, $2)",
        )
        .bind(self.manifest_id)
        .bind(manifest_generation)
        .execute(pool)
        .await
        .expect("runtime manifest");
        sqlx::query(
            "INSERT INTO catalog.vector_tile_runtime_manifest_unit
             (manifest_id, publication_unit_id, release_id, serving_generation,
              data_revision, canonical_iceberg_snapshot_id)
             VALUES ($1, $2, $3, 1, $4, $5)",
        )
        .bind(self.manifest_id)
        .bind(self.unit_id)
        .bind(self.release_id)
        .bind(self.data_revision)
        .bind(&self.snapshot_id)
        .execute(pool)
        .await
        .expect("runtime manifest unit");
    }
}

/// The migration writes the derivative root as a SQL literal because a `plpgsql` function cannot
/// call into the Rust crate. This is what keeps the two statements from drifting: it reads the
/// function body actually installed in the database, not a file, so it also proves the migration ran.
#[tokio::test]
#[ignore = "live:postgres: requires a migrated Foundation PostgreSQL database"]
async fn the_promotion_gate_and_the_domain_agree_on_the_release_object_root() {
    let database = TestDatabase::create("runtime_manifest_contract_root").await;
    let pool = database.pool.clone();
    let source: String = sqlx::query_scalar(
        "SELECT prosrc
         FROM pg_proc
         JOIN pg_namespace ON pg_namespace.oid = pg_proc.pronamespace
         WHERE pg_namespace.nspname = 'catalog'
           AND pg_proc.proname = 'promote_vector_tile_runtime_manifest'",
    )
    .fetch_one(&pool)
    .await
    .expect("the installed promotion function");

    let expected = format!("{}/%s.pmtiles", catalog_domain::STATIC_RELEASE_OBJECT_ROOT);
    assert!(
        source.contains(&expected),
        "the gate must compare the whole object key against {expected}; installed body:\n{source}"
    );
    database.finish().await;
}

/// The source name is release-addressed and the file name matches it, so the object key's folder is the only reason
/// this promotion can fail: the gate compares the whole key, not its tail.
#[tokio::test]
#[ignore = "live:postgres: requires a migrated Foundation PostgreSQL database"]
async fn a_release_at_a_foreign_object_prefix_cannot_be_promoted() {
    let database = TestDatabase::create("runtime_manifest_foreign_prefix").await;
    let pool = database.pool.clone();
    let fixture = Fixture {
        object_root: "staging",
        ..Fixture::new()
    };
    fixture.insert(&pool).await;

    let refused = fixture
        .promote_first(&pool)
        .await
        .expect_err("a foreign object prefix must not promote");
    assert!(
        refused
            .to_string()
            .contains("non-release-addressed static PMTiles source"),
        "got: {refused}"
    );
    assert_eq!(
        current_pointer(&pool).await,
        None,
        "the refused promotion must not move the pointer"
    );
    database.finish().await;
}
