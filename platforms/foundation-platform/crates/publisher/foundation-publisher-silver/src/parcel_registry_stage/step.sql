-- The next step of `silver.parcel_registry` for one region, as joins. It was
-- `parcel_registry_frames.py` over Spark frames: `parcel_identity.fold` and `advance`, and
-- `lineage_review_queue.steward_resolved`'s two set rules.
--
-- Inputs (temp tables the stage makes):
--   registry_region(parcel_id, pnu, status, valid_from, valid_to, redirect_to, to_snapshot_id): the
--     registry as of the edition (its rows and the ones before it), of the region's 시도;
--   registry_after(pnu): the edition's parcels of the region, distinct;
-- `registry_rows`, the rows a step appends, name the method of the link that carried an id (the
--   link's `evidence_kind`) on the row the carry opens, and none on the others;
--   lineage_pair(predecessor_pnu, successor_pnu, relation, grade, evidence_kind, evidence_ref,
--     derived_at_utc, from_snapshot_id, to_snapshot_id): the lineage rows of the edition pair. A lot
--     renumbered with its 동 may have an earlier record of its past beside its code change (derive.sql).
-- Parts, split by `-- step:` lines. `lineage`, `carry` and `choose` decide which parcel is which; `settle` and `advance`
--   say what follows of what was decided, whenever it was (registry_late, registry_links).
-- Parameters: {to_date} (YYYY-MM-DD, the day the edition reflects).

-- step: macros
-- `parcel_identity.fold`'s order: the row's date, a current row after the others on one date.
CREATE OR REPLACE TEMP MACRO registry_key(valid_from, valid_to) AS
  coalesce(nullif(valid_from, ''), valid_to, '');

-- The number of a parcel (place-number.contract.json): uuid5 (RFC 4122 §4.3), the SHA-1 of the namespace's bytes and
-- the name, with the version and variant bits set. {namespace} and {name} are the contract's (place_number_rule.rs).
CREATE OR REPLACE TEMP MACRO parcel_uuid5_hex(name) AS
  sha1(from_hex('{namespace}') || encode(name));
CREATE OR REPLACE TEMP MACRO parcel_uuid5_of(h) AS
  substr(h, 1, 8) || '-' || substr(h, 9, 4) || '-5' || substr(h, 14, 3) || '-'
  || lower(hex((CAST(('0x' || substr(h, 17, 1)) AS INTEGER) & 3) | 8)) || substr(h, 18, 3) || '-' || substr(h, 21, 12);
CREATE OR REPLACE TEMP MACRO parcel_id_for(pnu, first_seen) AS
  parcel_uuid5_of(parcel_uuid5_hex({name}));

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
CREATE OR REPLACE TEMP TABLE registry_late ("from" VARCHAR, "to" VARCHAR, "of" VARCHAR, method VARCHAR);

-- step: settle
-- Earlier editions put right by what was recorded after them, before this edition's own changes. `registry_late`: "to" got a
-- fresh id in the edition of the day "of" for want of a record, and the record there is now says it is "from"'s parcel
-- ("from" is none: a steward says the link two ids were joined by is none).
--
-- The id "from" had takes its parcel back: the fresh one is redirected to it, and the lot it stands on is the first's from
-- this edition on. Nothing is rewritten; every row is a new one, and so is undoing it. Two ids that both stand
-- on this map are two parcels, whatever the record says, and stay so.
CREATE OR REPLACE TEMP TABLE registry_redirects AS
SELECT parcel_id AS interim, max(redirect_to) AS original FROM registry_region r
WHERE status = 'redirected' AND NOT EXISTS (
  SELECT 1 FROM registry_region n WHERE n.parcel_id = r.parcel_id
    AND registry_key(n.valid_from, n.valid_to) > registry_key(r.valid_from, r.valid_to))
GROUP BY parcel_id;
CREATE OR REPLACE TEMP TABLE registry_drawn AS
SELECT parcel_id FROM registry_current WHERE pnu IN (SELECT pnu FROM registry_after);
CREATE OR REPLACE TEMP TABLE registry_joins AS
WITH late AS (SELECT *, parcel_id_for("to", "of") AS interim FROM registry_late WHERE "from" IS NOT NULL), held AS (
  SELECT l."from", l."of", arg_max(r.parcel_id, (registry_key(r.valid_from, r.valid_to), r.parcel_id)) AS original
  FROM late l JOIN registry_region r ON r.pnu = l."from"
  WHERE r.status = 'current' AND registry_key(r.valid_from, r.valid_to) < l."of" GROUP BY ALL
)
SELECT l.*, h.original FROM late l JOIN held h ON h."from" = l."from" AND h."of" = l."of"
WHERE l.interim IN (SELECT parcel_id FROM registry_region) AND l.interim NOT IN (SELECT interim FROM registry_redirects);

-- Every id another stands for, with the one at the end: an original may itself have been a fresh id of an edition before.
CREATE OR REPLACE TEMP TABLE registry_roots AS
WITH RECURSIVE edges AS (
  SELECT interim, original FROM registry_joins UNION ALL SELECT interim, original FROM registry_redirects
), walk AS (
  SELECT interim AS id, original AS root, 1 AS hops FROM edges
  UNION ALL SELECT w.id, e.original, w.hops + 1 FROM walk w JOIN edges e ON e.interim = w.root
)
SELECT id, arg_max(root, hops) AS root FROM walk GROUP BY id;
CREATE OR REPLACE TEMP TABLE registry_settling AS
WITH standing AS (
  SELECT m.root, m.id IN (SELECT interim FROM registry_joins) AND m.id NOT IN (SELECT original FROM registry_joins) AS newest
  FROM (SELECT root, id FROM registry_roots UNION SELECT root, root FROM registry_roots) m
  JOIN registry_drawn d ON d.parcel_id = m.id
), refused AS (SELECT root FROM standing GROUP BY root HAVING count(*) > 1 OR NOT bool_and(newest))
SELECT j.*, r.root FROM registry_joins j JOIN registry_roots r ON r.id = j.interim
WHERE r.root NOT IN (SELECT root FROM refused);
CREATE OR REPLACE TEMP TABLE registry_parting AS
SELECT arg_max(l."to", l."of") AS "to", max(l."of") AS "of", arg_max(d.interim, l."of") AS interim, c.parcel_id AS root, c.pnu,
       arg_max(l.method, l."of") AS method
FROM registry_late l JOIN registry_redirects d ON d.interim = parcel_id_for(l."to", l."of")
  JOIN registry_current c ON c.parcel_id = d.original
WHERE l."from" IS NULL GROUP BY c.parcel_id, c.pnu;

-- The lots that are another id's from this edition on, and the rows that say what became of the ids.
CREATE OR REPLACE TEMP TABLE registry_moved AS
SELECT arg_max(pnu, newest) AS pnu, root AS parcel_id, arg_max(method, newest) AS method FROM (
  SELECT s.root, c.pnu, s.method, {'drawn': d.parcel_id IS NOT NULL, 'of': s."of", 'pnu': c.pnu} AS newest
  FROM registry_settling s JOIN registry_current c ON c.parcel_id = s.interim
  LEFT JOIN registry_drawn d ON d.parcel_id = s.interim)
GROUP BY root
UNION ALL SELECT pnu, interim, method FROM registry_parting;
CREATE OR REPLACE TEMP TABLE registry_settled AS
WITH last AS (
  SELECT parcel_id, arg_max(pnu, {'k': registry_key(valid_from, valid_to), 'current': status = 'current'}) AS pnu
  FROM registry_region WHERE parcel_id IN (SELECT id FROM registry_roots) GROUP BY parcel_id
)
SELECT r.id AS parcel_id, l.pnu, 'redirected' AS status, '{to_date}' AS valid_from, NULL::VARCHAR AS valid_to, r.root AS redirect_to
FROM registry_roots r JOIN last l ON l.parcel_id = r.id LEFT JOIN registry_redirects d ON d.interim = r.id
WHERE r.root IN (SELECT root FROM registry_settling) AND d.original IS DISTINCT FROM r.root
UNION ALL SELECT c.parcel_id, c.pnu, 'historic', NULL, coalesce(max(s."of") FILTER (WHERE s."from" = c.pnu), '{to_date}'), NULL
FROM registry_current c JOIN registry_settling s ON s.root = c.parcel_id GROUP BY c.parcel_id, c.pnu
UNION ALL SELECT root, pnu, 'historic', NULL, '{to_date}', NULL FROM registry_parting;
DELETE FROM registry_current WHERE parcel_id IN (
  SELECT interim FROM registry_settling UNION ALL SELECT root FROM registry_settling UNION ALL SELECT root FROM registry_parting);
INSERT INTO registry_current (pnu, parcel_id) SELECT pnu, parcel_id FROM registry_moved;

CREATE OR REPLACE TEMP TABLE registry_new AS
SELECT pnu FROM registry_after WHERE pnu NOT IN (SELECT pnu FROM registry_current);
CREATE OR REPLACE TEMP TABLE registry_gone AS
SELECT pnu, parcel_id FROM registry_current WHERE pnu NOT IN (SELECT pnu FROM registry_after);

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
  SELECT successor_pnu, predecessor_pnu, method, renumbered, grade_rank FROM best
  WHERE relation IN ('code_change', 'registration_conversion', 'jibun_change', 'parcel_number_change')
    AND predecessor_pnu <> '' AND grade_rank <= list_position({grades}, 'evidence_strong')
)
SELECT successor_pnu, predecessor_pnu, method, grade_rank FROM candidates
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

