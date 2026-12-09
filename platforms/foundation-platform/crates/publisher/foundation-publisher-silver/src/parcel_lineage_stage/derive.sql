-- Parcel lineage for one pair of editions and one group of sido prefixes (root ADR-0113 §1·§4·§5), the
-- part before the geometry step: the publisher then measures `shape_overlaps` and runs `links.sql`.
-- Inputs: before_raw(pnu), after_raw(pnu), code_changes(kind, old_code, new_code, level,
-- effective_date, source), history(pnu, reason_code, reason, moved_at, erased_at,
-- land_category_code, area_m2, transfer_history_seq): the current rows of the pinned land movement history,
-- number_changes(old_pnu, new_pnu, is_dong_level, reason_code, changed_on, quarantine_reason): the
-- pinned VWorld 30527 records; before_shapes, after_shapes(pnu, geometry_wkb, bbox_min_x, bbox_min_y,
-- bbox_max_x, bbox_max_y): the two editions' parcels with their shapes, read only for the pnus asked;
-- ledger_rows(pnu): the land and forest ledger's current parcels in the earlier edition's sido.
-- Parameters: {from_date}, {to_date} (YYYY-MM-DD), {from_day}, {to_day} (YYYYMMDD), {ws}: the
-- characters Python's str.strip() and \s take for white space, as a regular expression class body.

CREATE OR REPLACE MACRO lineage_ws() AS
  chr(9) || chr(10) || chr(11) || chr(12) || chr(13) || chr(28) || chr(29) || chr(30) || chr(31) || chr(32) || chr(133) || chr(160)
  || chr(5760) || chr(8192) || chr(8193) || chr(8194) || chr(8195) || chr(8196) || chr(8197) || chr(8198) || chr(8199)
  || chr(8200) || chr(8201) || chr(8202) || chr(8232) || chr(8233) || chr(8239) || chr(8287) || chr(12288);

CREATE OR REPLACE TEMP TABLE before_pnus AS SELECT pnu FROM before_raw WHERE regexp_full_match(pnu, '[0-9]{19}');
CREATE OR REPLACE TEMP TABLE after_pnus AS SELECT pnu FROM after_raw WHERE regexp_full_match(pnu, '[0-9]{19}');

-- pair_rows: legal_dong_pair_rows.sql, run before this file.

-- leaf_pairs within the window (both days included), then dong_pairing_from_changes.
CREATE OR REPLACE TEMP TABLE leaf_pairs AS
SELECT old_code, new_code, min(source) AS source
FROM pair_rows
WHERE level IN ('eupmyeondong', 'ri') AND old_code <> new_code
  AND replace(effective_date, '-', '') <> ''
  AND replace(effective_date, '-', '') >= '{from_day}' AND replace(effective_date, '-', '') <= '{to_day}'
GROUP BY old_code, new_code;

CREATE OR REPLACE TEMP TABLE window_pairs AS
SELECT old_code, any_value(new_code) AS new_code, any_value(source) AS how
FROM leaf_pairs GROUP BY old_code HAVING count(*) = 1;

CREATE OR REPLACE TEMP TABLE dong_split AS
SELECT old_code FROM leaf_pairs GROUP BY old_code HAVING count(*) <> 1;

-- Codes that held parcels before and none after, which no pair of the window names.
CREATE OR REPLACE TEMP TABLE dong_lingering AS
SELECT DISTINCT substr(b.pnu, 1, 10) AS code FROM before_pnus b
WHERE substr(b.pnu, 1, 10) NOT IN (SELECT substr(pnu, 1, 10) FROM after_pnus)
  AND substr(b.pnu, 1, 10) NOT IN (SELECT old_code FROM window_pairs)
  AND substr(b.pnu, 1, 10) NOT IN (SELECT old_code FROM dong_split);

