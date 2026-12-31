-- Parcel lineage for one pair of editions and one group of sido prefixes, rules v3:
-- a link comes from a method in force, official first, and only when each of
-- its ends has no other counterpart.
-- Inputs: before_raw(pnu), after_raw(pnu); pair_rows (`legal_dong_code_change_stage/pair_rows.sql`,
-- run before this file, over code_changes(kind, old_code, new_code, level, effective_date, source));
-- relation_lines(pnu, transfer_history_seq, relation_kind, related_pnu, parse_status, reason,
-- moved_at): the current lines of `silver.land_transfer_relation`;
-- number_changes(old_pnu, new_pnu, is_dong_level, reason_code, changed_on, quarantine_reason): the
-- pinned VWorld 30527 records; link_methods(method, kind, ord): the methods in force, in the contract's
-- order (`parcel-lineage.contract.json`; a method not in it makes no link).
-- Parameters: {from_date}, {to_date} (YYYY-MM-DD), {from_day}, {to_day} (YYYYMMDD), {from_start}
-- (TRUE for the earliest edition pair, whose window opens at the start of the history so that a
-- link dated before the first edition is read too; FALSE otherwise), {min_share} (the contract's
-- `min_lots_share`: how much of a new 동 its old 동 must have held).
--
-- The methods (§3), each a link's `evidence_kind`; its `grade` is the method's kind, official or inferred:
--   code_change_official     a lot under its 동 as an official record pairs it (30527 동 rows)
--   code_change_by_lots      a lot under a 동 new to the later edition, whose lots one old 동 held (inferred)
--   registration_conversion  the new parcel's line (10) names X, and X's line (11) names the new parcel
--   jibun_change             the new parcel's line (43) names the number it had
--   parcel_number_change     a 30527 parcel record, old -> new
-- Of the code table's pairs only the official ones are read. One by names, by its own 지번 sets or by a
-- steward is counted when the lots do not say the same: a rule about names fails at the next reform that
-- names its 동 another way, and the lots are what is linked. A line read across an inferred 동 pair is
-- inferred. Splits, merges and every other reason make no row: the history keeps them as the parcel's
-- events (§5).
-- A record dated before the window is read in it too when the editions changed the number only now
-- (`late`): the provider draws a parcel under its old number for months after the record.

CREATE OR REPLACE TEMP TABLE before_pnus AS SELECT pnu FROM before_raw WHERE is_pnu(pnu);
CREATE OR REPLACE TEMP TABLE after_pnus AS SELECT pnu FROM after_raw WHERE is_pnu(pnu);

CREATE OR REPLACE TEMP MACRO kind_rank(kind) AS CASE kind WHEN 'official' THEN 0 ELSE 1 END;
CREATE OR REPLACE TEMP MACRO in_window(day) AS
  ({from_start} OR day >= '{from_date}') AND day < '{to_date}';

-- The 동·리 pairs effective in the window (both days included).
CREATE OR REPLACE TEMP TABLE window_pair_rows AS
SELECT old_code, new_code, source, effective_date FROM pair_rows
WHERE level IN ('eupmyeondong', 'ri') AND old_code <> new_code
  AND replace(effective_date, '-', '') <> ''
  AND replace(effective_date, '-', '') >= '{from_day}' AND replace(effective_date, '-', '') <= '{to_day}';

-- The official ones, one row per pair.
CREATE OR REPLACE TEMP TABLE leaf_pairs AS
SELECT old_code, new_code, min(source) AS source, m.method, m.kind, min(effective_date) AS effective_date
FROM window_pair_rows JOIN link_methods m ON m.method = 'code_change_official'
WHERE starts_with(source, 'official:') GROUP BY old_code, new_code, m.method, m.kind;

CREATE OR REPLACE TEMP TABLE window_pairs AS
SELECT old_code, any_value(new_code) AS new_code, any_value(source) AS how, any_value(method) AS method,
       any_value(kind) AS kind, any_value(effective_date) AS effective_date