-- step: late
-- Of an earlier pair, what `lineage_late`(pnu, day), the lots it gave a fresh id and something was recorded of since, are
-- now said to be. Only an official record or a steward's word joins two ids people may already have been given.
INSERT INTO registry_late
SELECT c.predecessor_pnu, l.pnu, l.day, c.method FROM lineage_late l JOIN registry_carry c ON c.successor_pnu = l.pnu
WHERE c.grade_rank <= list_position({grades}, 'official') AND l.pnu NOT IN (SELECT successor_pnu FROM lineage_conflicts)
UNION ALL
SELECT DISTINCT NULL, l.pnu, l.day, r.evidence_kind FROM lineage_late l JOIN lineage_resolved r ON r.successor_pnu = l.pnu
WHERE r.evidence_kind = 'steward' AND coalesce(r.predecessor_pnu, '') = '';

-- step: bootstrap
-- The first snapshot: every parcel gets its id, current from that date.
CREATE OR REPLACE TEMP TABLE registry_rows AS
SELECT parcel_id_for(pnu, '{to_date}') AS parcel_id, pnu, 'current' AS status, '{to_date}' AS valid_from,
       NULL::VARCHAR AS valid_to, NULL::VARCHAR AS redirect_to, NULL::VARCHAR AS method
FROM registry_after;

