-- The map served live from PostGIS: a release's second kind of source, the projection it was served from and the
-- evidence that projection stood on. Every unit is served from its PMTiles release now, cut from the lakehouse.
-- This file counts first: one row stops the deploy with what holds it and how many, and nothing is dropped. No CASCADE:
-- an object this file did not foresee stops it too.

LOCK TABLE serving_postgis.parcel_boundary_mirror,
    serving_postgis.parcel_boundary_mirror_rebuild_run,
    serving_postgis.parcel_boundary_publication,
    serving_postgis.spatial_projection_load,
    catalog.parcel_publication_source_evidence,
    catalog.vector_tile_release,
    catalog.vector_tile_build_job,
    catalog.catalog_mutation_idempotency
    IN ACCESS EXCLUSIVE MODE;

DO $$
DECLARE
    held text;
BEGIN
    SELECT string_agg(format('%s=%s', name, rows), ' ' ORDER BY name) INTO held
    FROM (
        SELECT 'parcel_boundary_mirror' AS name, count(*) AS rows FROM serving_postgis.parcel_boundary_mirror
        UNION ALL SELECT 'parcel_boundary_mirror_rebuild_run', count(*) FROM serving_postgis.parcel_boundary_mirror_rebuild_run
        UNION ALL SELECT 'parcel_boundary_publication', count(*) FROM serving_postgis.parcel_boundary_publication
        UNION ALL SELECT 'spatial_projection_load', count(*) FROM serving_postgis.spatial_projection_load
        UNION ALL SELECT 'parcel_publication_source_evidence', count(*) FROM catalog.parcel_publication_source_evidence
        UNION ALL SELECT 'vector_tile_release served from PostGIS', count(*)
            FROM catalog.vector_tile_release WHERE source_kind <> 'static_pmtiles'
        UNION ALL SELECT 'vector_tile_build_job baking from PostGIS', count(*)
            FROM catalog.vector_tile_build_job WHERE kind = 'bake'
        UNION ALL SELECT 'catalog_mutation_idempotency of a dropped command', count(*)
            FROM catalog.catalog_mutation_idempotency
            WHERE command_kind IN ('mark_tile_layer_dynamic', 'start_vector_tile_build', 'rollback_tile_layer_source')
    ) AS counted
    WHERE rows > 0;
    IF held IS NOT NULL THEN
        RAISE EXCEPTION 'tables to drop still hold rows: %', held;
    END IF;
END
$$;

CREATE OR REPLACE FUNCTION catalog.promote_vector_tile_runtime_manifest(
    expected_manifest_id uuid,
    next_manifest_id uuid
) RETURNS bigint
LANGUAGE plpgsql
AS $$
DECLARE
    current_manifest_id uuid;
    current_generation bigint;
    next_generation bigint;
    next_unit_count bigint;
    publication_unit_count bigint;
    updated_unit_count bigint;
