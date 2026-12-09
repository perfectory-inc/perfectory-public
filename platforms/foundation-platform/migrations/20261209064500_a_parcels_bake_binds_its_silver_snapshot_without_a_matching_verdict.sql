-- Root ADR-0645 §8: the parcel matching gate (ADR-0113 §7, ADR-0265) is shelved. A parcels bake still binds
-- the Silver snapshot it read and the source record that describes it (ADR-0133 §5); it no longer carries a
-- matching verdict, and the build-row guard no longer asks for one.
--
-- Rows written before keep their verdict and its digest: data is append-only, and the immutability check
-- below still covers both columns. The CHECK now asks the snapshot and its record to come together, and the
-- verdict and its digest to come together, so an old row (all four) and a new one (two) both pass. A row the
-- old CHECK held passes the new one, which only widens it.
--
-- The guard function is replaced whole: later migrations replace earlier bodies. It is
-- 20261202234515's body without the verdict checks.

-- A widening, not a contract step: the release before this one still writes all four columns, which
-- the new CHECK admits.
-- squawk-ignore ban-drop-constraint
ALTER TABLE catalog.vector_tile_build_job
    DROP CONSTRAINT vector_tile_build_job_silver_source_check,
    ADD CONSTRAINT vector_tile_build_job_silver_source_check CHECK (
        num_nonnulls(source_snapshot_id, bound_source_record_id) IN (0, 2)
        AND num_nonnulls(matching_verdict, matching_verdict_sha256) IN (0, 2)
        AND (matching_verdict IS NULL OR source_snapshot_id IS NOT NULL)
        AND (source_snapshot_id IS NULL OR kind = 'lakehouse_bake')
        AND (source_snapshot_id IS NULL OR btrim(source_snapshot_id) <> '')
        AND (matching_verdict_sha256 IS NULL OR matching_verdict_sha256 ~ '^[0-9a-f]{64}$')
    );

COMMENT ON COLUMN catalog.vector_tile_build_job.matching_verdict IS
    'The ADR-0113 §7 verdict (foundation-platform.parcel_matching_verdict.v1) for source_snapshot_id, recorded on bakes before root ADR-0645 §8 shelved the matching gate; no longer written.';

CREATE OR REPLACE FUNCTION catalog.guard_vector_tile_lakehouse_bake_build()
RETURNS trigger LANGUAGE plpgsql AS $function$
DECLARE
    selected_release uuid;
    selected_generation bigint;
    source catalog.vector_tile_release%ROWTYPE;
    input_revision catalog.publication_revision%ROWTYPE;
    output_revision catalog.publication_revision%ROWTYPE;
    bound_record catalog.source_record%ROWTYPE;
    selected_unit text;
