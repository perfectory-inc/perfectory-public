-- 총괄표제부가 말하는 땅 전체의 값. 카드가 여럿인 땅도 있어 열쇠를 함께 낸다.
SELECT
  trim(pnu, ' ') AS pnu,
  mgmt_key,
  TRY_CAST(building_area_m2 AS DOUBLE) AS building_area_m2,
  TRY_CAST(total_floor_area_m2 AS DOUBLE) AS floor_area_m2,
  TRY_CAST(parking_count AS INTEGER) AS parking_count,
  TRY_CAST(building_coverage_ratio AS DOUBLE) AS building_coverage_ratio,
  TRY_CAST(floor_area_ratio AS DOUBLE) AS floor_area_ratio
FROM registers
WHERE trim(pnu, ' ') <> ''