-- Root ADR-0145 §2 (2026-12-08 addendum): the provider kept a code's lots under the old number after
-- the official parcel history renumbered it, before the window. Its one official pair carries them.
CREATE OR REPLACE TEMP TABLE late_pairs AS
SELECT old_code, any_value(new_code) AS new_code, any_value(source) AS how
FROM (
  SELECT DISTINCT old_code, new_code, source FROM pair_rows
  WHERE level IN ('eupmyeondong', 'ri') AND old_code <> new_code AND source = 'official:parcel-history'
    AND replace(effective_date, '-', '') <> '' AND replace(effective_date, '-', '') < '{from_day}'
    AND old_code IN (SELECT code FROM dong_lingering)
)
GROUP BY old_code HAVING count(DISTINCT new_code) = 1;

CREATE OR REPLACE TEMP TABLE dong_pairs AS
SELECT old_code, new_code, how FROM window_pairs
UNION ALL
SELECT old_code, new_code, how FROM late_pairs;

-- The number the same lot had at the earlier snapshot: the last old code, in code order, a new code came from.
CREATE OR REPLACE TEMP TABLE dong_reverse AS
SELECT new_code, max(old_code) AS old_code FROM dong_pairs GROUP BY new_code;

-- The lingering codes no pair carries: their lots are quarantined one by one below.
CREATE OR REPLACE TEMP TABLE dong_unrecorded AS
SELECT code FROM dong_lingering WHERE code NOT IN (SELECT old_code FROM late_pairs);

-- carry_over: a lot that survives under the paired dong.
CREATE OR REPLACE TEMP TABLE carried AS
SELECT b.pnu AS before_pnu, coalesce(p.new_code, substr(b.pnu, 1, 10)) || substr(b.pnu, 11) AS after_pnu,
       coalesce(p.how, '') AS how
FROM before_pnus b LEFT JOIN dong_pairs p ON p.old_code = substr(b.pnu, 1, 10)
WHERE coalesce(p.new_code, substr(b.pnu, 1, 10)) || substr(b.pnu, 11) IN (SELECT pnu FROM after_pnus);

CREATE OR REPLACE TEMP TABLE vanished AS SELECT pnu FROM before_pnus WHERE pnu NOT IN (SELECT before_pnu FROM carried);
CREATE OR REPLACE TEMP TABLE appeared AS SELECT pnu FROM after_pnus WHERE pnu NOT IN (SELECT after_pnu FROM carried);

-- The window's events the rules read, as the Spark job's MovementEvent set: nulls read as ''.
CREATE OR REPLACE TEMP TABLE window_events AS
SELECT pnu, coalesce(reason_code, '') AS reason_code, coalesce(reason, '') AS reason, coalesce(moved_at, '') AS moved_at,
       coalesce(erased_at, '') AS erased_at, coalesce(land_category_code, '') AS land_category_code, area_m2,
       max(transfer_history_seq) AS seq
FROM history
WHERE moved_at >= '{from_date}' AND moved_at < '{to_date}'
  AND (reason_code = '52' OR reason LIKE '%합병되어%말소%' OR reason LIKE '%번에서%분할%' OR reason LIKE '%번에서%등록전환%')
GROUP BY ALL;

