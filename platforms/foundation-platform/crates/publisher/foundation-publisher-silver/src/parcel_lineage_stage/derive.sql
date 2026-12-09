-- Parcel lineage for one pair of editions and one group of sido prefixes, rules v3 (root ADR-0645 §3):
-- a link comes only from an official source, and only when each of its ends has no other counterpart.
-- Inputs: before_raw(pnu), after_raw(pnu); pair_rows (`legal_dong_code_change_stage/pair_rows.sql`,
-- run before this file, over code_changes(kind, old_code, new_code, level, effective_date, source));
-- relation_lines(pnu, transfer_history_seq, relation_kind, related_pnu, parse_status, reason,
-- moved_at): the current lines of `silver.land_transfer_relation` (root ADR-0645 §2);
-- number_changes(old_pnu, new_pnu, is_dong_level, reason_code, changed_on, quarantine_reason): the
-- pinned VWorld 30527 records.
-- Parameters: {from_date}, {to_date} (YYYY-MM-DD), {from_day}, {to_day} (YYYYMMDD), {from_start}
-- (TRUE for the earliest edition pair, whose window opens at the start of the history so that a
-- link dated before the first edition is read too; FALSE otherwise).
--
-- The four links (§3):
--   code_change              a lot under its paired 동. The 동 pairs are the code table's rules and
--                            the 30527 동 rows (§4): a pair by 지번 sets or by a steward is counted, not read (§8)
--   registration_conversion  the new parcel's line (10) names X, and X's line (11) names the new parcel
--   jibun_change             the new parcel's line (43) names the number it had
--   parcel_number_change     a 30527 parcel record, old -> new
-- Splits, merges and every other reason make no row: the history keeps them as the parcel's events (§5).

CREATE OR REPLACE TEMP TABLE before_pnus AS SELECT pnu FROM before_raw WHERE regexp_full_match(pnu, '[0-9]{19}');
CREATE OR REPLACE TEMP TABLE after_pnus AS SELECT pnu FROM after_raw WHERE regexp_full_match(pnu, '[0-9]{19}');

CREATE OR REPLACE TEMP MACRO official_pair(source) AS
  starts_with(source, 'official:') OR starts_with(source, 'derived:code-go-kr:');
CREATE OR REPLACE TEMP MACRO in_window(day) AS
  ({from_start} OR day >= '{from_date}') AND day < '{to_date}';

-- The 동·리 pairs effective in the window (both days included).
CREATE OR REPLACE TEMP TABLE window_pair_rows AS
SELECT old_code, new_code, source, effective_date FROM pair_rows
WHERE level IN ('eupmyeondong', 'ri') AND old_code <> new_code
  AND replace(effective_date, '-', '') <> ''
  AND replace(effective_date, '-', '') >= '{from_day}' AND replace(effective_date, '-', '') <= '{to_day}';

CREATE OR REPLACE TEMP TABLE unofficial_pairs AS
SELECT DISTINCT old_code, new_code, source FROM window_pair_rows WHERE NOT official_pair(source);

CREATE OR REPLACE TEMP TABLE leaf_pairs AS
SELECT old_code, new_code, min(source) AS source, min(effective_date) AS effective_date
FROM window_pair_rows WHERE official_pair(source)
GROUP BY old_code, new_code;

CREATE OR REPLACE TEMP TABLE window_pairs AS
SELECT old_code, any_value(new_code) AS new_code, any_value(source) AS how, any_value(effective_date) AS effective_date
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
SELECT old_code, any_value(new_code) AS new_code, any_value(source) AS how, min(effective_date) AS effective_date
FROM (
  SELECT DISTINCT old_code, new_code, source, effective_date FROM pair_rows
  WHERE level IN ('eupmyeondong', 'ri') AND old_code <> new_code AND source = 'official:parcel-history'
    AND replace(effective_date, '-', '') <> '' AND replace(effective_date, '-', '') < '{from_day}'
    AND old_code IN (SELECT code FROM dong_lingering)
)
GROUP BY old_code HAVING count(DISTINCT new_code) = 1;

CREATE OR REPLACE TEMP TABLE dong_pairs AS
SELECT old_code, new_code, how, effective_date FROM window_pairs
UNION ALL
SELECT old_code, new_code, how, effective_date FROM late_pairs;

-- The number the same lot had at the earlier snapshot: the last old code, in code order, a new code came from.
CREATE OR REPLACE TEMP TABLE dong_reverse AS
SELECT new_code, max(old_code) AS old_code FROM dong_pairs GROUP BY new_code;

-- Root ADR-0645 §4(e): the lingering codes no pair carries. Their lots stay unlinked; the run names
-- the codes and counts the lots.
CREATE OR REPLACE TEMP TABLE dong_unpaired AS
SELECT code FROM dong_lingering WHERE code NOT IN (SELECT old_code FROM late_pairs);