-- step: choose
-- `registry_links`, what is decided of the region's parcels: a new PNU a carrying link joins to a vanished one is that
-- parcel ("from", "to"), and a vanished PNU no such link joins has ended ("to" is none) on official evidence.
-- `registry_on_ledger`: the vanished PNUs the land and forest ledger dated on or after the edition still holds (the
-- stage reads it before this step).
--
-- A vanished PNU ends only on evidence: a lineage link at
-- evidence_weak or stronger that names it as a predecessor, or its absence from the land and forest
-- ledger (`silver.land_forest_register`), the official register a closed parcel leaves (202610 ->
-- 202611: 6 of the 5,813 parcels an official link closed are still in it, 99.8% of the lots they went
-- to are). One the ledger still holds and no such link names is missing from the edition, not
-- ended: nothing is decided of it and it keeps its current id, so a later edition that holds the PNU again
-- holds the same parcel (202610 lacked 92,336 parcels of 48 that 202609 and 202611 hold).
CREATE OR REPLACE TEMP TABLE registry_links AS
WITH same AS (
  SELECT predecessor_pnu AS "from", successor_pnu AS "to", method FROM registry_carry
  WHERE predecessor_pnu IN (SELECT pnu FROM registry_gone) AND successor_pnu IN (SELECT pnu FROM registry_new)
), evidenced AS (
  SELECT predecessor_pnu AS pnu, arg_min(said, (grade_rank, said)) AS method
  FROM (SELECT predecessor_pnu, grade_rank, coalesce(evidence_kind, relation) AS said FROM lineage_ranked
        WHERE predecessor_pnu <> '' AND grade_rank <= list_position({grades}, 'evidence_weak'))
  GROUP BY 1
)
SELECT * FROM same
UNION ALL
SELECT pnu, NULL, coalesce(method, 'land_forest_ledger') FROM registry_gone LEFT JOIN evidenced USING (pnu)
WHERE pnu NOT IN (SELECT "from" FROM same)
  AND (method IS NOT NULL OR pnu NOT IN (SELECT pnu FROM registry_on_ledger));