FROM leaf_pairs GROUP BY old_code HAVING count(*) = 1;

CREATE OR REPLACE TEMP TABLE dong_split AS
SELECT old_code FROM leaf_pairs GROUP BY old_code HAVING count(*) <> 1;

-- Codes that held parcels before and none after, which no official pair of the window names.
CREATE OR REPLACE TEMP TABLE dong_lingering AS
SELECT DISTINCT substr(b.pnu, 1, 10) AS code FROM before_pnus b
WHERE substr(b.pnu, 1, 10) NOT IN (SELECT substr(pnu, 1, 10) FROM after_pnus)
  AND substr(b.pnu, 1, 10) NOT IN (SELECT old_code FROM window_pairs)
  AND substr(b.pnu, 1, 10) NOT IN (SELECT old_code FROM dong_split);

-- The provider kept a code's lots under the old number after
-- the official parcel history renumbered it, before the window. Its one official pair carries them.
CREATE OR REPLACE TEMP TABLE late_pairs AS
SELECT old_code, any_value(new_code) AS new_code, any_value(source) AS how, any_value(method) AS method,
       any_value(kind) AS kind, min(effective_date) AS effective_date
FROM (
  SELECT DISTINCT p.old_code, p.new_code, p.source, p.effective_date, m.method, m.kind FROM pair_rows p
  JOIN link_methods m ON m.method = 'code_change_official'
  WHERE p.level IN ('eupmyeondong', 'ri') AND p.old_code <> p.new_code AND p.source = 'official:parcel-history'
    AND replace(p.effective_date, '-', '') <> '' AND replace(p.effective_date, '-', '') < '{from_day}'
    AND p.old_code IN (SELECT code FROM dong_lingering)
)
GROUP BY old_code HAVING count(DISTINCT new_code) = 1;

CREATE OR REPLACE TEMP TABLE official_pairs AS
SELECT old_code, new_code, how, method, kind, effective_date FROM window_pairs
UNION ALL
SELECT old_code, new_code, how, method, kind, effective_date FROM late_pairs;

-- Where no official pair answers, the lots do: a 동 the earlier edition held no lot of, and the lots
-- only the earlier edition holds.
CREATE OR REPLACE TEMP TABLE new_dong_lots AS
SELECT substr(pnu, 1, 10) AS code, substr(pnu, 11) AS lot FROM after_pnus
WHERE substr(pnu, 1, 10) NOT IN (SELECT DISTINCT substr(pnu, 1, 10) FROM before_pnus)
  AND substr(pnu, 1, 10) NOT IN (SELECT new_code FROM official_pairs);
CREATE OR REPLACE TEMP TABLE gone_lots AS
SELECT pnu, substr(pnu, 1, 10) AS code, substr(pnu, 11) AS lot FROM before_pnus
WHERE pnu NOT IN (SELECT pnu FROM after_pnus)
  AND substr(pnu, 1, 10) NOT IN (SELECT old_code FROM official_pairs);