BEGIN
    IF TG_OP = 'UPDATE' THEN
        IF (OLD.kind = 'lakehouse_bake' OR NEW.kind = 'lakehouse_bake') AND
           ROW(NEW.kind, NEW.publication_unit_id, NEW.input_release_id, NEW.input_data_revision,
               NEW.frozen_source_snapshot_id, NEW.input_serving_generation,
               NEW.output_data_revision, NEW.idempotency_key, NEW.source_snapshot_id,
               NEW.matching_verdict, NEW.matching_verdict_sha256, NEW.bound_source_record_id,
               NEW.bake_inputs_sha256, NEW.tile_max_zoom)
           IS DISTINCT FROM
           ROW(OLD.kind, OLD.publication_unit_id, OLD.input_release_id, OLD.input_data_revision,
               OLD.frozen_source_snapshot_id, OLD.input_serving_generation,
               OLD.output_data_revision, OLD.idempotency_key, OLD.source_snapshot_id,
               OLD.matching_verdict, OLD.matching_verdict_sha256, OLD.bound_source_record_id,
               OLD.bake_inputs_sha256, OLD.tile_max_zoom) THEN
            RAISE EXCEPTION 'lakehouse bake build inputs are immutable' USING ERRCODE = '23514';
        END IF;
        RETURN NEW;
    END IF;
    IF NEW.kind <> 'lakehouse_bake' THEN
        RETURN NEW;
    END IF;
    SELECT active_release_id, serving_generation, unit_key
    INTO selected_release, selected_generation, selected_unit
    FROM catalog.vector_tile_publication_unit
    WHERE id = NEW.publication_unit_id FOR UPDATE;
    -- ADR-0133 §5: a parcels bake always binds the Silver snapshot it read. Without this a caller
    -- could start a parcels bake with no snapshot and keep the input's inherited source.
    IF selected_unit = 'parcels' AND NEW.source_snapshot_id IS NULL THEN
        RAISE EXCEPTION 'a parcels lakehouse bake must name the Silver snapshot it read'
            USING ERRCODE = '23514';
    END IF;
    IF selected_release IS DISTINCT FROM NEW.input_release_id
       OR selected_generation IS DISTINCT FROM NEW.input_serving_generation THEN
        RAISE EXCEPTION 'lakehouse bake input must be the active release and generation'
            USING ERRCODE = '23514';
    END IF;
    SELECT * INTO source FROM catalog.vector_tile_release
    WHERE id = NEW.input_release_id FOR SHARE;
    IF NOT FOUND OR NOT catalog.is_validated_static_tile_release(source)
       OR source.publication_unit_id <> NEW.publication_unit_id
       OR source.data_revision <> NEW.input_data_revision THEN
        RAISE EXCEPTION 'lakehouse bake input must bind the active validated static release'
            USING ERRCODE = '23514';
    END IF;
    -- A rebake of the snapshot the input serves is a new release only under a recorded recipe the
    -- input was not baked with: the bytes differ because the code that bakes them changed.
    IF source.canonical_iceberg_snapshot_id = NEW.frozen_source_snapshot_id
       AND (NEW.bake_inputs_sha256 IS NULL
            OR NEW.bake_inputs_sha256 IS NOT DISTINCT FROM source.bake_inputs_sha256) THEN
        RAISE EXCEPTION 'lakehouse bake must freeze a snapshot other than its input''s, or bake it under a recipe its input was not baked with'
            USING ERRCODE = '23514';
    END IF;
    SELECT * INTO input_revision FROM catalog.publication_revision WHERE id = NEW.input_data_revision;
    SELECT * INTO output_revision FROM catalog.publication_revision WHERE id = NEW.output_data_revision;
    IF input_revision.id IS NULL OR output_revision.id IS NULL THEN
        RAISE EXCEPTION 'lakehouse bake names a revision the ledger does not hold'
            USING ERRCODE = '23514';
    END IF;

    IF NEW.source_snapshot_id IS NULL THEN
        -- Summary v1: the served Gold was rebuilt over the input's collected source.
        IF output_revision.source_record_id IS DISTINCT FROM input_revision.source_record_id
           OR output_revision.bronze_object_id IS DISTINCT FROM input_revision.bronze_object_id THEN
            RAISE EXCEPTION 'lakehouse bake output revision must keep its input''s collected source'
                USING ERRCODE = '23514';
        END IF;
        RETURN NEW;
    END IF;

    -- Summary v2: the served Gold was read from one Silver snapshot. Root ADR-0645 §8 shelved the
    -- ADR-0113 §7 matching verdict that had to pass it; the snapshot and its source record still bind.
    SELECT * INTO bound_record FROM catalog.source_record WHERE id = NEW.bound_source_record_id;
    IF bound_record.id IS NULL
       OR bound_record.source IS NULL
       OR bound_record.source NOT IN ('lakehouse:silver.parcel_boundaries', 'lakehouse:silver.parcel_boundary')
       OR bound_record.external_id IS DISTINCT FROM NEW.source_snapshot_id THEN
        RAISE EXCEPTION 'lakehouse bake binds a source record that does not describe Silver snapshot %',
            NEW.source_snapshot_id USING ERRCODE = '23514';
    END IF;
    IF output_revision.source_record_id IS DISTINCT FROM NEW.bound_source_record_id
       OR output_revision.bronze_object_id IS NOT NULL THEN
        RAISE EXCEPTION 'lakehouse bake output revision must be anchored to the Silver snapshot it read'
            USING ERRCODE = '23514';
    END IF;
    RETURN NEW;
END
$function$;
