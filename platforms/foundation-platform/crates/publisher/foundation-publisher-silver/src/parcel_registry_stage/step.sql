-- The next step of `silver.parcel_registry` for one region, as joins. It was
-- `parcel_registry_frames.py` over Spark frames: `parcel_identity.fold`, `advance` and `upgrade`, and
-- `lineage_review_queue.steward_resolved`'s two set rules.
--
-- Inputs (temp tables the stage makes):
--   registry_region(parcel_id, pnu, status, valid_from, valid_to, redirect_to, to_snapshot_id): the
--     registry as of the edition (its rows and the ones before it), of the region's 시도;
--   registry_after(pnu): the edition's parcels of the region, distinct;
-- `registry_rows`, the rows a step appends, name the method of the link that carried an id (the
--   link's `evidence_kind`) on the row the carry opens, `{ledger_only}` on a lot no edition had drawn (step
--   `ledger`), and none on the others;
--   lineage_pair(predecessor_pnu, successor_pnu, relation, grade, evidence_kind, evidence_ref,
--     derived_at_utc, from_snapshot_id, to_snapshot_id): the lineage rows of the edition pair. A lot
--     renumbered with its 동 may have an earlier record of its past beside its code change (derive.sql).
-- Parts, split by `-- step:` lines; the stage runs the ones its mode needs.
-- Parameters: {to_date} (YYYY-MM-DD, the day the edition reflects), {grades}, {ledger_only}.

-- step: macros
-- `parcel_identity.fold`'s order: the row's date, a current row after the others on one date.
CREATE OR REPLACE TEMP MACRO registry_key(valid_from, valid_to) AS
  coalesce(nullif(valid_from, ''), valid_to, '');

-- `parcel_identity.parcel_id_for(pnu, first_seen)`: uuid5 (RFC 4122 §4.3) under NAMESPACE_URL, the
-- SHA-1 of the namespace's bytes and the name, with the version and variant bits set.
CREATE OR REPLACE TEMP MACRO parcel_uuid5_hex(name) AS
  sha1(from_hex('6ba7b8119dad11d180b400c04fd430c8') || encode(name));
CREATE OR REPLACE TEMP MACRO parcel_uuid5_of(h) AS
  substr(h, 1, 8) || '-' || substr(h, 9, 4) || '-5' || substr(h, 14, 3) || '-'
  || lower(hex((CAST(('0x' || substr(h, 17, 1)) AS INTEGER) & 3) | 8)) || substr(h, 18, 3) || '-' || substr(h, 21, 12);
CREATE OR REPLACE TEMP MACRO parcel_id_for(pnu, first_seen) AS
  parcel_uuid5_of(parcel_uuid5_hex('parcel:' || pnu || ':' || first_seen));