-- history_links: what the history text states. One spelling per end: a predecessor as the earlier
-- snapshot numbers it, a successor as the later one does.
CREATE OR REPLACE TEMP TABLE history_links AS
WITH texts AS (
  SELECT DISTINCT pnu, moved_at, trim(reason, lineage_ws()) AS text FROM window_events
), parsed AS (
  SELECT pnu, moved_at, text,
    regexp_extract(text, '^(산[{ws}]*[0-9]+(?:-[0-9]+)?|[0-9]+(?:-[0-9]+)?)[{ws}]*번과[{ws}]*합병되어[{ws}]*말소', 1) AS merged,
    regexp_extract(text, '^(산[{ws}]*[0-9]+(?:-[0-9]+)?|[0-9]+(?:-[0-9]+)?)[{ws}]*번에서[{ws}]*분할', 1) AS split,
    regexp_extract(text, '^(산[{ws}]*[0-9]+(?:-[0-9]+)?)[{ws}]*번에서[{ws}]*등록전환', 1) AS converted
  FROM texts
), chosen AS (
  -- The first text that matches decides, as the rule's if/elif does, even when its lot is unusable.
  SELECT pnu, moved_at, text,
    CASE WHEN merged <> '' THEN 'merge' WHEN split <> '' THEN 'split' ELSE 'registration_conversion' END AS relation,
    trim(CASE WHEN merged <> '' THEN merged WHEN split <> '' THEN split ELSE converted END, lineage_ws()) AS ref
  FROM parsed WHERE merged <> '' OR split <> '' OR converted <> ''
), referenced AS (
  SELECT pnu, moved_at, text, relation,
    regexp_extract(ref, '^(산[{ws}]*)?([0-9]{1,4})(?:-([0-9]{1,4}))?$', ['mountain', 'main', 'sub']) AS lot,
    regexp_full_match(ref, '(산[{ws}]*)?([0-9]{1,4})(?:-([0-9]{1,4}))?') AS usable
  FROM chosen
), ends AS (
  SELECT moved_at, text, relation, pnu AS event_pnu,
    substr(pnu, 1, 10) || CASE WHEN lot.mountain <> '' THEN '2' ELSE '1' END
      || lpad(CAST(CAST(lot.main AS INTEGER) AS VARCHAR), 4, '0')
      || lpad(CAST(CAST(CASE WHEN lot.sub = '' THEN '0' ELSE lot.sub END AS INTEGER) AS VARCHAR), 4, '0') AS other_pnu
  FROM referenced WHERE usable
), spelled AS (
  SELECT moved_at, text, relation,
    CASE WHEN relation = 'merge' THEN event_pnu ELSE other_pnu END AS predecessor,
    CASE WHEN relation = 'merge' THEN other_pnu ELSE event_pnu END AS successor
  FROM ends WHERE other_pnu <> event_pnu
)
SELECT DISTINCT
  coalesce(r.old_code, substr(s.predecessor, 1, 10)) || substr(s.predecessor, 11) AS predecessor_pnu,
  coalesce(p.new_code, substr(s.successor, 1, 10)) || substr(s.successor, 11) AS successor_pnu,
  s.relation, s.text AS evidence_ref, s.moved_at AS effective_date
FROM spelled s
LEFT JOIN dong_reverse r ON r.new_code = substr(s.predecessor, 1, 10)
LEFT JOIN dong_pairs p ON p.old_code = substr(s.successor, 1, 10);

