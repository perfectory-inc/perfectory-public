-- The lineage links of one group after the geometry step (rules v3, root ADR-0113 2026-12-09 addendum):
-- `derive.sql` ran first and the publisher measured `shape_overlaps`(old_pnu, new_pnu, old_area, new_area,
-- shared_area) of every pair `overlap_candidates` named, and `labels.sql` ran. Parameter: {cut}, the
-- pair's cut (`calibration_cut.sql`), empty when there is none.

-- The cut the pair's calibration found (`calibration_cut.sql` over the `labels.sql` of every group of
-- the pair), or none when the pair is too small to calibrate.
CREATE OR REPLACE TEMP TABLE geometry_cut AS SELECT CAST(nullif('{cut}', '') AS DOUBLE) AS cut;

-- Official and geometry disagree (coordinator D4: the official link stands, the run counts them): a
-- vanished parcel an official link names that a later parcel other than the official one covers at the
-- cut, while the official one does not.
CREATE OR REPLACE TEMP TABLE geometry_disagreements AS
SELECT DISTINCT l.old_pnu AS pnu FROM geometry_labelled l, geometry_cut c
WHERE NOT l.is_right AND l.cover >= c.cut
  AND NOT EXISTS (SELECT 1 FROM geometry_labelled r WHERE r.old_pnu = l.old_pnu AND r.is_right AND r.cover >= c.cut);

-- The vanished parcels no official link names, with their measured shares: `cover` of the old parcel,
-- `fill` of the later one.
CREATE OR REPLACE TEMP TABLE geometry_shares AS
SELECT o.old_pnu, o.new_pnu, o.shared_area / o.old_area AS cover, o.shared_area / o.new_area AS fill
FROM shape_overlaps o
WHERE o.old_area > 0 AND o.new_area > 0 AND o.shared_area > 0
  AND o.old_pnu NOT IN (SELECT predecessor_pnu FROM official_links)
  AND o.old_pnu NOT IN (SELECT predecessor_pnu FROM attribute_links WHERE grade <> 'pending');

-- geometry_links, at the cut c:
--   one later parcel covers at least c of the old one and no two later parcels lie at least c inside
--   it: the same parcel renumbered when the later one is also at least c inside the old one (under
--   another 동 code a code_change, which carries the id; under the same one `other`, as the 30527
--   renumbers), else a merge into the larger one;
--   two or more later parcels lie at least c inside it and together cover at least c: a split;
--   otherwise, when the later parcels together cover at least c: a replot (N:M), evidence_weak, each
--   later parcel that covers more than 1 - c of it (coordinator D5: no id moves).
-- With no cut, each vanished parcel's best-covering later parcel is proposed for review.
CREATE OR REPLACE TEMP TABLE geometry_measures AS
SELECT s.old_pnu,
       count(*) FILTER (WHERE s.cover >= c.cut) AS covering,
       count(*) FILTER (WHERE s.fill >= c.cut) AS inside,
       coalesce(sum(s.cover) FILTER (WHERE s.fill >= c.cut), 0) AS inside_cover,
       sum(s.cover) AS total_cover
FROM geometry_shares s, geometry_cut c GROUP BY s.old_pnu;

CREATE OR REPLACE TEMP TABLE geometry_links AS
WITH typed AS (
  SELECT m.old_pnu,
    CASE WHEN m.covering = 1 AND m.inside <= 1 THEN 'one'
         WHEN m.inside >= 2 AND m.inside_cover >= c.cut THEN 'split'
         WHEN m.total_cover >= c.cut THEN 'replot' END AS kind
  FROM geometry_measures m, geometry_cut c WHERE c.cut IS NOT NULL
)
SELECT s.old_pnu AS predecessor_pnu, s.new_pnu AS successor_pnu,
  CASE WHEN t.kind = 'split' THEN 'split' WHEN t.kind = 'replot' THEN 'other'
       WHEN s.fill < c.cut THEN 'merge'
       WHEN substr(s.old_pnu, 1, 10) <> substr(s.new_pnu, 1, 10) THEN 'code_change' ELSE 'other' END AS relation,
  CASE WHEN t.kind = 'replot' THEN 'evidence_weak' ELSE 'evidence_strong' END AS grade,
  printf('cover=%.4f fill=%.4f cut=%.4f', s.cover, s.fill, c.cut) AS evidence_ref
FROM typed t JOIN geometry_shares s ON s.old_pnu = t.old_pnu, geometry_cut c
WHERE (t.kind = 'one' AND s.cover >= c.cut)
   OR (t.kind = 'split' AND s.fill >= c.cut)
   OR (t.kind = 'replot' AND s.cover > 1 - c.cut);