BEGIN
    LOCK TABLE catalog.vector_tile_runtime_manifest_pointer IN SHARE ROW EXCLUSIVE MODE;

    SELECT manifest_id
      INTO current_manifest_id
      FROM catalog.vector_tile_runtime_manifest_pointer
     WHERE singleton = true
     FOR UPDATE;

    IF (expected_manifest_id IS NULL AND current_manifest_id IS NOT NULL)
       OR (expected_manifest_id IS NOT NULL AND current_manifest_id IS DISTINCT FROM expected_manifest_id) THEN
        RAISE EXCEPTION 'vector tile runtime manifest compare-and-swap conflict: expected %, current %',
            expected_manifest_id, current_manifest_id
            USING ERRCODE = '40001';
    END IF;

    SELECT manifest_generation
      INTO next_generation
      FROM catalog.vector_tile_runtime_manifest
     WHERE id = next_manifest_id;
    IF next_generation IS NULL THEN
        RAISE EXCEPTION 'vector tile runtime manifest % does not exist', next_manifest_id
            USING ERRCODE = '23503';
    END IF;

    SELECT count(*)
      INTO next_unit_count
      FROM catalog.vector_tile_runtime_manifest_unit
     WHERE manifest_id = next_manifest_id;
    SELECT count(*)
      INTO publication_unit_count
      FROM catalog.vector_tile_publication_unit;
    IF next_unit_count = 0 OR next_unit_count <> publication_unit_count THEN
        RAISE EXCEPTION 'runtime manifest % is not a complete publication', next_manifest_id
            USING ERRCODE = '23514';
    END IF;

    IF EXISTS (
        SELECT 1
          FROM catalog.vector_tile_runtime_manifest_unit AS manifest_unit
          JOIN catalog.vector_tile_publication_unit AS unit
            ON unit.id = manifest_unit.publication_unit_id
          JOIN catalog.vector_tile_release AS release
            ON release.id = manifest_unit.release_id
         WHERE manifest_unit.manifest_id = next_manifest_id
           AND (
               release.martin_source_id <> format('%s-%s', unit.unit_key, release.id)
               OR release.pmtiles_object_key IS DISTINCT FROM
                  format('gold/vector-tiles/releases/%s.pmtiles', release.martin_source_id)
           )
    ) THEN
        RAISE EXCEPTION 'runtime manifest % has a non-release-addressed static PMTiles source', next_manifest_id
            USING ERRCODE = '23514';
    END IF;

    IF EXISTS (
        SELECT 1
          FROM catalog.vector_tile_runtime_manifest_unit AS manifest_unit
          JOIN catalog.vector_tile_publication_unit AS unit
            ON unit.id = manifest_unit.publication_unit_id
         WHERE manifest_unit.manifest_id = next_manifest_id
           AND unit.active_release_id IS NULL
           AND unit.born_from IS DISTINCT FROM 'lakehouse_bake'
    ) THEN
        RAISE EXCEPTION 'a unit is first published by the lakehouse bake that registers it'
            USING ERRCODE = '23514';
    END IF;

    -- The one release that may carry a new revision is the one a lakehouse bake produced for exactly that revision.
    IF EXISTS (
        SELECT 1
          FROM catalog.vector_tile_runtime_manifest_unit AS manifest_unit
          JOIN catalog.vector_tile_publication_unit AS unit
            ON unit.id = manifest_unit.publication_unit_id
         WHERE manifest_unit.manifest_id = next_manifest_id
           AND unit.active_release_id IS NOT NULL
           AND manifest_unit.data_revision <> unit.active_data_revision
           AND NOT EXISTS (
               SELECT 1
                 FROM catalog.vector_tile_build_job AS build
                WHERE build.result_release_id = manifest_unit.release_id
                  AND build.kind = 'lakehouse_bake'
                  AND build.output_data_revision = manifest_unit.data_revision
                  AND build.frozen_source_snapshot_id = manifest_unit.canonical_iceberg_snapshot_id
           )
    ) THEN
        RAISE EXCEPTION 'static PMTiles must use the currently selected data revision'
            USING ERRCODE = '23514';
    END IF;

    IF EXISTS (
        SELECT 1
          FROM catalog.vector_tile_runtime_manifest_unit AS manifest_unit
          JOIN catalog.vector_tile_publication_unit AS unit
            ON unit.id = manifest_unit.publication_unit_id
         WHERE manifest_unit.manifest_id = next_manifest_id
           AND (
               (unit.active_release_id IS NULL AND manifest_unit.serving_generation <> 1)
               OR
               (unit.active_release_id IS NOT NULL
                AND manifest_unit.release_id = unit.active_release_id
                AND manifest_unit.serving_generation <> unit.serving_generation)
               OR
               (unit.active_release_id IS NOT NULL
                AND manifest_unit.release_id <> unit.active_release_id
                AND manifest_unit.serving_generation <> unit.serving_generation + 1)
           )
    ) THEN
        RAISE EXCEPTION 'runtime manifest % has a serving-generation gap', next_manifest_id
            USING ERRCODE = '23514';
    END IF;

    IF current_manifest_id IS NOT NULL THEN
        SELECT manifest_generation
          INTO current_generation
          FROM catalog.vector_tile_runtime_manifest
         WHERE id = current_manifest_id;
        IF next_generation <= current_generation THEN
            RAISE EXCEPTION 'runtime manifest generation must increase: current %, next %',
                current_generation, next_generation
                USING ERRCODE = '40001';
        END IF;
    END IF;

    UPDATE catalog.vector_tile_publication_unit AS unit
       SET active_release_id = manifest_unit.release_id,
           active_data_revision = manifest_unit.data_revision,
           serving_generation = manifest_unit.serving_generation,
           version = unit.version + 1,
           updated_at = now()
      FROM catalog.vector_tile_runtime_manifest_unit AS manifest_unit
     WHERE manifest_unit.manifest_id = next_manifest_id
       AND manifest_unit.publication_unit_id = unit.id;
    GET DIAGNOSTICS updated_unit_count = ROW_COUNT;
    IF updated_unit_count <> publication_unit_count THEN
        RAISE EXCEPTION 'runtime manifest % does not select every publication unit', next_manifest_id
            USING ERRCODE = '23514';
    END IF;

    INSERT INTO catalog.vector_tile_runtime_manifest_pointer (singleton, manifest_id, updated_at)
    VALUES (true, next_manifest_id, now())
    ON CONFLICT (singleton) DO UPDATE
        SET manifest_id = EXCLUDED.manifest_id,
            updated_at = EXCLUDED.updated_at;

    RETURN next_generation;
