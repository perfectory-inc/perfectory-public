-- The code stops naming this column, which has one value left. The release before it still writes the value itself.
ALTER TABLE catalog.vector_tile_release ALTER COLUMN source_kind SET DEFAULT 'static_pmtiles';