-- closure_links (rules v3, root ADR-0113 2026-12-09 addendum): a vanished parcel's own closing text
-- names the lot it went to ("N번과 합병되어 말소", "N번으로 등록전환되어 말소"), whatever its day: the
-- provider can keep a closed parcel in its editions long after the history closed it (202610 -> 202611:
-- 4,774 of 10,765 vanished parcels). Its latest closing row before the later edition's day decides, for
-- a parcel the window's texts do not already link. When the lot it names is not in the later edition
-- either, that lot's own latest closing text is followed, up to five lots, to the first one the later
-- edition holds (the chain's texts in `evidence_ref`, joined by " > ").
CREATE OR REPLACE TEMP TABLE closure_links AS
WITH RECURSIVE closing AS (
  SELECT pnu, moved_at, trim(reason, lineage_ws()) AS text,
         row_number() OVER (PARTITION BY pnu ORDER BY moved_at DESC, transfer_history_seq DESC NULLS LAST, reason) AS n
  FROM history
  WHERE coalesce(moved_at, '') <> '' AND moved_at < '{to_date}'
    AND (reason LIKE '%합병되어%말소%' OR reason LIKE '%등록전환되어%말소%')
), parsed AS (
  SELECT pnu, moved_at, text,
    regexp_extract(text, '^(산[{ws}]*)?([0-9]{1,4})(?:-([0-9]{1,4}))?[{ws}]*번(과|으로)',
                   ['mountain', 'main', 'sub', 'how']) AS lot
  FROM closing WHERE n = 1
), named AS (
  SELECT pnu, moved_at, text,
    CASE WHEN lot.how = '과' THEN 'merge' ELSE 'registration_conversion' END AS relation,
    substr(pnu, 1, 10) || CASE WHEN lot.mountain <> '' THEN '2' ELSE '1' END
      || lpad(CAST(TRY_CAST(lot.main AS INTEGER) AS VARCHAR), 4, '0')
      || lpad(CAST(coalesce(TRY_CAST(nullif(lot.sub, '') AS INTEGER), 0) AS VARCHAR), 4, '0') AS target
  FROM parsed WHERE lot.main <> ''
), ends AS (
  SELECT n.pnu, n.moved_at, n.text, n.relation,
         coalesce(p.new_code, substr(n.target, 1, 10)) || substr(n.target, 11) AS target
  FROM named n LEFT JOIN dong_pairs p ON p.old_code = substr(n.target, 1, 10)
  WHERE n.target IS NOT NULL
), chain AS (
  SELECT e.pnu AS start, e.target AS reached, e.relation, e.text, e.moved_at, 1 AS hops
  FROM ends e
  WHERE e.pnu IN (SELECT pnu FROM vanished) AND e.pnu NOT IN (SELECT predecessor_pnu FROM history_links)
  UNION ALL
  SELECT c.start, e.target, c.relation, c.text || ' > ' || e.text, c.moved_at, c.hops + 1
  FROM chain c JOIN ends e ON e.pnu = c.reached
  WHERE c.hops < 5 AND c.reached NOT IN (SELECT pnu FROM after_pnus)
)
SELECT DISTINCT start AS predecessor_pnu, reached AS successor_pnu, relation, text AS evidence_ref,
       moved_at AS effective_date
FROM chain WHERE reached IN (SELECT pnu FROM after_pnus);

-- number_change_links: the provider's official old -> new PNU record (VWorld 30527; root ADR-0113 §4,
-- ADR-0144 §3.3), the one evidence of a lot renumbered with no code change. A record is a link when it
-- moves one lot (not a whole 동, which the code change table already pairs), its date is readable and
-- before the later edition's, and both ends are in the editions: in the window, or before it for a lot
-- that vanished in it (rules v3: the provider can keep a renumbered lot in its editions for months). The codes of LAND_MOV_RSN_CD are not mapped to the
-- relations yet: the relation is `other` and the raw code is the evidence.
CREATE OR REPLACE TEMP TABLE number_change_links AS
SELECT DISTINCT n.old_pnu AS predecessor_pnu, n.new_pnu AS successor_pnu, coalesce(n.reason_code, '') AS evidence_ref,
       strftime(n.changed_on, '%Y-%m-%d') AS effective_date
FROM number_changes n
WHERE NOT n.is_dong_level AND coalesce(n.quarantine_reason, '') = '' AND n.changed_on IS NOT NULL
  AND n.changed_on < DATE '{to_date}'
  AND (n.changed_on >= DATE '{from_date}' OR n.old_pnu IN (SELECT pnu FROM vanished))
  AND n.old_pnu <> n.new_pnu
  AND n.old_pnu IN (SELECT pnu FROM before_pnus) AND n.new_pnu IN (SELECT pnu FROM after_pnus);

-- New parcels the history marks as moved in by a jurisdiction change, among those that appeared and
-- no official record already names.
CREATE OR REPLACE TEMP TABLE moved_in AS
SELECT DISTINCT e.pnu FROM window_events e WHERE e.reason_code = '52' AND e.pnu IN (SELECT pnu FROM appeared)
  AND e.pnu NOT IN (SELECT successor_pnu FROM number_change_links);