-- The old 동 most like each new one, by the lots they share over all the lots of the two. Held to every
-- lot are only the old 동 its forty rarest numbers name: 1번지 is in every 동. Two alike name none.
-- The old lots are met by their whole number: by the lot's alone every 동 would meet every other.
CREATE OR REPLACE TEMP TABLE likest AS
WITH rarest AS (
  SELECT n.code, n.lot, least(count(*) OVER (PARTITION BY n.code), 40) AS asked FROM new_dong_lots n
  JOIN (SELECT lot, count(*) AS dongs FROM gone_lots GROUP BY lot) USING (lot)
  QUALIFY row_number() OVER (PARTITION BY n.code ORDER BY dongs, n.lot) <= 40
), named AS (
  SELECT r.code AS new_code, g.code AS old_code FROM rarest r JOIN gone_lots g USING (lot)
  GROUP BY r.code, g.code, r.asked
  QUALIFY row_number() OVER (PARTITION BY r.code ORDER BY count(*) DESC, g.code) <= 6
       OR count(*) >= {min_share} * r.asked
), alike AS (
  SELECT s.new_code, s.old_code, n.lots AS lots, s.shared / (n.lots + g.lots - s.shared) AS likeness
  FROM (SELECT c.new_code, c.old_code, count(*) AS shared FROM named c
        JOIN new_dong_lots n ON n.code = c.new_code JOIN gone_lots g ON g.pnu = c.old_code || n.lot
        GROUP BY c.new_code, c.old_code) s
  JOIN (SELECT code, count(*) AS lots FROM new_dong_lots GROUP BY code) n ON n.code = s.new_code
  JOIN (SELECT code, count(*) AS lots FROM gone_lots GROUP BY code) g ON g.code = s.old_code
)
SELECT * FROM alike
QUALIFY rank() OVER (PARTITION BY new_code ORDER BY likeness DESC) = 1
    AND count(*) OVER (PARTITION BY new_code, likeness) = 1;

-- The lots a new 동 holds of its likest old one. One that another 동 more like the old one holds too is not
-- counted for it, so of an old 동 split in two each part is told by its own lots.
CREATE OR REPLACE TEMP TABLE shared_lots AS
SELECT l.new_code, l.old_code, l.lots, g.lot,
       rank() OVER (PARTITION BY g.pnu ORDER BY l.likeness DESC) = 1 AS counted
FROM likest l JOIN new_dong_lots n ON n.code = l.new_code JOIN gone_lots g ON g.pnu = l.old_code || n.lot;

-- A pair by lots: {min_share} of the new 동's lots say it, and no official record withdrew it. Its day is
-- the code table's, when that pairs the two as well.
CREATE OR REPLACE TEMP TABLE lots_pairs AS
SELECT s.old_code, s.new_code, 'derived:parcel-lots:' || count(*) FILTER (WHERE s.counted) || '/' || s.lots AS how,
       m.method, m.kind,
       coalesce((SELECT min(w.effective_date) FROM window_pair_rows w
                 WHERE w.old_code = s.old_code AND w.new_code = s.new_code), '') AS effective_date
FROM shared_lots s JOIN link_methods m ON m.method = 'code_change_by_lots'
WHERE NOT EXISTS (SELECT 1 FROM code_changes c WHERE c.kind = 'supersession'
                    AND c.old_code = s.old_code AND c.new_code = s.new_code)
GROUP BY s.old_code, s.new_code, s.lots, m.method, m.kind
HAVING count(*) FILTER (WHERE s.counted) >= {min_share} * s.lots;

CREATE OR REPLACE TEMP TABLE dong_pairs AS
SELECT * FROM official_pairs UNION ALL SELECT * FROM lots_pairs;

-- The pairs the code table records otherwise, which the lots do not say.
CREATE OR REPLACE TEMP TABLE unread_pairs AS
SELECT DISTINCT old_code, new_code, source FROM window_pair_rows ANTI JOIN dong_pairs USING (old_code, new_code)
WHERE NOT starts_with(source, 'official:');

-- The number the same lot had at the earlier snapshot: the last old code, in code order, a new code came from.
CREATE OR REPLACE TEMP TABLE dong_reverse AS
SELECT new_code, max(old_code) AS old_code, arg_max(kind, old_code) AS kind FROM dong_pairs GROUP BY new_code;

-- The lingering codes no pair carries. Their lots stay unlinked; the run names
-- the codes and counts the lots.
CREATE OR REPLACE TEMP TABLE dong_unpaired AS
SELECT code FROM dong_lingering WHERE code NOT IN (SELECT old_code FROM dong_pairs);

