//! What every publication shares: the publication unit locks, serving generations and the runtime
//! manifest rows.

use super::{map_sqlx, BTreeMap, CatalogError, Postgres, Row, RuntimeTileLayer, Transaction, Uuid};

/// One publication unit as the activation transaction observed it under `FOR UPDATE`.
pub(super) struct LockedPublicationUnit {
    pub(super) id: Uuid,
    pub(super) unit_key: String,
    pub(super) active_release_id: Option<Uuid>,
    pub(super) serving_generation: i64,
}

/// A selection the currently active manifest already made for one publication unit.
pub(super) struct CarriedSelection {
    pub(super) release_id: Uuid,
    pub(super) data_revision: Uuid,
    pub(super) canonical_iceberg_snapshot_id: String,
}

/// One unit's row in the manifest being assembled.
pub(super) struct ManifestUnitSelection {
    pub(super) publication_unit_id: Uuid,
    pub(super) release_id: Uuid,
    pub(super) serving_generation: i64,
    pub(super) data_revision: Uuid,
    pub(super) canonical_iceberg_snapshot_id: String,
}

/// Maps the promotion gate's own refusals to the typed runtime-manifest error.
///
/// `40001` is the compare-and-swap conflict and the non-monotonic generation; `23514` is every
/// state-machine rule the gate repeats — completeness, a unit's first publication is its birth, a
/// release keeps the selected revision, no serving-generation gap, release-addressed identity. All of them say
/// the manifest offered for promotion is not a valid publication, which is what this variant means.
/// Mapping them to an infrastructure error reported a caller's invalid manifest as a server fault.
pub(super) fn map_runtime_manifest_gate_error(error: sqlx::Error) -> CatalogError {
    match error {
        sqlx::Error::Database(database)
            if matches!(database.code().as_deref(), Some("40001" | "23514")) =>
        {
            CatalogError::InvalidVectorTileRuntimeManifest(database.message().to_owned())
        }
        other => map_sqlx(other),
    }
}

/// Takes the first lock of the fixed order and reads the pointer it protects.
///
/// `SHARE ROW EXCLUSIVE` is the mode `catalog.promote_vector_tile_runtime_manifest` takes on this
/// relation. Taking it up front means the gate's own `LOCK TABLE`, later in the same transaction, is
/// a repeat acquisition instead of an upgrade — two transactions each holding the weaker `ROW SHARE`
/// and both trying to upgrade would deadlock. The mode conflicts with itself, so activations
/// serialize, and it does not conflict with `ACCESS SHARE`, so Martin's view keeps reading the
/// current pointer while one is in flight.
pub(super) async fn lock_runtime_manifest_pointer_tx(
    tx: &mut Transaction<'_, Postgres>,
) -> Result<Option<Uuid>, CatalogError> {
    sqlx::query(
        "LOCK TABLE catalog.vector_tile_runtime_manifest_pointer IN SHARE ROW EXCLUSIVE MODE",
    )
    .execute(&mut **tx)
    .await
    .map_err(map_sqlx)?;

    sqlx::query_scalar(
        "SELECT manifest_id
         FROM catalog.vector_tile_runtime_manifest_pointer
         WHERE singleton = true
         FOR UPDATE",
    )
    .fetch_optional(&mut **tx)
    .await
    .map_err(map_sqlx)
}

/// Takes the second lock of the fixed order: every publication unit, in one statement.
///
/// Every unit rather than only the one being switched. The gate refuses a manifest that does not
/// select all of them and rewrites all of their pointers, so this transaction reads and changes
/// every unit whether or not the caller named it. `ORDER BY unit_key` fixes the acquisition order in
/// the statement instead of leaving it to the planner.
pub(super) async fn lock_publication_units_tx(
    tx: &mut Transaction<'_, Postgres>,
) -> Result<Vec<LockedPublicationUnit>, CatalogError> {
    let rows = sqlx::query(
        "SELECT id, unit_key, active_release_id, serving_generation
         FROM catalog.vector_tile_publication_unit
         ORDER BY unit_key
         FOR UPDATE",
    )
    .fetch_all(&mut **tx)
    .await
    .map_err(map_sqlx)?;

    rows.iter()
        .map(|row| {
            Ok(LockedPublicationUnit {
                id: row.try_get("id").map_err(map_sqlx)?,
                unit_key: row.try_get("unit_key").map_err(map_sqlx)?,
                active_release_id: row.try_get("active_release_id").map_err(map_sqlx)?,
                serving_generation: row.try_get("serving_generation").map_err(map_sqlx)?,
            })
        })
        .collect()
}

