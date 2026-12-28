-- The numbers official 1:1 records say a registered place had before the first parcel edition we hold: no
-- edition drew them, so the registry has no row of them.
--
-- Inputs: @lineage@ (the parcel lineage as its readers read it); registry_rows; place_remap(old_code, current_code) and
--   code_current, the resolution it is read from;
--   @history@, the land transfer history's current rows (pnu, reason_code, moved_at) of the numbers in former_ends;
--   @ledger@, the land and forest ledger's current rows (pnu, data_reference_date) of the numbers in former_found.
-- Output: former_numbers(code, day, method, held): the number, the day it was replaced, the method of its link
-- and the registered number its links lead to. A number two links claim, or that leads to two, leads nowhere: a
-- merge or a split is no 1:1 record. A number the ledger holds after that day is another lot's now, given again:
-- its rows are not this place's.
CREATE OR REPLACE TEMP TABLE former_links AS
WITH official AS (
  SELECT predecessor_pnu AS old, successor_pnu AS new, evidence_kind AS method,
    strftime(coalesce(try_strptime(effective_date, '%Y-%m-%d'), try_strptime(effective_date, '%Y%m%d')), '%Y-%m-%d') AS day
  FROM @lineage@ AS lineage
  WHERE grade = 'official' AND nullif(predecessor_pnu, '') IS NOT NULL AND nullif(successor_pnu, '') IS NOT NULL
    AND relation IN ('code_change', 'registration_conversion', 'jibun_change', 'parcel_number_change')
), one_new AS (
  SELECT old, any_value(new) AS new, arg_max(method, day) AS method, max(day) AS day
  FROM official GROUP BY old HAVING count(DISTINCT new) = 1
)
SELECT * FROM one_new
WHERE day IS NOT NULL AND new IN (SELECT new FROM official GROUP BY new HAVING count(DISTINCT old) = 1);

-- A link stands for one lot only while neither end was made another lot: split (20), merged with another (30) or merged
-- away (31) on the day of the change or later. Woodland is often registered as land and split the same day, and the
-- number stays on one small piece. The old number with any later entry but a renaming (50, 51, 52) was given to another
-- lot. The history names a parcel by the number it had or by the current one.
CREATE OR REPLACE TEMP TABLE former_ends AS
WITH ends AS (SELECT old, old AS pnu, TRUE AS retired, day FROM former_links UNION ALL SELECT old, new, FALSE, day FROM former_links)
SELECT * FROM ends
UNION
SELECT e.old, r.current_code || substr(e.pnu, 11, 9), e.retired, e.day
FROM ends e JOIN place_remap r ON substr(e.pnu, 1, 10) = r.old_code;
DELETE FROM former_links WHERE old IN (
  SELECT e.old FROM (@history@) h JOIN former_ends e ON e.pnu = h.pnu AND h.moved_at::VARCHAR >= e.day
  WHERE h.reason_code IN ('20', '30', '31')
    OR (e.retired AND h.moved_at::VARCHAR > e.day AND h.reason_code NOT IN ('50', '51', '52')));

-- The codes a code in force had before, where one chain of changes made it: of two 동 made into one, each had a lot of
-- the number.
CREATE OR REPLACE TEMP TABLE former_codes AS
SELECT code AS old_code, current_code FROM code_current WHERE status = 'current' AND hops > 0 AND current_code IN (
  SELECT current_code FROM code_current WHERE status = 'current' AND hops > 0
  GROUP BY current_code HAVING count(*) = count(DISTINCT hops));

-- The linked numbers the bridge has a line of, a code change's among them; `alone` when one place held it.
CREATE OR REPLACE TEMP TABLE former_held AS
WITH linked AS (
  SELECT old AS pnu FROM former_links UNION SELECT new FROM former_links
  UNION SELECT r.current_code || substr(l.old, 11, 9) FROM former_links l JOIN place_remap r ON substr(l.old, 1, 10) = r.old_code
  UNION SELECT c.old_code || substr(l.old, 11, 9) FROM former_links l JOIN former_codes c ON substr(l.old, 1, 10) = c.current_code),
opened AS (SELECT pnu, parcel_id FROM registry_rows WHERE status = '@current@')
SELECT pnu, count(DISTINCT parcel_id) = 1 AS alone FROM (
  SELECT pnu, parcel_id FROM opened
  UNION ALL
  SELECT r.current_code || substr(o.pnu, 11, 9), o.parcel_id
  FROM opened o JOIN place_remap r ON substr(o.pnu, 1, 10) = r.old_code)
WHERE pnu IN (SELECT pnu FROM linked) GROUP BY pnu;

CREATE OR REPLACE TEMP TABLE former_found AS
WITH RECURSIVE walked AS (
  SELECT old, day, method, new AS reached, 1 AS steps FROM former_links
  WHERE old NOT IN (SELECT pnu FROM former_held)
  UNION ALL
  SELECT w.old, w.day, w.method, l.new, w.steps + 1 FROM walked w JOIN former_links l ON l.old = w.reached
  WHERE w.reached NOT IN (SELECT pnu FROM former_held) AND w.steps < 100
), found AS (
  SELECT old, day, method, reached FROM walked WHERE reached IN (SELECT pnu FROM former_held WHERE alone)
), named AS (
  SELECT old AS code, * EXCLUDE (old) FROM found
  UNION ALL
  -- A reader renumbers a superseded 법정동 code before it asks, so the number stands under the current one too.
  SELECT r.current_code || substr(f.old, 11, 9), f.day, f.method, f.reached
  FROM found f JOIN place_remap r ON substr(f.old, 1, 10) = r.old_code
)
SELECT code AS pnu, max(day) AS day, arg_max(method, day) AS method, any_value(reached) AS held, code AS now FROM named
WHERE code NOT IN (SELECT pnu FROM former_held)
GROUP BY code HAVING count(DISTINCT reached) = 1;

-- A provider writes its records again under the code in force, so a record of a time before the change names the
-- number by a code it never had, while the rows of that time carry the one it had: the number stands under that one
-- too, while it does under the current one (`now`).
INSERT INTO former_found
SELECT c.old_code || substr(f.pnu, 11, 9) AS pnu, f.day, f.method, f.held, f.pnu
FROM former_found f JOIN former_codes c ON substr(f.pnu, 1, 10) = c.current_code
WHERE c.old_code || substr(f.pnu, 11, 9) NOT IN (SELECT pnu FROM former_held UNION ALL SELECT pnu FROM former_found);

CREATE OR REPLACE TEMP TABLE former_given AS
SELECT DISTINCT f.pnu FROM former_found f JOIN (@ledger@) l ON l.pnu = f.pnu WHERE l.data_reference_date > f.day;

CREATE OR REPLACE TEMP TABLE former_numbers AS
SELECT pnu AS code, day, method, held FROM former_found
WHERE pnu NOT IN (SELECT pnu FROM former_given) AND now NOT IN (SELECT pnu FROM former_given);

DROP TABLE former_links;
DROP TABLE former_ends;
DROP TABLE former_codes;
DROP TABLE former_held;
DROP TABLE former_found;
DROP TABLE former_given;