-- The attribute-evidence pool: vanished parcels no official link accounts for.
CREATE OR REPLACE TEMP TABLE pool AS
SELECT pnu FROM vanished WHERE pnu NOT IN (SELECT predecessor_pnu FROM history_links)
  AND pnu NOT IN (SELECT predecessor_pnu FROM closure_links)
  AND pnu NOT IN (SELECT predecessor_pnu FROM number_change_links);

-- The pre-window events of the pool, spelled as the earlier snapshot numbers them.
CREATE OR REPLACE TEMP TABLE old_events AS
SELECT coalesce(r.old_code, substr(h.pnu, 1, 10)) || substr(h.pnu, 11) AS pnu, coalesce(h.moved_at, '') AS moved_at,
       coalesce(h.land_category_code, '') AS land_category_code, h.area_m2, max(h.transfer_history_seq) AS seq
FROM history h JOIN pool q ON q.pnu = h.pnu
LEFT JOIN dong_reverse r ON r.new_code = substr(h.pnu, 1, 10)
WHERE h.moved_at < '{from_date}'
GROUP BY ALL;

-- The latest facts of each. Several events of one day are ordered by the history's own sequence
-- (the Spark job took whichever its unordered read gave last); `ties` counts the different facts
-- that last day holds.
CREATE OR REPLACE TEMP TABLE old_facts AS
SELECT pnu, land_category_code, area_m2, printf('%.1f', area_m2) AS area, ties FROM (
  SELECT e.*, row_number() OVER (PARTITION BY pnu ORDER BY moved_at DESC, seq DESC NULLS LAST, area_m2 DESC NULLS LAST, land_category_code DESC) AS n,
         count(*) OVER (PARTITION BY pnu, moved_at) AS ties
  FROM old_events e WHERE e.pnu IN (SELECT pnu FROM pool)
) WHERE n = 1;

CREATE OR REPLACE TEMP TABLE new_facts AS
SELECT pnu, land_category_code, area_m2, printf('%.1f', area_m2) AS area, ties FROM (
  SELECT f.*, row_number() OVER (PARTITION BY pnu ORDER BY moved_at DESC, seq DESC NULLS LAST, area_m2 DESC NULLS LAST, land_category_code DESC) AS n,
         count(*) OVER (PARTITION BY pnu, moved_at) AS ties
  FROM (SELECT pnu, moved_at, land_category_code, area_m2, max(seq) AS seq FROM window_events
        WHERE pnu IN (SELECT pnu FROM moved_in) GROUP BY ALL) f
) WHERE n = 1;

-- attribute_links without ownership facts: area and category unique on both sides is evidence_weak;
-- every other moved-in parcel is listed as pending.
CREATE OR REPLACE TEMP TABLE attribute_links AS
WITH old_keys AS (
  SELECT area, land_category_code, any_value(pnu) AS pnu, count(*) AS n FROM old_facts WHERE area IS NOT NULL GROUP BY 1, 2
), new_keys AS (
  SELECT area, land_category_code, any_value(pnu) AS pnu, count(*) AS n FROM new_facts WHERE area IS NOT NULL GROUP BY 1, 2
), paired AS (
  SELECT o.pnu AS predecessor_pnu, n.pnu AS successor_pnu
  FROM new_keys n JOIN old_keys o ON o.area = n.area AND o.land_category_code = n.land_category_code
  WHERE n.n = 1 AND o.n = 1
)
SELECT predecessor_pnu, successor_pnu, 'evidence_weak' AS grade, 'area+category' AS evidence_kind FROM paired
UNION ALL
SELECT '', pnu, 'pending', 'no unique attribute match' FROM moved_in WHERE pnu NOT IN (SELECT successor_pnu FROM paired);


