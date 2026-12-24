-- What each source has given: one ledger for every collector, where each kept a state of its own (files in object storage,
-- tables of the lakehouse). The last row of an item is its state now.

CREATE SCHEMA IF NOT EXISTS collect;

CREATE TABLE collect.seen (
    id bigint GENERATED ALWAYS AS IDENTITY,
    -- The Bronze source (catalog.source_catalog.slug).
    source text NOT NULL,
    -- The provider's own name of one thing it gave: a file, a pass, an edition.
    item text NOT NULL,
    -- What tells two versions of the item apart: the object's SHA-256, or the provider's own word.
    fingerprint text NOT NULL,
    state text NOT NULL,
    run_id uuid,
    seen_at timestamptz NOT NULL,
    CONSTRAINT seen_pkey PRIMARY KEY (id),
    CONSTRAINT seen_names_check CHECK (source <> '' AND item <> '' AND fingerprint <> ''),
    -- 'landed' is a fact of Bronze and names its ingestion run; 'noted' is what the provider said.
    CONSTRAINT seen_state_check CHECK (state IN ('landed', 'noted') AND (state = 'landed') = (run_id IS NOT NULL))
);

CREATE INDEX seen_last_idx ON collect.seen (source, item, seen_at DESC, id DESC);

CREATE FUNCTION collect.seen_is_append_only() RETURNS trigger
LANGUAGE plpgsql SET search_path = pg_catalog, pg_temp AS $$
BEGIN
    RAISE EXCEPTION 'collect.seen is append-only' USING ERRCODE = 'restrict_violation';
END;
$$;

CREATE TRIGGER seen_append_only BEFORE UPDATE OR DELETE OR TRUNCATE ON collect.seen
    FOR EACH STATEMENT EXECUTE FUNCTION collect.seen_is_append_only();

-- The 'landed' rows as the Bronze ledger tells them: an object under the provider's file id, a pass under its own, any other
-- under its key. A row the ledger replaced is a landing too (but its key may name nothing now). A collector adds from here
-- what its ledger lacks, so the table can be made again.
CREATE VIEW collect.seen_in_bronze AS
SELECT source.slug AS source, held.item, held.fingerprint, held.run_id, held.seen_at
  FROM (
        SELECT source_catalog_id,
               coalesce(provider_file_id, request_params ->> 'pass', object_key) AS item,
               checksum_sha256 AS fingerprint,
               ingestion_run_id AS run_id,
               collected_at AS seen_at
          FROM catalog.bronze_object
        UNION
        SELECT source_catalog_id,
               coalesce(prior_row ->> 'provider_file_id', prior_row -> 'request_params' ->> 'pass'),
               prior_row ->> 'checksum_sha256',
               (prior_row ->> 'ingestion_run_id')::uuid,
               (prior_row ->> 'collected_at')::timestamptz
          FROM catalog.bronze_object_version
       ) AS held
  JOIN catalog.source_catalog AS source ON source.id = held.source_catalog_id
 WHERE held.item IS NOT NULL;

COMMENT ON TABLE collect.seen IS
    'Append-only: what each Bronze source has given (landed) and what its provider said of it (noted); the last row of an item is its state.';
