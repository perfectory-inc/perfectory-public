-- 건물마다, 그 안에서는 동과 층과 호의 차례로. 옥탑과 모르는 층이 맨 뒤고, 짧은 호 이름이 앞이라 2호가 10호보다 먼저다.
SELECT
  place_id,
  list({
    'id': catalog_id('building_unit', unit_pk),
    'register_pk': register_pk,
    'dong_name': dong_name,
    'ho_name': ho_name,
    'floor_kind': floor_kind,
    'floor_number': floor_number,
    'floor_index': floor_index,
    'floor_label': floor_label,
    'exclusive_area_m2': exclusive_area_m2,
    'usage_name': usage_name,
    'structure_name': structure_name
  } ORDER BY
    register_pk NULLS LAST,
    dong_name NULLS LAST,
    floor_kind = 'rooftop',
    coalesce(floor_index, floor_number) NULLS LAST,
    length(ho_name) NULLS LAST,
    ho_name NULLS LAST,
    unit_pk) AS value
FROM (FROM units QUALIFY NOT written_twice(units))
GROUP BY place_id
