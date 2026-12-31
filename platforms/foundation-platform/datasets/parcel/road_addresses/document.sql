-- 땅마다 도로명주소. 이 땅이 대표 지번인 주소부터.
SELECT
  place_id,
  list({
    'road_name': road_name,
    'underground': underground,
    'building_main_no': building_main_no,
    'building_sub_no': building_sub_no,
    'representative_lot': representative_lot
  } ORDER BY representative_lot DESC, road_name, underground, building_main_no, building_sub_no) AS value
FROM (
  -- 한 주소가 한 땅의 두 번호로 오기도 한다. 하나라도 대표 지번이면 대표 지번이다.
  SELECT place_id, road_name, underground, building_main_no, building_sub_no, bool_or(representative_lot) AS representative_lot
  FROM addresses
  GROUP BY ALL
)
GROUP BY place_id
