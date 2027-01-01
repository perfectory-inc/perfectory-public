-- 땅마다 지목과 넓이. 넓이를 말하는 쪽의 것을 쓰고, 둘 다 말하면 대장의 것이다. 0 은 안 적은 것이다.
WITH said AS (
  SELECT place_id, false AS other_source, nullif(trim(land_category), '') AS category, nullif(area_m2, 0) AS area FROM ledgers
  UNION ALL
  SELECT place_id, true, nullif(trim(land_category), ''), nullif(area_m2, 0) FROM characteristics
)
SELECT
  place_id,
  one_value(category) AS land_category,
  one_value(area) AS area_m2,
  other_source,
  [if_disagrees('land_category', category), if_disagrees('area_m2', area)] AS disagrees
FROM said
GROUP BY place_id, other_source
QUALIFY row_number() OVER (PARTITION BY place_id ORDER BY area_m2 IS NULL, land_category IS NULL, other_source) = 1
