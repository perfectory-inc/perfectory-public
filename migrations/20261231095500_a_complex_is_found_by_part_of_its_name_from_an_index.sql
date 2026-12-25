-- The search screen asks `ILIKE '%…%'` of the name and the official code; no btree answers that. A
-- word of three letters or more is found through its trigrams; a shorter one has none and reads the
-- rows, as before. pg_trgm is a trusted extension, so the migrator may make it.
CREATE EXTENSION IF NOT EXISTS pg_trgm;

CREATE INDEX industrial_complex_active_text_idx
    ON catalog.industrial_complex
    USING gin (name gin_trgm_ops, official_complex_code gin_trgm_ops)
    WHERE archived_at IS NULL;