-- `fold(...).current` of a registry relation: (pnu, parcel_id) of every current id. Per PNU the id
-- its last `current` row opened (by the fold's order, then the id), unless a later `historic` or
-- `redirected` row closes that same id.
CREATE OR REPLACE TEMP MACRO registry_current_ids(source) AS TABLE
  WITH rows AS (
    SELECT pnu, parcel_id, status, registry_key(valid_from, valid_to) AS k FROM query_table(source)
  ), last AS (
    SELECT pnu, arg_max(k, (k, parcel_id)) AS k, arg_max(parcel_id, (k, parcel_id)) AS parcel_id
    FROM rows WHERE status = 'current' GROUP BY pnu
  )
  SELECT l.pnu, l.parcel_id FROM last l
  WHERE NOT EXISTS (
    SELECT 1 FROM rows c
    WHERE c.status IN ('historic', 'redirected') AND c.pnu = l.pnu AND c.parcel_id = l.parcel_id AND c.k > l.k);

-- step: current
CREATE OR REPLACE TEMP TABLE registry_current AS SELECT * FROM registry_current_ids('registry_region');

-- step: closed
-- `fold(...).last_id_of_closed`: (pnu, parcel_id) of each PNU whose last opening or closing row, in
-- the fold's order, is `historic` (a `redirected` row leaves it as it is).
CREATE OR REPLACE TEMP TABLE registry_closed AS
WITH rows AS (
  SELECT pnu, parcel_id, status, registry_key(valid_from, valid_to) AS k,
         CASE WHEN status = 'current' THEN 1 ELSE 0 END AS o
  FROM registry_region WHERE status IN ('current', 'historic')
), last AS (
  SELECT pnu, arg_max(parcel_id, (k, o, parcel_id, status)) AS parcel_id,
         arg_max(status, (k, o, parcel_id, status)) AS status
  FROM rows GROUP BY pnu
)
SELECT pnu, parcel_id FROM last WHERE status = 'historic';

-- step: lineage
-- The lineage rows as every consumer reads them, the part that is a set rule: of the derived rows,
-- only the newest derivation run's for each (edition pair, successor); then, of one predecessor's
-- `same_lot_paired_dong` links, only those of the best-graded pair source.
-- A successor a steward row names is resolved by the stage (`lineage_stewarded`), not here.
CREATE OR REPLACE TEMP TABLE lineage_newest AS
SELECT * EXCLUDE (derived, newest) FROM (
  SELECT *, coalesce(evidence_kind, '') <> 'steward' AS derived,
         max(CASE WHEN coalesce(evidence_kind, '') <> 'steward' THEN derived_at_utc END)
           OVER (PARTITION BY from_snapshot_id, to_snapshot_id, successor_pnu) AS newest
  FROM lineage_pair
) WHERE NOT derived OR derived_at_utc IS NULL OR derived_at_utc = newest;

CREATE OR REPLACE TEMP TABLE lineage_standing AS
WITH scored AS (
  SELECT *,
         coalesce(evidence_kind, '') = 'same_lot_paired_dong' AND coalesce(predecessor_pnu, '') <> '' AS ranked,
         CASE WHEN starts_with(coalesce(evidence_ref, ''), 'steward:') THEN 0
              WHEN starts_with(coalesce(evidence_ref, ''), 'official:') THEN 1
              WHEN starts_with(coalesce(evidence_ref, ''), 'derived:code-go-kr:date+name:') THEN 2
              WHEN starts_with(coalesce(evidence_ref, ''), 'derived:parcel-jibun:') THEN 3
              WHEN starts_with(coalesce(evidence_ref, ''), 'derived:children') THEN 4
              ELSE 5 END AS source_rank
  FROM lineage_newest
), best AS (
  SELECT predecessor_pnu, min(source_rank) AS best FROM scored WHERE ranked GROUP BY predecessor_pnu
)
SELECT s.* EXCLUDE (ranked, source_rank)
FROM scored s LEFT JOIN best b ON b.predecessor_pnu = s.predecessor_pnu
WHERE NOT s.ranked OR s.source_rank = b.best;

-- The successors a steward row names, every row of theirs: the stage resolves them.
CREATE OR REPLACE TEMP TABLE lineage_stewarded AS
SELECT * FROM lineage_standing
WHERE successor_pnu IN (SELECT successor_pnu FROM lineage_standing WHERE evidence_kind = 'steward');

-- Every other successor's rows; the stage appends the resolved ones of `lineage_stewarded`.
CREATE OR REPLACE TEMP TABLE lineage_resolved AS
SELECT * FROM lineage_standing
WHERE successor_pnu NOT IN (SELECT successor_pnu FROM lineage_stewarded WHERE successor_pnu IS NOT NULL)
   OR successor_pnu IS NULL;

-- step: carry
-- `parcel_identity.carrying_links` over `parcel_lineage.effective_links`: per successor its
-- code change, else its best-graded link (ties by relation, then predecessor), carries when it is an identity relation
-- with a predecessor at evidence_strong or stronger; a predecessor two successors claim carries
-- neither. `lineage_conflicts`: the successors two identity predecessors claim. The identity
-- relations are the four official ones, each one parcel under another number: a
-- 법정동 code change, a 등록전환, a 지번변경 and a 지번 renumbering (`parcel-identity.v2`).
CREATE OR REPLACE TEMP TABLE lineage_ranked AS
SELECT successor_pnu, relation, coalesce(predecessor_pnu, '') AS predecessor_pnu, evidence_kind,
       coalesce(list_position({grades}, grade), len({grades}) + 1) AS grade_rank,
       relation IN ('code_change', 'registration_conversion', 'jibun_change', 'parcel_number_change')
         AND coalesce(predecessor_pnu, '') <> '' AS identity,
       relation = 'code_change' AND grade IN ('official', 'inferred') AS renumbered
FROM lineage_resolved;

CREATE OR REPLACE TEMP TABLE lineage_conflicts AS
SELECT successor_pnu FROM lineage_ranked WHERE identity
  AND successor_pnu NOT IN (SELECT successor_pnu FROM lineage_ranked WHERE renumbered)
GROUP BY successor_pnu HAVING count(DISTINCT predecessor_pnu) > 1;

CREATE OR REPLACE TEMP TABLE registry_carry AS
WITH best AS (
  SELECT successor_pnu,
         arg_min(grade_rank, (NOT renumbered, grade_rank, relation, predecessor_pnu, evidence_kind)) AS grade_rank,
         arg_min(relation, (NOT renumbered, grade_rank, relation, predecessor_pnu, evidence_kind)) AS relation,
         arg_min(predecessor_pnu, (NOT renumbered, grade_rank, relation, predecessor_pnu, evidence_kind)) AS predecessor_pnu,
         arg_min(evidence_kind, (NOT renumbered, grade_rank, relation, predecessor_pnu, evidence_kind)) AS method,
         bool_or(renumbered) AS renumbered
  FROM lineage_ranked GROUP BY successor_pnu
), candidates AS (
  SELECT successor_pnu, predecessor_pnu, method, renumbered FROM best
  WHERE relation IN ('code_change', 'registration_conversion', 'jibun_change', 'parcel_number_change')
    AND predecessor_pnu <> '' AND grade_rank <= list_position({grades}, 'evidence_strong')
)
SELECT successor_pnu, predecessor_pnu, method FROM candidates
-- A predecessor whose code change stands keeps its id there, whatever other lot its past records name.
WHERE (predecessor_pnu, renumbered) IN (
  SELECT predecessor_pnu, count(*) FILTER (WHERE renumbered) = 1 FROM candidates
  GROUP BY predecessor_pnu HAVING count(*) = 1 OR count(*) FILTER (WHERE renumbered) = 1
);

-- The official lineage's predecessors in the region the registry holds no row of: a carry from one
-- finds no id to carry (the run's `lineage_predecessors_unregistered`).
CREATE OR REPLACE TEMP TABLE lineage_unregistered AS
SELECT DISTINCT predecessor_pnu FROM lineage_resolved
WHERE grade = 'official' AND coalesce(predecessor_pnu, '') <> ''
  AND substr(predecessor_pnu, 1, 2) IN (SELECT DISTINCT substr(pnu, 1, 2) FROM registry_region)
  AND predecessor_pnu NOT IN (SELECT pnu FROM registry_region WHERE pnu IS NOT NULL);

-- step: bootstrap
-- The first snapshot: every parcel gets its id, current from that date.
CREATE OR REPLACE TEMP TABLE registry_rows AS
SELECT parcel_id_for(pnu, '{to_date}') AS parcel_id, pnu, 'current' AS status, '{to_date}' AS valid_from,
       NULL::VARCHAR AS valid_to, NULL::VARCHAR AS redirect_to, NULL::VARCHAR AS method
FROM registry_after;

-- step: advance
-- `parcel_identity.advance`: the PNUs both editions hold write nothing; a new PNU a carrying link
-- joins to a vanished one takes its id (the old row closes, the new opens), every other new PNU
-- gets a fresh id, every other vanished PNU closes on official evidence and is missing (keeps its id)
-- without it. `registry_on_ledger`: the vanished PNUs the land and forest ledger dated on or after
-- the edition still holds (the stage reads it before this step).
CREATE OR REPLACE TEMP TABLE registry_new AS
SELECT pnu FROM registry_after WHERE pnu NOT IN (SELECT pnu FROM registry_current);
CREATE OR REPLACE TEMP TABLE registry_gone AS
SELECT pnu, parcel_id FROM registry_current WHERE pnu NOT IN (SELECT pnu FROM registry_after);
CREATE OR REPLACE TEMP TABLE registry_carried AS
SELECT c.successor_pnu, c.predecessor_pnu, c.method, g.parcel_id
FROM registry_carry c JOIN registry_gone g ON g.pnu = c.predecessor_pnu
WHERE c.successor_pnu IN (SELECT pnu FROM registry_new);
CREATE OR REPLACE TEMP TABLE registry_issued AS
SELECT pnu, parcel_id_for(pnu, '{to_date}') AS parcel_id FROM registry_new
WHERE pnu NOT IN (SELECT successor_pnu FROM registry_carried);
-- A vanished PNU closes only on evidence: a lineage link at
-- evidence_weak or stronger that names it as a predecessor, or its absence from the land and forest
-- ledger (`silver.land_forest_ledger`), the official register a closed parcel leaves (202610 ->
-- 202611: 6 of the 5,813 parcels an official link closed are still in it, 99.8% of the lots they went
-- to are). One the ledger still holds and no such link names is missing from the edition, not
-- ended: it writes nothing and keeps its current id, so a later edition that holds the PNU again
-- holds the same parcel (202610 lacked 92,336 parcels of 48 that 202609 and 202611 hold).
CREATE OR REPLACE TEMP TABLE registry_evidenced AS
SELECT DISTINCT predecessor_pnu AS pnu FROM lineage_ranked WHERE predecessor_pnu <> ''
  AND grade_rank <= list_position({grades}, 'evidence_weak');
CREATE OR REPLACE TEMP TABLE registry_retired AS
SELECT pnu, parcel_id FROM registry_gone WHERE pnu NOT IN (SELECT predecessor_pnu FROM registry_carried)
  AND (pnu IN (SELECT pnu FROM registry_evidenced) OR pnu NOT IN (SELECT pnu FROM registry_on_ledger));
CREATE OR REPLACE TEMP TABLE registry_missing AS
SELECT pnu, parcel_id FROM registry_gone WHERE pnu NOT IN (SELECT predecessor_pnu FROM registry_carried)
  AND pnu NOT IN (SELECT pnu FROM registry_evidenced) AND pnu IN (SELECT pnu FROM registry_on_ledger);
CREATE OR REPLACE TEMP TABLE registry_rows AS
SELECT parcel_id, predecessor_pnu AS pnu, 'historic' AS status, NULL::VARCHAR AS valid_from,
       '{to_date}' AS valid_to, NULL::VARCHAR AS redirect_to, NULL::VARCHAR AS method FROM registry_carried
UNION ALL SELECT parcel_id, successor_pnu, 'current', '{to_date}', NULL, NULL, method FROM registry_carried
UNION ALL SELECT parcel_id, pnu, 'current', '{to_date}', NULL, NULL, NULL FROM registry_issued
UNION ALL SELECT parcel_id, pnu, 'historic', NULL, '{to_date}', NULL, NULL FROM registry_retired;
CREATE OR REPLACE TEMP TABLE registry_counts AS
SELECT (SELECT count(*) FROM registry_after WHERE pnu IN (SELECT pnu FROM registry_current)) AS kept,
       (SELECT count(*) FROM registry_carried) AS carried,
       (SELECT count(*) FROM registry_issued) AS issued,
       (SELECT count(*) FROM registry_retired) AS retired,
       (SELECT count(*) FROM registry_missing) AS missing,
       0::BIGINT AS redirected;

-- step: upgrade
-- `parcel_identity.upgrade`: a current parcel whose carrying link now points at a closed PNU takes
-- that PNU's id back, its interim id redirected (never deleted). Only a steward's decision does
-- this (coordinator D2): a registered edition's ids are
-- published, and a derivation that found stronger evidence after (a new rules version, a late
-- official record) adds lineage but moves no id. A predecessor the edition lacks that is still
-- current (missing, the advance's rule) is read as closed here and closes with it: the steward's
-- decision joins the two ids instead of leaving both current.
CREATE OR REPLACE TEMP TABLE registry_absent AS
SELECT pnu, parcel_id FROM registry_current WHERE pnu NOT IN (SELECT pnu FROM registry_after);
CREATE OR REPLACE TEMP TABLE registry_pairs AS
SELECT c.successor_pnu AS pnu, c.predecessor_pnu, c.method, cur.parcel_id AS interim, gone.parcel_id AS original,
       gone.missing
FROM registry_carry c
JOIN registry_current cur ON cur.pnu = c.successor_pnu
JOIN (SELECT pnu, parcel_id, false AS missing FROM registry_closed
      UNION ALL SELECT pnu, parcel_id, true FROM registry_absent) gone ON gone.pnu = c.predecessor_pnu
WHERE cur.parcel_id <> gone.parcel_id
  AND c.successor_pnu IN (SELECT successor_pnu FROM lineage_resolved WHERE evidence_kind = 'steward');
CREATE OR REPLACE TEMP TABLE registry_rows AS
SELECT interim AS parcel_id, pnu, 'redirected' AS status, '{to_date}' AS valid_from, NULL::VARCHAR AS valid_to,
       original AS redirect_to, NULL::VARCHAR AS method FROM registry_pairs
UNION ALL SELECT original, pnu, 'current', '{to_date}', NULL, NULL, method FROM registry_pairs
UNION ALL SELECT original, predecessor_pnu, 'historic', NULL, '{to_date}', NULL, NULL FROM registry_pairs WHERE missing;
CREATE OR REPLACE TEMP TABLE registry_counts AS
SELECT (SELECT count(*) FROM registry_pairs) AS redirected;

-- step: unheld
-- The numbers only the land and forest ledger holds, once the edition is registered: its current ones
-- (`registry_ledger(pnu)`, the stage's) no row of the registry names, in a 동 the edition draws lots of. A 동 it draws none
-- of stands on the map under another code.
CREATE OR REPLACE TEMP TABLE registry_unheld AS
SELECT pnu FROM registry_ledger
WHERE is_pnu(pnu) AND pnu NOT IN (SELECT pnu FROM registry_region WHERE pnu IS NOT NULL)
  AND substr(pnu, 1, 10) IN (SELECT DISTINCT substr(pnu, 1, 10) FROM registry_after);

-- step: ledger
-- The ledger holds a new lot weeks before an edition draws it, and some lots none ever does: each gets its id here, so that
-- what the registers say of it is found by its number. The step adds only: it closes nothing and touches no number the
-- edition draws. An id is never taken back, so a lot enters once it is known where it came from: the ones of
-- `registry_unheld` the movement history has a line of (`registry_told(pnu)`, the stage's). Of them, the ones an official
-- record made another lot's new number (`registry_carry`, over the links between what the registry holds and what the ledger
-- does) are that lot: where it stands under its former number they wait for the map, and where it has ended they take its
-- id up again, unless two of them would.
CREATE OR REPLACE TEMP TABLE registry_renumbered AS
WITH ended AS (
  SELECT pnu, parcel_id FROM registry_closed WHERE parcel_id NOT IN (SELECT parcel_id FROM registry_current)
)
SELECT c.successor_pnu AS pnu, c.method, c.predecessor_pnu IN (SELECT pnu FROM registry_current) AS waits,
       CASE WHEN count(*) OVER (PARTITION BY e.parcel_id) = 1 THEN e.parcel_id END AS parcel_id
FROM registry_carry c LEFT JOIN ended e ON e.pnu = c.predecessor_pnu
WHERE c.successor_pnu IN (SELECT pnu FROM registry_told);
CREATE OR REPLACE TEMP TABLE registry_rows AS
SELECT coalesce(r.parcel_id, parcel_id_for(t.pnu, '{to_date}')) AS parcel_id, t.pnu, 'current' AS status,
       '{to_date}' AS valid_from, NULL::VARCHAR AS valid_to, NULL::VARCHAR AS redirect_to,
       CASE WHEN r.parcel_id IS NULL THEN '{ledger_only}' ELSE r.method END AS method
FROM registry_told t LEFT JOIN registry_renumbered r USING (pnu)
WHERE NOT coalesce(r.waits, false);
CREATE OR REPLACE TEMP TABLE registry_counts AS
SELECT (SELECT count(*) FROM registry_rows WHERE method = '{ledger_only}') AS issued,
       (SELECT count(*) FROM registry_rows WHERE method <> '{ledger_only}') AS carried,
       (SELECT count(*) FROM registry_renumbered WHERE waits) AS waiting,
       (SELECT count(*) FROM registry_unheld WHERE pnu NOT IN (SELECT pnu FROM registry_told)) AS untold,
       (SELECT count(*) FROM registry_ledger WHERE pnu NOT IN (SELECT pnu FROM registry_unheld)
          AND pnu NOT IN (SELECT pnu FROM registry_region WHERE pnu IS NOT NULL)) AS dong_undrawn,
       (SELECT count(*) FROM registry_ledger WHERE pnu IN (SELECT pnu FROM registry_closed)) AS ended;
-- The check holds the lots added as it does the edition's.
INSERT INTO registry_after SELECT pnu FROM registry_rows;

-- step: check
-- `check_every_parcel_has_one_current_id` over the registry with the rows appended: every parcel
-- of the edition must carry exactly one current id. At most twenty of each problem.
CREATE OR REPLACE TEMP TABLE registry_folded AS
SELECT parcel_id, pnu, status, valid_from, valid_to, redirect_to FROM registry_region
UNION ALL SELECT parcel_id, pnu, status, valid_from, valid_to, redirect_to FROM registry_rows;
CREATE OR REPLACE TEMP TABLE registry_final AS SELECT * FROM registry_current_ids('registry_folded');
CREATE OR REPLACE TEMP TABLE registry_problems AS
(SELECT 'no current id: ' || pnu AS problem, 0 AS kind, pnu AS subject FROM registry_after
 WHERE pnu NOT IN (SELECT pnu FROM registry_final) ORDER BY pnu LIMIT 20)
UNION ALL
(SELECT 'id on two current PNUs: ' || parcel_id, 1, parcel_id FROM registry_final
 WHERE pnu IN (SELECT pnu FROM registry_after) GROUP BY parcel_id HAVING count(*) > 1 ORDER BY parcel_id LIMIT 20);