/// Takes the last lock of the fixed order over the releases this manifest will name.
///
/// `FOR SHARE`, not `FOR UPDATE`: a release row is immutable once written, so what this transaction
/// needs is for the rows to still be there when the gate resolves the manifest's foreign keys, not
/// the right to change them.
pub(super) async fn lock_release_rows_tx(
    tx: &mut Transaction<'_, Postgres>,
    release_ids: &[Uuid],
) -> Result<(), CatalogError> {
    if release_ids.is_empty() {
        return Ok(());
    }
    sqlx::query(
        "SELECT id
         FROM catalog.vector_tile_release
         WHERE id = ANY($1)
         ORDER BY id
         FOR SHARE",
    )
    .bind(release_ids)
    .execute(&mut **tx)
    .await
    .map_err(map_sqlx)?;
    Ok(())
}

/// Reads the selections the active manifest already made, keyed by publication unit.
///
/// A one-unit edit still has to publish a complete manifest, so the other units' selections are
/// carried forward from the pointer rather than recomputed — recomputing them from the unit rows
/// would let a half-committed neighbour leak into a manifest this transaction claims is complete.
pub(super) async fn current_manifest_selections_tx(
    tx: &mut Transaction<'_, Postgres>,
    manifest_id: Option<Uuid>,
) -> Result<BTreeMap<Uuid, CarriedSelection>, CatalogError> {
    let Some(manifest_id) = manifest_id else {
        return Ok(BTreeMap::new());
    };
    let rows = sqlx::query(
        "SELECT publication_unit_id, release_id, data_revision, canonical_iceberg_snapshot_id
         FROM catalog.vector_tile_runtime_manifest_unit
         WHERE manifest_id = $1
         ORDER BY publication_unit_id",
    )
    .bind(manifest_id)
    .fetch_all(&mut **tx)
    .await
    .map_err(map_sqlx)?;

    let mut selections = BTreeMap::new();
    for row in &rows {
        let publication_unit_id: Uuid = row.try_get("publication_unit_id").map_err(map_sqlx)?;
        selections.insert(
            publication_unit_id,
            CarriedSelection {
                release_id: row.try_get("release_id").map_err(map_sqlx)?,
                data_revision: row.try_get("data_revision").map_err(map_sqlx)?,
                canonical_iceberg_snapshot_id: row
                    .try_get("canonical_iceberg_snapshot_id")
                    .map_err(map_sqlx)?,
            },
        );
    }
    Ok(selections)
}

pub(super) fn find_publication_unit<'units>(
    units: &'units [LockedPublicationUnit],
    unit_key: &str,
) -> Result<&'units LockedPublicationUnit, CatalogError> {
    units
        .iter()
        .find(|unit| unit.unit_key == unit_key)
        .ok_or_else(|| {
            // A unit is born by its registration, not by a promotion. Creating one here would let a typo in
            // `unit_key` publish a second unit nobody configured — and, because the gate demands a
            // complete manifest, break every later publication until someone noticed.
            CatalogError::InvalidVectorTileRuntimeManifest(format!(
                "publication unit {unit_key} does not exist"
            ))
        })
}

/// The next generation for a unit whose selected release changes.
///
/// Only for the unit being switched. A carried unit keeps its generation, because the value tracks
/// one unit's source selection and a carry-forward changes nothing about it.
pub(super) fn advance_serving_generation(
    unit: &LockedPublicationUnit,
) -> Result<i64, CatalogError> {
    unit.serving_generation.checked_add(1).ok_or_else(|| {
        CatalogError::InvalidVectorTileRuntimeManifest(format!(
            "publication unit {} has exhausted its serving generation",
            unit.unit_key
        ))
    })
}

