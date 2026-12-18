-- The industrial-complex boundaries exactly as they are tiled (root ADR-0112 §7·§9): each current official
-- boundary with its complex's code, with every applied complex edit (map_edit_fold_stage/judge.sql). It was
-- industrial_complex_boundary_served_gold.py's apply_edits; a feature an applied edit touched serves its
-- newest applied edit, an upsert's row or nothing for a delete. Every other row is the source's.
-- Only a complex at level 0 or of no known level is tiled, the rule the complex list counts by: a part
-- lies inside its complex, so tiling both would draw one area twice. A part stays in the catalog and profile.
CREATE OR REPLACE TABLE built AS
WITH parts AS (
  SELECT complex_id FROM complex_source WHERE coalesce(hierarchy_level, 0) > 0
), served AS (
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
       -- The row's content, not its stamps: a new edit or edition appends only the complexes it moved.
       sha256(complex_id || chr(31) || coalesce(official_complex_code, '') || chr(31) ||
              geometry_checksum_sha256 || chr(31) || CAST(@srid@ AS VARCHAR) || chr(31) || origin ||
              chr(31)) AS row_digest
FROM served
WHERE complex_id NOT IN (SELECT complex_id FROM parts);