END;
$$;

-- squawk-ignore ban-drop-view
DROP VIEW serving_postgis.parcel_boundary_current;

-- A fallback was the way back to PostGIS, and `source_kind` has one value left. The release before this one names neither.
-- What named the column goes with it: the checks and the index below come back without it.
ALTER TABLE catalog.vector_tile_publication_unit
    -- squawk-ignore ban-drop-column
    DROP COLUMN fallback_release_id,
    -- squawk-ignore ban-drop-column
    DROP COLUMN fallback_data_revision;

CREATE OR REPLACE FUNCTION catalog.is_validated_static_tile_release(source catalog.vector_tile_release)
RETURNS boolean LANGUAGE sql IMMUTABLE AS $function$
    SELECT coalesce(
        (source).validated_at IS NOT NULL
        AND (source).pmtiles_sha256 ~ '^[0-9a-f]{64}$'
        AND (source).pmtiles_bytes > 0
        AND (source).validation_evidence_sha256 ~ '^[0-9a-f]{64}$', false)
$function$;

ALTER TABLE catalog.vector_tile_release
    -- squawk-ignore ban-drop-column
    DROP COLUMN source_kind,
    -- Only the command that made a release from a projection named this column, and no release was made so.
    -- squawk-ignore ban-drop-column
    DROP COLUMN postgis_projection_revision,
    ADD CONSTRAINT vector_tile_release_source_fields_check
        CHECK (pmtiles_object_key IS NOT NULL
               AND pmtiles_file_asset_id IS NOT NULL
               AND pmtiles_sha256 ~ '^[0-9a-f]{64}$'
               AND pmtiles_bytes > 0) NOT VALID,
    ADD CONSTRAINT vector_tile_release_validation_evidence_check
        CHECK (validated_at IS NOT NULL AND validation_evidence_sha256 ~ '^[0-9a-f]{64}$') NOT VALID,
    ADD CONSTRAINT vector_tile_release_readdress_static_check
        CHECK (readdressed_from_release_id <> id) NOT VALID,
    ADD CONSTRAINT vector_tile_release_bake_inputs_check
        CHECK (bake_inputs_sha256 ~ '^[0-9a-f]{64}$') NOT VALID;
-- Each new check is the old one without the form counted above as absent, so no row left here can break it, and these
-- tables are locked above already: validating and indexing in the same transaction stops nothing more.
-- squawk-ignore constraint-missing-not-valid
ALTER TABLE catalog.vector_tile_release VALIDATE CONSTRAINT vector_tile_release_source_fields_check;
-- squawk-ignore constraint-missing-not-valid
ALTER TABLE catalog.vector_tile_release VALIDATE CONSTRAINT vector_tile_release_validation_evidence_check;
-- squawk-ignore constraint-missing-not-valid
ALTER TABLE catalog.vector_tile_release VALIDATE CONSTRAINT vector_tile_release_readdress_static_check;
-- squawk-ignore constraint-missing-not-valid
ALTER TABLE catalog.vector_tile_release VALIDATE CONSTRAINT vector_tile_release_bake_inputs_check;
-- squawk-ignore require-concurrent-index-creation
CREATE UNIQUE INDEX vector_tile_release_unit_revision_snapshot_kind_key
    ON catalog.vector_tile_release
       (publication_unit_id, data_revision, canonical_iceberg_snapshot_id, (coalesce(bake_inputs_sha256, '')))
    WHERE readdressed_from_release_id IS NULL;

