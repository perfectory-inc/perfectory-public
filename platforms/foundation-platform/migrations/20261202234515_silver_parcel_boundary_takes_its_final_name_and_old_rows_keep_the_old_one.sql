-- Root ADR-0635 §1, ADR-0626 §5 and N3 (F11): the root switch gives silver.parcel_boundaries its final name,
-- silver.parcel_boundary, and the Lakekeeper catalog holds it rebuilt from Bronze. Postgres spells the table in five
-- CHECKs, one partial unique index and the lakehouse bake guard; this moves each of them forward.
--
-- Every row written before the switch keeps the old spelling: data is append-only, and those rows describe Basin
-- snapshots that did carry the old name. So each CHECK accepts both names, the old one for existing rows only (no new
-- code writes it: tools/semgrep/rules/parcel-boundary-final-name.yml). A row the old CHECK held passes the new one,
-- which only widens it (the drop and the add are one statement, so the release before this one still writes what it
-- wrote), so the new CHECKs are added NOT VALID: no scan of the 40-million-row mirror under an exclusive lock, and
-- every new or updated row is checked as before.
--
-- The source record of a Silver snapshot is unique per source and snapshot id. A Lakekeeper snapshot is recorded
-- under the new source, so it gets its own partial unique index (the bake's ON CONFLICT target); the old index keeps
-- the Basin snapshots' records unique.
--
-- The guard function is replaced whole (later migrations replace earlier bodies); one change: the bound source
-- record may name either spelling. The rest is the body of
-- 20261111120000_a_lakehouse_bake_cuts_the_zoom_the_contract_names_and_its_release_says_so.sql unchanged.

-- A widening, not a contract step: the release before this one still writes what it wrote.
-- squawk-ignore ban-drop-constraint
ALTER TABLE catalog.parcel_marker_anchor
    DROP CONSTRAINT parcel_marker_anchor_source_table_check,
    ADD CONSTRAINT parcel_marker_anchor_source_table_check
        CHECK (source_table IN ('silver.parcel_boundaries', 'silver.parcel_boundary')) NOT VALID;

-- A widening, not a contract step: the release before this one still writes what it wrote.
-- squawk-ignore ban-drop-constraint
ALTER TABLE catalog.parcel_marker_anchor_generation_run
    DROP CONSTRAINT parcel_marker_anchor_generation_run_source_table_check,
    ADD CONSTRAINT parcel_marker_anchor_generation_run_source_table_check
        CHECK (source_table IN ('silver.parcel_boundaries', 'silver.parcel_boundary')) NOT VALID;

-- A widening, not a contract step: the release before this one still writes what it wrote.
-- squawk-ignore ban-drop-constraint
ALTER TABLE serving_postgis.parcel_boundary_mirror
    DROP CONSTRAINT parcel_boundary_mirror_source_table_check,
    ADD CONSTRAINT parcel_boundary_mirror_source_table_check
        CHECK (source_table IN ('silver.parcel_boundaries', 'silver.parcel_boundary')) NOT VALID;

-- A widening, not a contract step: the release before this one still writes what it wrote.
-- squawk-ignore ban-drop-constraint
ALTER TABLE serving_postgis.parcel_boundary_mirror_rebuild_run
    DROP CONSTRAINT parcel_boundary_mirror_rebuild_run_source_table_check,
    ADD CONSTRAINT parcel_boundary_mirror_rebuild_run_source_table_check
        CHECK (source_table IN ('silver.parcel_boundaries', 'silver.parcel_boundary')) NOT VALID;

-- A widening, not a contract step: the release before this one still writes what it wrote.
-- squawk-ignore ban-drop-constraint
ALTER TABLE catalog.parcel_publication_source_evidence
    DROP CONSTRAINT parcel_publication_source_evidence_table_check,
    ADD CONSTRAINT parcel_publication_source_evidence_table_check
        CHECK (iceberg_logical_table IN ('silver.parcel_boundaries', 'silver.parcel_boundary')) NOT VALID;

CREATE UNIQUE INDEX source_record_silver_parcel_boundary_snapshot_key
    ON catalog.source_record (external_id)
    WHERE source = 'lakehouse:silver.parcel_boundary';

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
        RAISE EXCEPTION 'a parcels lakehouse bake must name the Silver snapshot it read and its matching verdict'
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

    -- Summary v2: the served Gold was read from one Silver snapshot, which the gate passed.
    IF NEW.matching_verdict->>'schema_version' IS DISTINCT FROM 'foundation-platform.parcel_matching_verdict.v1'
       OR NEW.matching_verdict->>'snapshot_id' IS DISTINCT FROM NEW.source_snapshot_id
       OR jsonb_typeof(NEW.matching_verdict->'passed') IS DISTINCT FROM 'boolean'
       OR (NEW.matching_verdict->>'passed')::boolean IS NOT TRUE THEN
        RAISE EXCEPTION 'lakehouse bake of Silver snapshot % needs a passing matching verdict for that snapshot',
            NEW.source_snapshot_id USING ERRCODE = '23514';
    END IF;
    IF jsonb_typeof(NEW.matching_verdict->'snapshot_parcel_count') IS DISTINCT FROM 'number'
       OR jsonb_typeof(NEW.matching_verdict->'parcels'->'checked') IS DISTINCT FROM 'number'
       OR (NEW.matching_verdict->>'snapshot_parcel_count')::numeric <= 0
       OR (NEW.matching_verdict->'parcels'->>'checked')::numeric
          <> (NEW.matching_verdict->>'snapshot_parcel_count')::numeric THEN
        RAISE EXCEPTION 'the matching verdict for Silver snapshot % did not check every parcel of it',
            NEW.source_snapshot_id USING ERRCODE = '23514';
    END IF;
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
