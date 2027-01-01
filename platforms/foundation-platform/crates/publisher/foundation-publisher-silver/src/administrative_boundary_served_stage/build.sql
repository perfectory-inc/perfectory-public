-- The administrative boundaries exactly as they are tiled: the newest round of silver.administrative_boundary.
CREATE OR REPLACE TABLE built AS
SELECT administrative_unit_id, scope_kind, canonical_code, display_name, geometry_wkb,
       CAST(@srid@ AS INTEGER) AS geometry_srid, geometry_checksum_sha256, 'source' AS origin, source_snapshot_id,
       '@silver@' AS silver_iceberg_snapshot_id,
       CAST(0 AS BIGINT) AS edits_through_change_seq,
       CAST('@published@' AS TIMESTAMP) AS published_at_utc,
       -- The row's content, not its stamps: a new round appends only the units it moved.
       sha256(administrative_unit_id || chr(31) || coalesce(scope_kind, '') || chr(31) ||
              coalesce(canonical_code, '') || chr(31) || coalesce(display_name, '') || chr(31) ||
              geometry_checksum_sha256 || chr(31) || CAST(@srid@ AS VARCHAR) || chr(31) || 'source' ||
              chr(31)) AS row_digest
FROM admin_source;
