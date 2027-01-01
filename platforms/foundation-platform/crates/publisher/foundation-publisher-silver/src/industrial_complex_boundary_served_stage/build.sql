-- The industrial complexes' boundaries as they are served: each current official boundary with its complex's code.
-- A part of a complex (hierarchy_level above 0) is here like any other: search reads its place. The map alone
-- leaves it out (polygon_handoff_export).
CREATE OR REPLACE TABLE built AS
SELECT complex_id, official_complex_code, geometry_wkb, CAST(@srid@ AS INTEGER) AS geometry_srid,
       geometry_checksum_sha256, 'source' AS origin, source_snapshot_id,
       '@silver@' AS silver_iceberg_snapshot_id,
       CAST(0 AS BIGINT) AS edits_through_change_seq,
       CAST('@published@' AS TIMESTAMP) AS published_at_utc,
       CAST(hierarchy_level AS INTEGER) AS hierarchy_level,
       -- The row's content, not its stamps: a new edition appends only the complexes it moved.
       sha256(complex_id || chr(31) || coalesce(official_complex_code, '') || chr(31) ||
              geometry_checksum_sha256 || chr(31) || CAST(@srid@ AS VARCHAR) || chr(31) || 'source' ||
              chr(31) || coalesce(CAST(hierarchy_level AS VARCHAR), '')) AS row_digest
FROM complex_source;
