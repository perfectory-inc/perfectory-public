-- 필지에 표제부가 하나라도 적혀 있으면 건물이 있다. 표제부 없이 호실만 남은 줄은 건물이 아니다.
SELECT
  pnu,
  coalesce(json_array_length(buildings_json), 0) > 0 AS has_building
FROM building_profiles
