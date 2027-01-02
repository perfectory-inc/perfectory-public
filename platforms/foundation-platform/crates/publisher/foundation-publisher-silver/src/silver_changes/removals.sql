-- The rows of a newest-per-key table with removal markers to append: every
-- staged key that is new, whose content differs from its current rows or that the list before left out, and one marker
-- per key with a current row the staged rows no longer hold: of a list that closes a key by the second without it, the
-- first's says it was missed and the next's that it is removed. It was `silver_release_compare.release_changes`: a key is
-- compared by the multiset of its rows (the staged side holds one), null-safe.
--
-- Parameters: {current} (the table's current rows at the pinned head, every column), {staged},
-- {out}, {key} (the key columns), {key_matches} and {content_matches} (`c.x IS NOT DISTINCT FROM
-- s.x` per key / content column), {told} (`c` was in the last whole list), {leaves} (whether what was read says anything
-- of a key it does not hold), {gone} (whether such a key is removed by it), {compared_at} (the load's instant, which
-- {gone} may read), {columns}, {marker_columns} (the current row's columns, with the removal column,
-- `source_snapshot_id`, `ingested_at_utc` and `source_record_id` this load's).
CREATE OR REPLACE TEMP TABLE {out}_current AS {current};

CREATE OR REPLACE TEMP TABLE {out} AS
SELECT {columns} FROM {staged} s
WHERE NOT EXISTS (
  SELECT 1 FROM (SELECT *, count(*) OVER (PARTITION BY {key}) AS foundation_versions FROM {out}_current) c
  WHERE c.foundation_versions = 1 AND {key_matches} AND {content_matches} AND {told})
UNION ALL
SELECT {marker_columns} FROM (
  SELECT c.*, row_number() OVER (PARTITION BY {key_c} ORDER BY c.source_record_id, c.source_line_number)
           AS foundation_first, {gone} AS foundation_gone
  FROM {out}_current c CROSS JOIN (SELECT {compared_at})
  WHERE {leaves} AND NOT EXISTS (SELECT 1 FROM {staged} s WHERE {key_matches})
) c
WHERE foundation_first = 1;