-- A lot that survives under its own or its paired 동. A paired 동's lot never lands on a parcel the
-- earlier edition already held (a 동 merged into one that lives on, both holding the number: that
-- parcel is its own). Two lots that would land on one (two 동 paired into one, holding the same
-- number), and one that would land on two (both parts of a split 동 hold its number), are carried by
-- neither: nothing says which.
CREATE OR REPLACE TEMP TABLE carried_all AS
SELECT b.pnu AS before_pnu, coalesce(p.new_code, substr(b.pnu, 1, 10)) || substr(b.pnu, 11) AS after_pnu,
       coalesce(p.how, '') AS how, coalesce(p.effective_date, '') AS effective_date, p.method
FROM before_pnus b LEFT JOIN official_pairs p ON p.old_code = substr(b.pnu, 1, 10)
WHERE coalesce(p.new_code, substr(b.pnu, 1, 10)) || substr(b.pnu, 11) IN (SELECT pnu FROM after_pnus)
  AND (p.new_code IS NULL OR p.new_code || substr(b.pnu, 11) NOT IN (SELECT pnu FROM before_pnus))
UNION ALL
SELECT p.old_code || s.lot, p.new_code || s.lot, p.how, p.effective_date, p.method
FROM lots_pairs p JOIN shared_lots s USING (old_code, new_code);

CREATE OR REPLACE TEMP TABLE carried AS
SELECT * FROM carried_all
WHERE after_pnu IN (SELECT after_pnu FROM carried_all GROUP BY 1 HAVING count(*) = 1)
  AND before_pnu NOT IN (SELECT before_pnu FROM carried_all GROUP BY 1 HAVING count(*) > 1);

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

-- A pair's date and sentence are the new parcel's latest line before the later edition: 10 for a conversion, 43 for a number change.
CREATE OR REPLACE TEMP TABLE history_links AS
SELECT v.relation, v.old_pnu, v.new_pnu, max(coalesce(l.moved_at, '')) AS moved_at,
       max_by(trim(l.reason), (coalesce(l.moved_at, ''), trim(l.reason))) AS reason
FROM claim_verdicts v JOIN relation_lines l
  ON l.pnu = v.new_pnu AND l.related_pnu = v.old_pnu AND l.parse_status = 'parsed'
 AND l.relation_kind = CASE v.relation WHEN 'jibun_change' THEN 'jibun_change_from' ELSE 'registration_conversion_from' END
WHERE v.verdict = 'pair' AND coalesce(l.moved_at, '') < '{to_date}'
GROUP BY ALL;

-- The 30527 parcel records (not its 동 rows, which pair 동 codes), judged the same way.
CREATE OR REPLACE TEMP TABLE number_verdicts AS
WITH records AS (
  SELECT old_pnu, new_pnu, min(changed_on) AS changed_on,
         string_agg(DISTINCT coalesce(reason_code, ''), ',' ORDER BY coalesce(reason_code, '')) AS reason_codes
  FROM number_changes
  WHERE NOT is_dong_level AND coalesce(quarantine_reason, '') = '' AND changed_on IS NOT NULL AND old_pnu <> new_pnu
    AND is_pnu(old_pnu) AND is_pnu(new_pnu)
  GROUP BY old_pnu, new_pnu
)
SELECT r.*, strftime(r.changed_on, '%Y-%m-%d') AS changed_day,
  CASE WHEN count(*) OVER (PARTITION BY old_pnu) = 1 AND count(*) OVER (PARTITION BY new_pnu) = 1
       THEN 'pair' ELSE 'not_one_to_one' END AS verdict
FROM records r;

