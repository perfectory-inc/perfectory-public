-- 총괄표제부의 연면적을 그 땅의 표제부와 견준다. 주건축물만 더해 적은 대장도 있고 부속건축물까지 더해 적은 대장도 있다.
-- 번호가 바뀐 땅에는 두 대장이 서로 다른 번호로 남아 있기도 해, 번호가 아니라 장소로 잇는다.
WITH own AS (
  SELECT masters.*, door.place_id FROM masters LEFT JOIN door USING (pnu)
),
numbers AS (
  SELECT pnu, place_id FROM door SEMI JOIN own USING (place_id)
),
counted AS (
  SELECT
    place_id,
    sum(area_m2) AS of_every_building,
    sum(area_m2) FILTER (WHERE main_or_annex_kind IS DISTINCT FROM 'annex') AS of_the_main_ones
  FROM (SELECT pnu, main_or_annex_kind, CAST(floor_area_m2 AS DECIMAL(38, 6)) AS area_m2 FROM titles)
  JOIN numbers USING (pnu)
  GROUP BY place_id
),
told AS (
  SELECT
    own.*,
    point_shifted(number_of(total_floor_area_m2), of_every_building)
      OR point_shifted(number_of(total_floor_area_m2), of_the_main_ones) AS is_shifted
  FROM own LEFT JOIN counted USING (place_id)
)
SELECT * EXCLUDE (place_id, is_shifted) REPLACE (
  CASE WHEN is_shifted IS NOT TRUE THEN total_floor_area_m2 END AS total_floor_area_m2,
  CASE WHEN is_shifted THEN list_append(odd, 'total_floor_area_m2') ELSE odd END AS odd
)
FROM told
