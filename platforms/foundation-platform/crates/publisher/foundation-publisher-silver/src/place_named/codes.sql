-- The codes' resolution as it is given (the columns of silver.legal_dong_code_current), and beside it the abolished names the
-- change table leaves off: it pairs a name only with the very same one, so a 면 raised to a 읍 and its 리 stay unpaired, as
-- does a 리 made a 동. Each goes to the one code made in its 시군구 the very day it ended, by the same name but for the ending.
WITH said AS (
  SELECT region_cd AS code, regexp_extract(trim(full_name), '([^ ]*?)[읍면동리]?$', 1) AS stem,
    regexp_extract(trim(full_name), '[읍면동리]?$') AS ending, status = '존재' AS stands, created_date, abolished_date
  FROM place_dong_names WHERE right(region_cd, 5) <> '00000'
), followed AS (
  SELECT code, current_code FROM @current@ WHERE current_code IN (SELECT code FROM said WHERE stands)
), made AS (
  SELECT o.code, coalesce(f.current_code, n.code) AS current_code
  FROM said o JOIN said n ON n.created_date = o.abolished_date AND left(n.code, 5) = left(o.code, 5) AND n.stem = o.stem
    AND o.ending || n.ending IN ('면읍', '리리', '리동', '읍면', '읍읍', '면면', '동동')
    AND n.abolished_date IS DISTINCT FROM n.created_date
  LEFT JOIN followed f ON f.code = n.code
  WHERE o.code NOT IN (SELECT code FROM followed)
  -- 리 to 리 before 리 to 동.
  QUALIFY (n.ending = '동') = min(n.ending = '동') OVER (PARTITION BY o.code)
)
SELECT * FROM @current@
UNION ALL BY NAME
SELECT code, any_value(current_code) AS current_code, 'current' AS status, 1 AS hops FROM made
GROUP BY code HAVING count(DISTINCT current_code) = 1