-- The official links: what the geometry step neither repeats nor contradicts, and what calibrates it.
CREATE OR REPLACE TEMP TABLE official_links AS
SELECT predecessor_pnu, successor_pnu FROM history_links
UNION SELECT predecessor_pnu, successor_pnu FROM closure_links
UNION SELECT predecessor_pnu, successor_pnu FROM number_change_links;

-- The vanished parcels the land and forest ledger (dated on or after the later edition) still holds:
-- officially alive, so missing from the edition, not ended. No geometry links or proposes them (root
-- ADR-0113 2026-12-09 addendum): the registry keeps their ids, and a later edition or an official
-- record decides.
CREATE OR REPLACE TEMP TABLE ledger_held AS
SELECT DISTINCT pnu FROM ledger_rows WHERE pnu IN (SELECT pnu FROM vanished);

-- The vanished parcels whose land has no successor to find (root ADR-0113 2026-12-09 addendum, the
-- owner's decision): the latest history row before the later edition's day is a development project
-- (택지·산업단지·도시개발: the old lots are wiped and new ones drawn, nothing of them carries) or an
-- erased registration (등록사항 말소). They are named in the summary; the registry retires them on
-- the ledger, and geometry neither links nor proposes them.
CREATE OR REPLACE TEMP TABLE ended_without_successor AS
WITH latest AS (
  SELECT pnu, reason_code, trim(reason, lineage_ws()) AS text,
         row_number() OVER (PARTITION BY pnu ORDER BY moved_at DESC, transfer_history_seq DESC NULLS LAST, reason) AS n
  FROM history
  WHERE pnu IN (SELECT pnu FROM vanished) AND coalesce(moved_at, '') <> '' AND moved_at < '{to_date}'
)
SELECT pnu,
  CASE WHEN reason_code = '90' OR text LIKE '%등록사항%말소%' THEN 'erased' ELSE 'development_project' END AS why
FROM latest
WHERE n = 1 AND pnu NOT IN (SELECT pnu FROM ledger_held)
  AND (reason_code IN ('60', '61', '74', '75', '90') OR text LIKE '%개발사업%' OR text LIKE '%구획정리%'
       OR text LIKE '%등록사항%말소%');

-- The geometry step's inputs (rules v3, root ADR-0113 2026-12-09 addendum): the earlier shape of every
-- vanished parcel the ledger no longer holds and that has a successor to find (the officially linked ones calibrate the step), and the
-- later edition's parcels whose bounding box meets one. The publisher measures the shared area of each
-- pair into `shape_overlaps`.
CREATE OR REPLACE TEMP TABLE shape_old AS
SELECT pnu, geometry_wkb AS wkb, bbox_min_x AS x0, bbox_min_y AS y0, bbox_max_x AS x1, bbox_max_y AS y1
FROM before_shapes
WHERE pnu IN (SELECT pnu FROM vanished) AND pnu NOT IN (SELECT pnu FROM ledger_held)
  AND pnu NOT IN (SELECT pnu FROM ended_without_successor) AND geometry_wkb IS NOT NULL;

CREATE OR REPLACE TEMP TABLE overlap_candidates AS
SELECT DISTINCT o.pnu AS old_pnu, n.pnu AS new_pnu
FROM shape_old o JOIN after_shapes n
  ON n.bbox_min_x <= o.x1 AND n.bbox_max_x >= o.x0 AND n.bbox_min_y <= o.y1 AND n.bbox_max_y >= o.y0
WHERE n.geometry_wkb IS NOT NULL;

CREATE OR REPLACE TEMP TABLE shape_new AS
SELECT pnu, geometry_wkb AS wkb FROM after_shapes
WHERE pnu IN (SELECT new_pnu FROM overlap_candidates) AND geometry_wkb IS NOT NULL;

CREATE OR REPLACE TABLE shape_overlaps (old_pnu VARCHAR, new_pnu VARCHAR, old_area DOUBLE, new_area DOUBLE, shared_area DOUBLE);
