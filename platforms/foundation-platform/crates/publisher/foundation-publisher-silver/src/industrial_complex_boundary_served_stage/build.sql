-- The industrial complexes' boundaries as they are served: each current official
-- boundary with its complex's code, with every applied complex edit (map_edit_fold_stage/judge.sql). It was
-- industrial_complex_boundary_served_gold.py's apply_edits; a feature an applied edit touched serves its
-- newest applied edit, an upsert's row or nothing for a delete. Every other row is the source's.
-- A part of a complex (hierarchy_level above 0) is here like any other: search reads its place. The map alone
-- leaves it out (polygon_handoff_export).
CREATE OR REPLACE TABLE built AS
WITH served AS (
  SELECT s.complex_id, s.official_complex_code, s.geometry_wkb, s.geometry_checksum_sha256,
         'source' AS origin, s.source_snapshot_id
  FROM complex_source s
  WHERE s.complex_id NOT IN (SELECT feature_id FROM edit_last_applied)
  UNION ALL
  SELECT e.feature_id AS complex_id,
         json_extract_string(e.properties_json, '$.official_complex_code') AS official_complex_code,
         e.geometry_wkb, e.geometry_checksum_sha256, 'edit' AS origin,
         'map-edit-' || CAST(e.change_seq AS VARCHAR) AS source_snapshot_id
  FROM edit_last_applied e
  WHERE e.op = 'upsert'
)
SELECT complex_id, official_complex_code, geometry_wkb, CAST(@srid@ AS INTEGER) AS geometry_srid,
       geometry_checksum_sha256, origin, source_snapshot_id,
       '@silver@' AS silver_iceberg_snapshot_id,
       CAST(@through@ AS BIGINT) AS edits_through_change_seq,
       CAST('@published@' AS TIMESTAMP) AS published_at_utc,
       CAST(l.hierarchy_level AS INTEGER) AS hierarchy_level,
       -- The row's content, not its stamps: a new edit or edition appends only the complexes it moved.
       sha256(complex_id || chr(31) || coalesce(official_complex_code, '') || chr(31) ||
              geometry_checksum_sha256 || chr(31) || CAST(@srid@ AS VARCHAR) || chr(31) || origin ||
              chr(31) || coalesce(CAST(l.hierarchy_level AS VARCHAR), '')) AS row_digest
FROM served LEFT JOIN (SELECT complex_id, hierarchy_level FROM complex_source) l USING (complex_id);
