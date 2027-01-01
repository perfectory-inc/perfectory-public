-- An address whose source wrote the 행정동 for the 법정동: '가나시 다라1동 63' for '가나시 다라동 63'. A 행정동 that
-- stands on one 법정동 in every revision is one more name of it; one on several says nothing of which, and is left
-- out. A name the 법정동 list itself reads, or reads as two places, stays as the list has it. The lot is placed
-- only where the parcels served hold it, as every lot is.
--
-- Input: place_administrative(sido, sigungu, dong, code), the current rows of
-- silver.administrative_dong_to_legal_dong; reference.sql runs first. Adds to place_dongs.
INSERT INTO place_dongs
WITH named AS (
  -- 세종 has no 시군구, and the source writes the 시도 or '세종시' there.
  SELECT p.sido, coalesce(r.current_code, a.code) AS code,
         CASE WHEN (p.sido, '') IN (SELECT (sido, sigungu) FROM place_regions) THEN a.dong
              ELSE a.sigungu || ' ' || a.dong END AS place
  FROM place_administrative a JOIN place_sido_prefixes p ON p.prefix = a.sido
  LEFT JOIN place_remap r ON r.old_code = a.code
  WHERE suffix(a.dong, '동')
), forms AS (
  SELECT DISTINCT sido, unnest([place, place_without_gu(place)]) AS place, code FROM named
)
SELECT f.sido, f.place, min(f.code) FROM forms f
WHERE NOT EXISTS (SELECT 1 FROM place_exact e WHERE e.sido = f.sido AND e.place = f.place)
  AND NOT EXISTS (SELECT 1 FROM place_loose l WHERE l.sido = f.sido AND l.place = f.place)
  AND NOT EXISTS (SELECT 1 FROM place_former o WHERE o.sido = f.sido AND o.place = f.place)
GROUP BY f.sido, f.place
HAVING count(DISTINCT f.code) = 1 AND min(f.code) IN (SELECT code FROM place_exact);
