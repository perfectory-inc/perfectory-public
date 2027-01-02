-- What an edition older than ones the table holds adds beside its own changes (`compare.sql`, run just before this over
-- the rows of the editions before it).
--
-- The next edition held was compared with the editions before this one, and wrote no row of a key it found as they left
-- it. Where this edition moves such a key, the next one's own value is said: the rows the key had before this edition,
-- or a removal marker where it had none.
--
-- Parameters, rendered by `past::close` (and by nothing else):
--   {history}     every row the table holds, all versions; {in_bucket} the bucket's predicate
--   {edition}     the edition column; {next} the next edition held, as a value of it
--   {narrow}      the key, the order columns and the removal column; {fingerprint} a row's content in one number
--   {before_full} the current rows of the editions before this one, the keys of `rc_seam` only, every column
--   {release}     this edition's rows in the bucket
--   {stamped}, {marker}: a row, and a removal marker, under the next edition
--   {key}, {k_key}, {m_key}, {marker_order}, {same_k_h}, {same_k_m}, {same_c_m}: as in `compare.sql`
-- Output: rc_seam_rows (the table's columns), a view as `rc_changes` is, and rc_held (the versions held of the keys moved).

CREATE OR REPLACE TEMP TABLE rc_moved AS
SELECT {key} FROM rc_changed UNION ALL SELECT {key} FROM rc_removed;

CREATE OR REPLACE TEMP TABLE rc_held AS
SELECT {narrow}, {fingerprint} AS rc_fp FROM (SELECT * FROM {history}) h
WHERE {in_bucket} AND EXISTS (SELECT 1 FROM rc_moved k WHERE {same_k_h});

CREATE OR REPLACE TEMP TABLE rc_seam AS
SELECT {k_key} FROM rc_moved k
WHERE NOT EXISTS (SELECT 1 FROM (SELECT * FROM rc_held WHERE {edition} = {next}) h WHERE {same_k_h});

CREATE OR REPLACE TEMP VIEW rc_seam_rows AS
SELECT {stamped} FROM ({before_full}) r
UNION ALL
SELECT {marker} FROM (
  SELECT m.*, row_number() OVER (PARTITION BY {m_key} ORDER BY {marker_order}) AS rc_first
  FROM {release} m
  WHERE EXISTS (SELECT 1 FROM rc_seam k WHERE {same_k_m})
    AND NOT EXISTS (SELECT 1 FROM rc_current c WHERE {same_c_m})
) m
WHERE rc_first = 1;