-- A lot that survives under its own or its paired 동. A paired 동's lot never lands on a parcel the
-- earlier edition already held (a 동 merged into one that lives on, both holding the number: that
-- parcel is its own). Two lots that would land on one (two 동 paired into one, holding the same
-- number) are carried by neither: the code table does not say which.
CREATE OR REPLACE TEMP TABLE carried_all AS
SELECT b.pnu AS before_pnu, coalesce(p.new_code, substr(b.pnu, 1, 10)) || substr(b.pnu, 11) AS after_pnu,
       coalesce(p.how, '') AS how, coalesce(p.effective_date, '') AS effective_date
FROM before_pnus b LEFT JOIN dong_pairs p ON p.old_code = substr(b.pnu, 1, 10)
WHERE coalesce(p.new_code, substr(b.pnu, 1, 10)) || substr(b.pnu, 11) IN (SELECT pnu FROM after_pnus)
  AND (p.new_code IS NULL OR p.new_code || substr(b.pnu, 11) NOT IN (SELECT pnu FROM before_pnus));

CREATE OR REPLACE TEMP TABLE carried AS
SELECT * FROM carried_all WHERE after_pnu IN (SELECT after_pnu FROM carried_all GROUP BY 1 HAVING count(*) = 1);

CREATE OR REPLACE TEMP TABLE vanished AS SELECT pnu FROM before_pnus WHERE pnu NOT IN (SELECT before_pnu FROM carried);
CREATE OR REPLACE TEMP TABLE appeared AS SELECT pnu FROM after_pnus WHERE pnu NOT IN (SELECT after_pnu FROM carried);

-- What the relation lines claim: old -> new, per link kind, with the kinds of line that say it.
CREATE OR REPLACE TEMP TABLE claims AS
SELECT DISTINCT
  CASE WHEN relation_kind = 'registration_conversion_to' THEN pnu ELSE related_pnu END AS old_pnu,
  CASE WHEN relation_kind = 'registration_conversion_to' THEN related_pnu ELSE pnu END AS new_pnu,
  CASE WHEN relation_kind = 'jibun_change_from' THEN 'jibun_change' ELSE 'registration_conversion' END AS relation,
  relation_kind, coalesce(moved_at, '') AS moved_at
FROM relation_lines
WHERE parse_status = 'parsed' AND coalesce(related_pnu, '') <> '' AND related_pnu <> pnu;

-- Each claim judged over every line of the group, whatever its date: a pair when neither end claims
-- another parcel of the same kind and, for a conversion, both parcels' lines say it.
CREATE OR REPLACE TEMP TABLE claim_verdicts AS
WITH sides AS (
  SELECT relation, old_pnu, new_pnu, count(DISTINCT relation_kind) AS sides, min(moved_at) AS moved_at
  FROM claims GROUP BY ALL
), olds AS (
  SELECT relation, old_pnu FROM sides GROUP BY ALL HAVING count(*) = 1
), news AS (
  SELECT relation, new_pnu FROM sides GROUP BY ALL HAVING count(*) = 1
)
SELECT s.relation, s.old_pnu, s.new_pnu, s.moved_at,
  CASE WHEN NOT EXISTS (SELECT 1 FROM olds o WHERE o.relation = s.relation AND o.old_pnu = s.old_pnu)
         OR NOT EXISTS (SELECT 1 FROM news n WHERE n.relation = s.relation AND n.new_pnu = s.new_pnu)
         THEN 'not_one_to_one'
       WHEN s.relation = 'registration_conversion' AND s.sides < 2 THEN 'one_sided'
       ELSE 'pair' END AS verdict
FROM sides s;

-- A pair's date and sentence are the new parcel's line: 10 for a conversion, 43 for a number change.
CREATE OR REPLACE TEMP TABLE history_links AS
SELECT v.relation, v.old_pnu, v.new_pnu, min(coalesce(l.moved_at, '')) AS moved_at, min(trim(l.reason)) AS reason
FROM claim_verdicts v JOIN relation_lines l
  ON l.pnu = v.new_pnu AND l.related_pnu = v.old_pnu AND l.parse_status = 'parsed'
 AND l.relation_kind = CASE v.relation WHEN 'jibun_change' THEN 'jibun_change_from' ELSE 'registration_conversion_from' END
WHERE v.verdict = 'pair'
GROUP BY ALL;

