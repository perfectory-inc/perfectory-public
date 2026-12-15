-- The registers (`land`, `titles`, `ownership`) on the served parcels (root ADR-0288 §1): a register row
-- on a PNU the served edition does not hold, whose code's served form (`served_forms`) names exactly one
-- served parcel, is read on that parcel. A register can move to a new code before the served edition
-- does: the land register of 2026-11-20 holds 전남광주통합특별시's parcels under its 12 codes and marks
-- their 29/46 rows removed, while the served parcels still carry 29/46, so no masked deal there found a
-- candidate and no 공장용지 there found its comparables. A served parcel's own row wins over a carried
-- one, and two rows carried to one parcel are carried neither; a row no served parcel takes stays as it is.
CREATE OR REPLACE TEMP TABLE rt_served_pnus AS SELECT DISTINCT pnu FROM parcels WHERE pnu IS NOT NULL;
CREATE OR REPLACE TEMP TABLE rt_carried_@table@ AS
SELECT t.pnu AS src, min(f._form10 || substr(t.pnu, 11)) AS dst
FROM (SELECT DISTINCT pnu FROM @table@ WHERE pnu IS NOT NULL) t
JOIN served_forms f ON f._code10 = substr(t.pnu, 1, 10)
JOIN rt_served_pnus s ON s.pnu = f._form10 || substr(t.pnu, 11)
WHERE t.pnu NOT IN (SELECT pnu FROM rt_served_pnus)
GROUP BY t.pnu HAVING count(DISTINCT f._form10) = 1;
DELETE FROM rt_carried_@table@ WHERE dst IN (SELECT pnu FROM @table@ WHERE pnu IS NOT NULL)
  OR dst IN (SELECT dst FROM rt_carried_@table@ GROUP BY dst HAVING count(*) > 1);
UPDATE @table@ SET pnu = c.dst FROM rt_carried_@table@ c WHERE @table@.pnu = c.src;
