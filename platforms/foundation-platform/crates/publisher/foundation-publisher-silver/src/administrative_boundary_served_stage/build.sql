-- The administrative boundaries exactly as they are tiled: the newest round of
-- silver.administrative_boundary with every applied admin edit (map_edit_fold_stage/judge.sql). It was
-- administrative_boundary_served_gold.py's apply_edits; a feature an applied edit touched serves its
-- newest applied edit, an upsert's row or nothing for a delete. Every other row is the source's.
CREATE OR REPLACE TABLE built AS
WITH served AS (
  SELECT s.administrative_unit_id, s.scope_kind, s.canonical_code, s.display_name, s.geometry_wkb,
         s.geometry_checksum_sha256, 'source' AS origin, s.source_snapshot_id
  FROM admin_source s
  WHERE s.administrative_unit_id NOT IN (SELECT feature_id FROM edit_last_applied)
  UNION ALL
  SELECT e.feature_id AS administrative_unit_id,
         json_extract_string(e.properties_json, '$.scope_kind') AS scope_kind,
         json_extract_string(e.properties_json, '$.canonical_code') AS canonical_code,
         json_extract_string(e.properties_json, '$.display_name') AS display_name,
         e.geometry_wkb, e.geometry_checksum_sha256, 'edit' AS origin,
         'map-edit-' || CAST(e.change_seq AS VARCHAR) AS source_snapshot_id
  FROM edit_last_applied e
  WHERE e.op = 'upsert'
)
SELECT administrative_unit_id, scope_kind, canonical_code, display_name, geometry_wkb,
       CAST(@srid@ AS INTEGER) AS geometry_srid, geometry_checksum_sha256, origin, source_snapshot_id,
       '@silver@' AS silver_iceberg_snapshot_id,
       CAST(@through@ AS BIGINT) AS edits_through_change_seq,
       CAST('@published@' AS TIMESTAMP) AS published_at_utc
FROM served;