-- The 30527 parcel records (not its 동 rows, which pair 동 codes), judged the same way.
CREATE OR REPLACE TEMP TABLE number_verdicts AS
WITH records AS (
  SELECT old_pnu, new_pnu, min(changed_on) AS changed_on,
         string_agg(DISTINCT coalesce(reason_code, ''), ',' ORDER BY coalesce(reason_code, '')) AS reason_codes
  FROM number_changes
  WHERE NOT is_dong_level AND coalesce(quarantine_reason, '') = '' AND changed_on IS NOT NULL AND old_pnu <> new_pnu
    AND regexp_full_match(old_pnu, '[0-9]{19}') AND regexp_full_match(new_pnu, '[0-9]{19}')
  GROUP BY old_pnu, new_pnu
)
SELECT r.*, strftime(r.changed_on, '%Y-%m-%d') AS changed_day,
  CASE WHEN count(*) OVER (PARTITION BY old_pnu) = 1 AND count(*) OVER (PARTITION BY new_pnu) = 1
       THEN 'pair' ELSE 'not_one_to_one' END AS verdict
FROM records r;

-- Every link the window's sources make, one row per pair: a predecessor as the earlier snapshot
-- numbers it, a successor as the later one does.
CREATE OR REPLACE TEMP TABLE candidates AS
WITH spelled AS (
  SELECT before_pnu AS predecessor_pnu, after_pnu AS successor_pnu, 'code_change' AS relation,
         'same_lot_paired_dong' AS evidence_kind, how AS evidence_ref, effective_date, 1 AS rank
  FROM carried WHERE after_pnu <> before_pnu
  UNION ALL
  -- A line names the other parcel under its own 동's code. Across a 동 pair it is read under the
  -- code that edition held, and only when the parcel as written is not in that edition.
  SELECT CASE WHEN h.old_pnu NOT IN (SELECT pnu FROM before_pnus)
                   AND r.old_code || substr(h.old_pnu, 11) IN (SELECT pnu FROM before_pnus)
              THEN r.old_code || substr(h.old_pnu, 11) ELSE h.old_pnu END,
         CASE WHEN h.new_pnu NOT IN (SELECT pnu FROM after_pnus)
                   AND p.new_code || substr(h.new_pnu, 11) IN (SELECT pnu FROM after_pnus)
              THEN p.new_code || substr(h.new_pnu, 11) ELSE h.new_pnu END,
         h.relation, 'history_text', h.reason, h.moved_at,
         CASE h.relation WHEN 'registration_conversion' THEN 2 ELSE 3 END
  FROM history_links h
  LEFT JOIN dong_reverse r ON r.new_code = substr(h.old_pnu, 1, 10)
  LEFT JOIN dong_pairs p ON p.old_code = substr(h.new_pnu, 1, 10)
  WHERE in_window(h.moved_at)
  UNION ALL
  SELECT old_pnu, new_pnu, 'parcel_number_change', 'number_change_history', reason_codes, changed_day, 4
  FROM number_verdicts WHERE verdict = 'pair' AND in_window(changed_day)
)
SELECT predecessor_pnu, successor_pnu, arg_min(relation, rank) AS relation,
       arg_min(evidence_kind, rank) AS evidence_kind, arg_min(evidence_ref, rank) AS evidence_ref,
       arg_min(effective_date, rank) AS effective_date
FROM spelled WHERE predecessor_pnu <> successor_pnu
GROUP BY predecessor_pnu, successor_pnu;

-- A parcel two links reach from one side links to neither (§3): the sources do not say which.
CREATE OR REPLACE TEMP TABLE ambiguous AS
SELECT * FROM candidates
WHERE predecessor_pnu IN (SELECT predecessor_pnu FROM candidates GROUP BY 1 HAVING count(*) > 1)
   OR successor_pnu IN (SELECT successor_pnu FROM candidates GROUP BY 1 HAVING count(*) > 1);

CREATE OR REPLACE TEMP TABLE links AS
SELECT c.predecessor_pnu, c.successor_pnu, c.relation, 'official' AS grade, c.evidence_kind, c.evidence_ref,
       c.effective_date
FROM candidates c ANTI JOIN ambiguous a USING (predecessor_pnu, successor_pnu);

-- What the window's sources said that made no link, counted for the run's summary.
CREATE OR REPLACE TEMP TABLE not_linked AS
SELECT what, count(*) AS n FROM (
  SELECT relation || '_' || verdict AS what FROM claim_verdicts WHERE verdict <> 'pair' AND in_window(moved_at)
  UNION ALL
  SELECT 'parcel_number_change_not_one_to_one' FROM number_verdicts WHERE verdict <> 'pair' AND in_window(changed_day)
  UNION ALL
  SELECT 'ambiguous_' || relation FROM ambiguous
  UNION ALL
  SELECT 'ambiguous_code_change' FROM carried_all ANTI JOIN carried USING (before_pnu)
  UNION ALL
  SELECT 'unofficial_dong_pair' FROM unofficial_pairs
) GROUP BY what;

-- The rows, in the table's column order: each link is one to one.
CREATE OR REPLACE TEMP TABLE lineage_rows AS
SELECT predecessor_pnu, successor_pnu, relation, '1:1' AS cardinality, nullif(effective_date, '') AS effective_date,
       grade, evidence_kind, nullif(evidence_ref, '') AS evidence_ref
FROM links;