-- Every pair the records and the 동 pairs name: a predecessor as the earlier snapshot numbers it, a
-- successor as the later one does. `gone`: only the earlier edition holds the old number; `came`: only
-- the later one holds the new number.
CREATE OR REPLACE TEMP TABLE placed AS
WITH forward AS (
  -- Where a 동 pair takes a number: the one parcel of the later edition, when it is one.
  SELECT h.new_pnu, any_value(p.new_code) AS forward_code, any_value(p.kind) AS forward_kind
  FROM (SELECT DISTINCT new_pnu FROM history_links) h JOIN dong_pairs p ON p.old_code = substr(h.new_pnu, 1, 10)
  WHERE p.new_code || substr(h.new_pnu, 11) IN (SELECT pnu FROM after_pnus)
  GROUP BY h.new_pnu HAVING count(*) = 1
), across AS (
  -- A line names the other parcel under its own 동's code. Across a 동 pair it is read under the code
  -- that edition held, and only when the parcel as written is not in that edition.
  SELECT h.*, r.old_code AS reverse_code, r.kind AS reverse_kind, f.forward_code, f.forward_kind,
         coalesce(h.old_pnu NOT IN (SELECT pnu FROM before_pnus)
                  AND r.old_code || substr(h.old_pnu, 11) IN (SELECT pnu FROM before_pnus), FALSE) AS old_across,
         h.new_pnu NOT IN (SELECT pnu FROM after_pnus) AND f.forward_code IS NOT NULL AS new_across
  FROM history_links h
  LEFT JOIN dong_reverse r ON r.new_code = substr(h.old_pnu, 1, 10)
  LEFT JOIN forward f USING (new_pnu)
), made AS (
  SELECT before_pnu AS predecessor_pnu, after_pnu AS successor_pnu, 'code_change' AS relation, method,
         FALSE AS via_inferred, how AS evidence_ref, effective_date
  FROM carried WHERE after_pnu <> before_pnu
  UNION ALL
  SELECT CASE WHEN old_across THEN reverse_code || substr(old_pnu, 11) ELSE old_pnu END,
         CASE WHEN new_across THEN forward_code || substr(new_pnu, 11) ELSE new_pnu END,
         relation, relation,
         (old_across AND reverse_kind = 'inferred') OR (new_across AND forward_kind = 'inferred'),
         reason, moved_at
  FROM across
  UNION ALL
  SELECT old_pnu, new_pnu, 'parcel_number_change', 'parcel_number_change', FALSE, reason_codes, changed_day
  FROM number_verdicts WHERE verdict = 'pair'
)
SELECT *, relation <> 'code_change' AND NOT {from_start} AND effective_date <> '' AND effective_date < '{from_date}' AS late,
       predecessor_pnu IN (SELECT pnu FROM vanished) AND predecessor_pnu NOT IN (SELECT pnu FROM after_pnus) AS gone,
       successor_pnu IN (SELECT pnu FROM appeared) AND successor_pnu NOT IN (SELECT pnu FROM before_pnus) AS came
FROM made
WHERE predecessor_pnu <> successor_pnu;

-- The links: a record of the window as it is, an earlier one when both of its numbers changed here.
-- A split of either lot beside the record does not unmake it: the ledger hands the whole area from the
-- old number to the new one, and a lot that is then split keeps its number and its place.
CREATE OR REPLACE TEMP TABLE spelled AS
SELECT placed.predecessor_pnu, placed.successor_pnu, placed.relation, placed.method,
       CASE WHEN placed.via_inferred THEN 'inferred' ELSE m.kind END AS kind, m.ord, placed.evidence_ref,
       placed.effective_date
FROM placed JOIN link_methods m ON m.method = placed.method
WHERE placed.relation = 'code_change' OR in_window(placed.effective_date)
   OR (placed.late AND placed.gone AND placed.came);

-- One row per pair, under its best method: official before inferred, then the contract's order.
-- `apart`: one of the record's two lots stands in both editions and its 동 was renumbered on another day.
-- A 동 renumbered in 2026 has every conversion since 1925 written under its new code: beside the lot's own
-- code change such a record is its history, and the two are not rivals.
CREATE OR REPLACE TEMP TABLE candidates AS
SELECT s.predecessor_pnu, s.successor_pnu, s.relation, s.method, s.kind, s.evidence_ref, s.effective_date,
       s.relation <> 'code_change'
         AND coalesce(greatest(came.effective_date, went.effective_date), '') <> ''
         AND replace(s.effective_date, '-', '')
             <> replace(greatest(came.effective_date, went.effective_date), '-', '') AS apart