-- The vanished parcels nothing links yet: the ones a later parcel overlaps are proposed for review with
-- the one that covers most of them; the ones nothing overlaps are named in the summary (a parcel the
-- provider dropped, or land whose later parcels are not registered yet).
CREATE OR REPLACE TEMP TABLE geometry_review AS
SELECT old_pnu AS predecessor_pnu, arg_max(new_pnu, (cover, new_pnu)) AS successor_pnu,
       printf('cover=%.4f', max(cover)) AS evidence_ref
FROM geometry_shares
WHERE old_pnu NOT IN (SELECT predecessor_pnu FROM geometry_links)
GROUP BY old_pnu;

-- Root ADR-0145 §2 (2026-12-08 addendum): a lot of an unrecorded code that no other rule links is
-- quarantined, not its group refused. Its candidate is the one parcel that appeared with the same lot
-- number in the same 시군구: a `needs_review` link, so a steward decides it on the queue. A lot with no
-- candidate, or several, is named in the summary.
CREATE OR REPLACE TEMP TABLE quarantined AS
SELECT pnu FROM vanished
WHERE substr(pnu, 1, 10) IN (SELECT code FROM dong_unrecorded)
  AND pnu NOT IN (SELECT predecessor_pnu FROM official_links)
  AND pnu NOT IN (SELECT predecessor_pnu FROM attribute_links)
  AND pnu NOT IN (SELECT predecessor_pnu FROM geometry_links);

CREATE OR REPLACE TEMP TABLE quarantine_links AS
WITH unexplained AS (
  SELECT pnu FROM appeared
  WHERE pnu NOT IN (SELECT successor_pnu FROM history_links)
    AND pnu NOT IN (SELECT successor_pnu FROM number_change_links)
    AND pnu NOT IN (SELECT successor_pnu FROM closure_links)
    AND pnu NOT IN (SELECT successor_pnu FROM geometry_links)
    AND pnu NOT IN (SELECT successor_pnu FROM attribute_links WHERE grade <> 'pending')
)
SELECT q.pnu AS predecessor_pnu, any_value(a.pnu) AS successor_pnu
FROM quarantined q JOIN unexplained a
  ON substr(a.pnu, 1, 5) = substr(q.pnu, 1, 5) AND substr(a.pnu, 11) = substr(q.pnu, 11)
GROUP BY q.pnu HAVING count(*) = 1;

CREATE OR REPLACE TEMP TABLE links AS
SELECT before_pnu AS predecessor_pnu, after_pnu AS successor_pnu, 'code_change' AS relation, 'code_derived' AS grade,
       'same_lot_paired_dong' AS evidence_kind, how AS evidence_ref, '' AS effective_date
FROM carried WHERE after_pnu <> before_pnu
UNION ALL
SELECT predecessor_pnu, successor_pnu, relation, 'official', 'history_text', evidence_ref, effective_date FROM history_links
UNION ALL
SELECT predecessor_pnu, successor_pnu, relation, 'official', 'history_text', evidence_ref, effective_date FROM closure_links
UNION ALL
SELECT predecessor_pnu, successor_pnu, 'other', 'official', 'number_change_history', evidence_ref, effective_date
FROM number_change_links
UNION ALL
SELECT predecessor_pnu, successor_pnu, 'jurisdiction_transfer', grade, evidence_kind, '', '' FROM attribute_links
UNION ALL
SELECT predecessor_pnu, successor_pnu, relation, grade, 'geometry_overlap', evidence_ref, '' FROM geometry_links
UNION ALL
SELECT predecessor_pnu, successor_pnu, 'code_change', 'needs_review', 'same_lot_unrecorded_dong', '', ''
FROM quarantine_links
UNION ALL
SELECT predecessor_pnu, successor_pnu, 'other', 'needs_review', 'geometry_overlap', evidence_ref, ''
FROM geometry_review WHERE predecessor_pnu NOT IN (SELECT predecessor_pnu FROM quarantine_links);

-- The rows, in the table's column order; cardinality counts links, not distinct pairs.
CREATE OR REPLACE TEMP TABLE lineage_rows AS
WITH real AS (SELECT * FROM links WHERE grade <> 'pending' AND predecessor_pnu <> ''),
outs AS (SELECT predecessor_pnu, count(*) AS n FROM real GROUP BY 1),
ins AS (SELECT successor_pnu, count(*) AS n FROM real GROUP BY 1)
SELECT nullif(l.predecessor_pnu, '') AS predecessor_pnu, l.successor_pnu, l.relation,
  CASE WHEN l.grade = 'pending' OR l.predecessor_pnu = '' THEN NULL
       WHEN o.n > 1 AND i.n > 1 THEN 'N:M' WHEN o.n > 1 THEN '1:N' WHEN i.n > 1 THEN 'N:1' ELSE '1:1' END AS cardinality,
  nullif(l.effective_date, '') AS effective_date, l.grade, l.evidence_kind, nullif(l.evidence_ref, '') AS evidence_ref
FROM links l LEFT JOIN outs o ON o.predecessor_pnu = l.predecessor_pnu LEFT JOIN ins i ON i.successor_pnu = l.successor_pnu;
