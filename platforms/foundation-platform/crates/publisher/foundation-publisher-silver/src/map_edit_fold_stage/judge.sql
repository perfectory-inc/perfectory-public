-- Which ledgered edits a build applies, and why each other one is stale (root ADR-0621 §4). It was
-- served_gold_common.judge; every polygon unit's served edition and the map-edit fold lane run it, so a
-- build and the outcomes it records never disagree.
--
-- Reads edit_ledger (the unit's ledgered edits) and fold_source (feature_id, geometry_checksum_sha256:
-- what the current Silver serves). An edit applies only while its target is as pinned: the same
-- checksum, or still absent when an upsert added the feature. Each edit is judged on its own.
CREATE OR REPLACE TEMP TABLE edit_outcomes AS
SELECT l.change_seq, l.feature_id, l.op,
       CASE
         WHEN coalesce(l.base_source_snapshot_id, '') = '' THEN 'pin_unreadable'
         WHEN coalesce(l.base_geometry_checksum_sha256, '') = '' THEN
           CASE
             WHEN s.geometry_checksum_sha256 IS NOT NULL THEN 'source_gained_id'
             WHEN l.op = 'upsert' THEN NULL
             ELSE 'absent_at_base'
           END
         WHEN s.geometry_checksum_sha256 IS NULL THEN 'source_removed_id'
         WHEN s.geometry_checksum_sha256 = l.base_geometry_checksum_sha256 THEN NULL
         ELSE 'source_changed'
       END AS reason
FROM edit_ledger l
LEFT JOIN fold_source s ON s.feature_id = l.feature_id;

-- The edits applied in change order leave each feature as its newest applied edit says: an upsert
-- serves the edit's row, a delete serves nothing (served_gold_common's sequential fold).
CREATE OR REPLACE TEMP TABLE edit_last_applied AS
SELECT * EXCLUDE (newest)
FROM (
  SELECT l.*, row_number() OVER (PARTITION BY l.feature_id ORDER BY l.change_seq DESC) AS newest
  FROM edit_ledger l
  JOIN edit_outcomes o USING (change_seq)
  WHERE o.reason IS NULL
)
WHERE newest = 1;