pub(super) fn observed_serving_generation(
    unit: &LockedPublicationUnit,
) -> Result<u64, CatalogError> {
    u64::try_from(unit.serving_generation).map_err(|error| {
        CatalogError::Infrastructure(format!(
            "publication unit {} has a negative serving generation: {error}",
            unit.unit_key
        ))
    })
}

pub(super) fn serving_state_conflict(
    unit: &LockedPublicationUnit,
    expected_release: Option<Uuid>,
    expected_generation: Option<u64>,
) -> CatalogError {
    // The stored generation is only reportable alongside an active release: without one it is the
    // column default, not something the caller could have observed.
    let current = unit.active_release_id.map_or_else(
        || describe_serving_state(None, None),
        |active_release_id| {
            describe_serving_state(
                Some(active_release_id),
                u64::try_from(unit.serving_generation).ok(),
            )
        },
    );
    CatalogError::VectorTileServingStateConflict {
        unit_key: unit.unit_key.clone(),
        expected: describe_serving_state(expected_release, expected_generation),
        current,
    }
}

/// Renders an observed-state pair the way the command carries it: both present, or both absent.
pub(super) fn describe_serving_state(release_id: Option<Uuid>, generation: Option<u64>) -> String {
    match (release_id, generation) {
        (None, None) => "unpublished".to_owned(),
        (release_id, generation) => format!(
            "release={} generation={}",
            release_id.map_or_else(|| "none".to_owned(), |id| id.to_string()),
            generation.map_or_else(|| "none".to_owned(), |value| value.to_string()),
        ),
    }
}

/// Every release the assembled manifest names, minus the one this transaction is about to insert.
///
/// The new release cannot be locked before it exists, and does not need to be: no other transaction
/// can reach a row this one has not committed.
pub(super) fn carried_release_ids(
    selections: &[ManifestUnitSelection],
    activated_release_id: Uuid,
) -> Vec<Uuid> {
    selections
        .iter()
        .map(|selection| selection.release_id)
        .filter(|release_id| *release_id != activated_release_id)
        .collect()
}

pub(super) async fn insert_release_layers_tx(
    tx: &mut Transaction<'_, Postgres>,
    release_id: Uuid,
    layers: &BTreeMap<String, RuntimeTileLayer>,
) -> Result<(), CatalogError> {
    for (layer_id, layer) in layers {
        let filter_properties = serde_json::to_value(&layer.feature_filter_properties)
            .map_err(|error| CatalogError::Infrastructure(format!("serde encode: {error}")))?;
        sqlx::query(
            "INSERT INTO catalog.vector_tile_release_layer
             (release_id, layer_id, source_layer, feature_id_property,
              tile_min_zoom, tile_max_zoom, render_min_zoom, render_max_zoom,
              feature_filter_properties)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9)",
        )
        .bind(release_id)
        .bind(layer_id)
        .bind(&layer.source_layer)
        .bind(layer.feature_id_property.as_str())
        .bind(i16::from(layer.tile_min_zoom))
        .bind(i16::from(layer.tile_max_zoom))
        .bind(i16::from(layer.render_min_zoom))
        .bind(i16::from(layer.render_max_zoom))
        .bind(&filter_properties)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx)?;
    }
    Ok(())
}

pub(super) async fn insert_manifest_units_tx(
    tx: &mut Transaction<'_, Postgres>,
    manifest_id: Uuid,
    selections: &[ManifestUnitSelection],
) -> Result<(), CatalogError> {
    for selection in selections {
        sqlx::query(
            "INSERT INTO catalog.vector_tile_runtime_manifest_unit
             (manifest_id, publication_unit_id, release_id, serving_generation,
              data_revision, canonical_iceberg_snapshot_id)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(manifest_id)
        .bind(selection.publication_unit_id)
        .bind(selection.release_id)
        .bind(selection.serving_generation)
        .bind(selection.data_revision)
        .bind(&selection.canonical_iceberg_snapshot_id)
        .execute(&mut **tx)
        .await
        .map_err(map_sqlx)?;
    }
    Ok(())
}
