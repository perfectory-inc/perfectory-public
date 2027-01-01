-- 표제부의 연면적을 그 대장의 층별개요와 견준다. 면적제외로 적은 층은 연면적에도 들어 있지 않다.
WITH counted AS (
  SELECT mgm_bldrgst_pk, sum(CAST(area_m2 AS DECIMAL(38, 6))) AS of_its_floors
  FROM register_floors
  WHERE trim(area_excluded_raw) IS DISTINCT FROM '1'
  GROUP BY mgm_bldrgst_pk
),
told AS (
  SELECT titles.*, point_shifted(floor_area_m2, of_its_floors) AS is_shifted
  FROM titles LEFT JOIN counted USING (mgm_bldrgst_pk)
)
SELECT * EXCLUDE (is_shifted) REPLACE (
  CASE WHEN is_shifted IS NOT TRUE THEN floor_area_m2 END AS floor_area_m2,
  CASE WHEN is_shifted THEN list_append(odd, 'floor_area_m2') ELSE odd END AS odd
)
FROM told