FROM spelled s
LEFT JOIN carried came ON came.after_pnu = s.successor_pnu
LEFT JOIN carried went ON went.before_pnu = s.predecessor_pnu
QUALIFY row_number() OVER (PARTITION BY s.predecessor_pnu, s.successor_pnu
                           ORDER BY kind_rank(s.kind), s.ord, s.evidence_ref, s.effective_date) = 1;

-- Who rivals whom: links that share an end and a side. Only a code change and a record apart from it share none.
CREATE OR REPLACE TEMP TABLE rivals AS
SELECT *, unnest(CASE WHEN relation = 'code_change' THEN ['renumbering'] WHEN apart THEN ['record']
                      ELSE ['renumbering', 'record'] END) AS side
FROM candidates;

-- Official first (§3): a parcel an official link reaches, from either side, takes no inferred link.
CREATE OR REPLACE TEMP TABLE overruled AS
SELECT DISTINCT predecessor_pnu, successor_pnu, method FROM rivals
WHERE kind = 'inferred'
  AND ((predecessor_pnu, side) IN (SELECT (predecessor_pnu, side) FROM rivals WHERE kind = 'official')
       OR (successor_pnu, side) IN (SELECT (successor_pnu, side) FROM rivals WHERE kind = 'official'));

CREATE OR REPLACE TEMP TABLE chosen AS
SELECT * FROM rivals ANTI JOIN overruled USING (predecessor_pnu, successor_pnu);

-- A parcel two links reach from one side links to neither (§3): the sources do not say which.
CREATE OR REPLACE TEMP TABLE ambiguous AS
SELECT DISTINCT predecessor_pnu, successor_pnu, relation FROM chosen
WHERE (predecessor_pnu, side) IN (
        SELECT (predecessor_pnu, side) FROM chosen GROUP BY predecessor_pnu, side HAVING count(*) > 1)
   OR (successor_pnu, side) IN (
        SELECT (successor_pnu, side) FROM chosen GROUP BY successor_pnu, side HAVING count(*) > 1);

CREATE OR REPLACE TEMP TABLE links AS
SELECT c.predecessor_pnu, c.successor_pnu, c.relation, c.kind AS grade, c.method AS evidence_kind, c.evidence_ref,
       c.effective_date
FROM candidates c ANTI JOIN overruled USING (predecessor_pnu, successor_pnu)
ANTI JOIN ambiguous USING (predecessor_pnu, successor_pnu);

-- What the window's sources said that made no link, counted for the run's summary.
CREATE OR REPLACE TEMP TABLE not_linked AS
SELECT what, count(*) AS n FROM (
  SELECT relation || '_' || verdict AS what FROM claim_verdicts WHERE verdict <> 'pair' AND in_window(moved_at)
  UNION ALL
  SELECT 'parcel_number_change_not_one_to_one' FROM number_verdicts WHERE verdict <> 'pair' AND in_window(changed_day)
  UNION ALL
  SELECT 'late_' || relation || '_at_one_end' FROM placed WHERE late AND gone <> came
  UNION ALL
  SELECT 'ambiguous_' || relation FROM ambiguous
  UNION ALL
  SELECT 'ambiguous_code_change' FROM (SELECT DISTINCT before_pnu FROM carried_all) ANTI JOIN carried USING (before_pnu)
  UNION ALL
  SELECT 'official_overruled_' || method FROM overruled
  UNION ALL
  SELECT 'dong_pair_without_method' FROM unread_pairs
) GROUP BY what;

-- The rows, in the table's column order: each link is one to one, and a renumbered lot may have another record beside its code change.
CREATE OR REPLACE TEMP TABLE lineage_rows AS
SELECT predecessor_pnu, successor_pnu, relation, '1:1' AS cardinality, nullif(effective_date, '') AS effective_date,
       grade, evidence_kind, nullif(evidence_ref, '') AS evidence_ref
FROM links;