-- step: advance
-- `parcel_identity.advance`, of `registry_links` and the two editions alone: the PNUs both editions hold write nothing;
-- a PNU that is a vanished one's parcel takes its id (the old row closes, the new opens), every other new PNU gets a
-- fresh id, a vanished PNU that ended closes, and one nothing is decided of is missing and keeps its id.
CREATE OR REPLACE TEMP TABLE registry_carried AS
SELECT l."to" AS successor_pnu, l."from" AS predecessor_pnu, l.method, g.parcel_id
FROM registry_links l JOIN registry_gone g ON g.pnu = l."from"
WHERE l."to" IN (SELECT pnu FROM registry_new);
CREATE OR REPLACE TEMP TABLE registry_issued AS
SELECT pnu, parcel_id_for(pnu, '{to_date}') AS parcel_id FROM registry_new
WHERE pnu NOT IN (SELECT successor_pnu FROM registry_carried);
CREATE OR REPLACE TEMP TABLE registry_retired AS
SELECT pnu, parcel_id FROM registry_gone WHERE pnu IN (SELECT "from" FROM registry_links WHERE "to" IS NULL);
CREATE OR REPLACE TEMP TABLE registry_missing AS
SELECT pnu, parcel_id FROM registry_gone WHERE pnu NOT IN (SELECT predecessor_pnu FROM registry_carried)
  AND pnu NOT IN (SELECT pnu FROM registry_retired);
CREATE OR REPLACE TEMP TABLE registry_rows AS
SELECT parcel_id, predecessor_pnu AS pnu, 'historic' AS status, NULL::VARCHAR AS valid_from,
       '{to_date}' AS valid_to, NULL::VARCHAR AS redirect_to, NULL::VARCHAR AS method FROM registry_carried
UNION ALL SELECT parcel_id, successor_pnu, 'current', '{to_date}', NULL, NULL, method FROM registry_carried
UNION ALL SELECT parcel_id, pnu, 'current', '{to_date}', NULL, NULL, NULL FROM registry_issued
UNION ALL SELECT parcel_id, pnu, 'historic', NULL, '{to_date}', NULL, NULL FROM registry_retired
UNION ALL SELECT parcel_id, pnu, status, valid_from, valid_to, redirect_to, NULL FROM registry_settled
-- A lot given to another id and then renumbered or ended in this edition has its rows above.
UNION ALL SELECT parcel_id, pnu, 'current', '{to_date}', NULL, NULL, method FROM registry_moved
WHERE pnu NOT IN (SELECT predecessor_pnu FROM registry_carried) AND pnu NOT IN (SELECT pnu FROM registry_retired);
-- Every link joins two parcels of these editions or ends one: one left over was decided of other maps.
CREATE OR REPLACE TEMP TABLE registry_counts AS
SELECT *, links - carried - retired + late - settled AS strays FROM (
  SELECT (SELECT count(*) FROM registry_after WHERE pnu IN (SELECT pnu FROM registry_current)) AS kept,
         (SELECT count(*) FROM registry_carried) AS carried,
         (SELECT count(*) FROM registry_issued) AS issued,
         (SELECT count(*) FROM registry_retired) AS retired,
         (SELECT count(*) FROM registry_missing) AS missing,
         (SELECT count(*) FROM registry_settling) + (SELECT count(*) FROM registry_parting) AS settled,
         (SELECT count(*) FROM registry_late) AS late,
         (SELECT count(*) FROM registry_links) AS links
);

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
