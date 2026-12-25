-- Root ADR-0650: a patched tile unit (config/r2-connections.contract.json vector_tile_gateway.patches) serves its
-- base release plus one cumulative patch archive (root ADR-0323 §4). Until now the one mutable object naming that
-- patch was an R2 JSON beside the base (`<unit>-<release>.patches.json`), which the tile Worker reread every 60 s,
-- so a patched tile changed under one URL and could not be cached as immutable (max-age=3600, s-maxage=60).
-- Now each patch publication is an append-only Catalog fact and the runtime manifest selects one, as it selects a
-- release: the client's tile URL names the archive (/<unit>-<release>/p<N>/{z}/{x}/{y}), every tile answer is
-- immutable, and moving or rolling back a patch is the one runtime-manifest compare-and-swap every other
-- publication already passes.

CREATE TABLE catalog.vector_tile_patch (
    release_id uuid NOT NULL REFERENCES catalog.vector_tile_release(id),
    -- Moves on every publication over this base, a new patch archive or a snapshot with no tile change.
    publication_generation bigint NOT NULL,
    -- The Gold snapshot the base plus this patch serves; the next bake diffs from its feature index.
    gold_snapshot text NOT NULL,
    -- The map-edit change sequence this publication's tiles fold.
    folded_through_change_seq bigint NOT NULL,
    -- The cumulative patch archive `<unit>-<release>.patch-<patch_generation>.pmtiles`, or none yet.
    patch_generation bigint,
    patch_sha256 text,
    patch_bytes bigint,
    patch_tiles bigint,
    patch_empty_tiles bigint,
    published_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (release_id, publication_generation),
    CONSTRAINT vector_tile_patch_generation_check
        CHECK (publication_generation BETWEEN 1 AND 9007199254740991),
    CONSTRAINT vector_tile_patch_snapshot_check CHECK (gold_snapshot ~ '^[1-9][0-9]*$'),
    CONSTRAINT vector_tile_patch_fold_check CHECK (folded_through_change_seq >= 0),
    CONSTRAINT vector_tile_patch_archive_check CHECK (
        (patch_generation IS NULL AND patch_sha256 IS NULL AND patch_bytes IS NULL
         AND patch_tiles IS NULL AND patch_empty_tiles IS NULL)
        OR (patch_generation BETWEEN 1 AND publication_generation
            AND patch_sha256 ~ '^[0-9a-f]{64}$'
            AND patch_bytes > 0
            AND patch_tiles > 0
            AND patch_empty_tiles BETWEEN 0 AND patch_tiles)
    )
);

CREATE FUNCTION catalog.reject_vector_tile_patch_mutation()
RETURNS trigger
LANGUAGE plpgsql
SET search_path = pg_catalog, catalog, pg_temp
AS $function$
BEGIN
    RAISE EXCEPTION 'catalog.vector_tile_patch is append-only: a rollback selects an earlier publication (root ADR-0650)'
        USING ERRCODE = '42501';
END;
$function$;

CREATE TRIGGER vector_tile_patch_append_only
BEFORE UPDATE OR DELETE OR TRUNCATE ON catalog.vector_tile_patch
FOR EACH STATEMENT EXECUTE FUNCTION catalog.reject_vector_tile_patch_mutation();

-- A manifest unit selects at most one patch publication, and only one over the release it selects.
ALTER TABLE catalog.vector_tile_runtime_manifest_unit
    ADD COLUMN patch_publication_generation bigint;

ALTER TABLE catalog.vector_tile_runtime_manifest_unit
    ADD CONSTRAINT vector_tile_runtime_manifest_unit_patch_fkey
    FOREIGN KEY (release_id, patch_publication_generation)
    REFERENCES catalog.vector_tile_patch(release_id, publication_generation);

COMMENT ON TABLE catalog.vector_tile_patch IS
    'Append-only patch publications over a static base release; the runtime manifest unit selects one (root ADR-0650).';