ALTER TABLE catalog.vector_tile_build_job
    -- squawk-ignore ban-drop-default
    ALTER COLUMN kind DROP DEFAULT,
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT vector_tile_build_job_kind_check,
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT vector_tile_build_job_readdress_observation_check,
    ADD CONSTRAINT vector_tile_build_job_kind_check
        CHECK (kind = ANY (ARRAY['readdress'::text, 'lakehouse_bake'::text])) NOT VALID,
    ADD CONSTRAINT vector_tile_build_job_readdress_observation_check
        CHECK (input_serving_generation IS NOT NULL
               AND input_serving_generation BETWEEN 1 AND 9007199254740991
               AND (kind = 'readdress') = (readdress_tiles_base_url IS NOT NULL)
               AND (readdress_tiles_base_url IS NULL OR btrim(readdress_tiles_base_url) <> '')) NOT VALID;
-- squawk-ignore constraint-missing-not-valid
ALTER TABLE catalog.vector_tile_build_job VALIDATE CONSTRAINT vector_tile_build_job_kind_check;
-- squawk-ignore constraint-missing-not-valid
ALTER TABLE catalog.vector_tile_build_job VALIDATE CONSTRAINT vector_tile_build_job_readdress_observation_check;

ALTER TABLE catalog.catalog_mutation_idempotency
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT catalog_mutation_idempotency_command_kind_check,
    -- squawk-ignore ban-drop-constraint
    DROP CONSTRAINT catalog_mutation_idempotency_manifest_outcome_check,
    ADD CONSTRAINT catalog_mutation_idempotency_command_kind_check
        CHECK (command_kind = ANY (ARRAY['start_static_release_readdress'::text, 'start_lakehouse_bake'::text,
                                         'promote_tile_layer_static'::text, 'register_lakehouse_tile_unit'::text]))
        NOT VALID,
    ADD CONSTRAINT catalog_mutation_idempotency_manifest_outcome_check
        CHECK ((command_kind = ANY (ARRAY['promote_tile_layer_static'::text, 'register_lakehouse_tile_unit'::text]))
               = (outcome_manifest_id IS NOT NULL)) NOT VALID;
ALTER TABLE catalog.catalog_mutation_idempotency
    -- squawk-ignore constraint-missing-not-valid
    VALIDATE CONSTRAINT catalog_mutation_idempotency_command_kind_check;
ALTER TABLE catalog.catalog_mutation_idempotency
    -- squawk-ignore constraint-missing-not-valid
    VALIDATE CONSTRAINT catalog_mutation_idempotency_manifest_outcome_check;

-- squawk-ignore ban-drop-table
DROP TABLE serving_postgis.parcel_boundary_publication;
-- squawk-ignore ban-drop-table
DROP TABLE serving_postgis.spatial_projection_load;
-- squawk-ignore ban-drop-table
DROP TABLE catalog.parcel_publication_source_evidence;
-- squawk-ignore ban-drop-table
DROP TABLE serving_postgis.parcel_boundary_mirror;
-- squawk-ignore ban-drop-table
DROP TABLE serving_postgis.parcel_boundary_mirror_rebuild_run;

-- Only the triggers of the tables dropped above called these.
-- squawk-ignore ban-drop-function
DROP FUNCTION serving_postgis.protect_terminal_spatial_projection_load();
-- squawk-ignore ban-drop-function
DROP FUNCTION serving_postgis.protect_sealed_parcel_boundary_mirror_row();
-- squawk-ignore ban-drop-function
DROP FUNCTION serving_postgis.reject_sealed_parcel_boundary_mirror_truncate();
-- squawk-ignore ban-drop-function
DROP FUNCTION serving_postgis.validate_spatial_projection_load_source_evidence();
-- squawk-ignore ban-drop-function
DROP FUNCTION serving_postgis.protect_parcel_boundary_mirror_rebuild_run();
-- squawk-ignore ban-drop-function
DROP FUNCTION serving_postgis.reject_parcel_boundary_publication_mutation();
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.validate_parcel_publication_source_evidence();
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.reject_parcel_publication_source_evidence_mutation();
-- squawk-ignore ban-drop-function
DROP FUNCTION catalog.require_parcel_publication_evidence_sealer();

-- squawk-ignore ban-drop-schema
DROP SCHEMA serving_postgis;
