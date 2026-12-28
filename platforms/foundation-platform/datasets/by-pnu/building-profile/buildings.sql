-- 옥탑 면적은 표제부의 것과, 근거를 갖고 그 표제부에 붙은 호의 것을 더한다.
WITH rooftops AS (
  SELECT
    coalesce(evidenced_building(units), areas.mgm_bldrgst_pk) AS title_pk,
    CASE
      WHEN count(*) > count(DISTINCT area_row_id) THEN error('면적: 줄 번호가 없거나 겹친다')
      WHEN bool_or(area_m2 < 0 OR NOT isfinite(CAST(area_m2 AS DOUBLE))) THEN error('면적: 0보다 작거나 수가 아니다')
      ELSE CAST(sum(CAST(area_m2 AS DECIMAL(38, 6))) AS DOUBLE)
    END AS rooftop_area_m2,
    array_to_string(list_sort(list_distinct(list(nullif(trim(usage_name_raw, ' '), '')))), ' · ') AS rooftop_usage
  FROM areas LEFT JOIN units ON units.mgm_bldrgst_pk = areas.mgm_bldrgst_pk AND trim(units.pnu, ' ') <> ''
  WHERE area_kind = 'common' AND areas.floor_kind = 'rooftop'
  GROUP BY 1
)
SELECT
  trim(titles.pnu, ' ') AS pnu,
  mgm_bldrgst_pk AS register_pk,
  nullif(trim(register_kind_name_raw, ' '), '') AS register_division_name,
  main_or_annex_kind IS NOT DISTINCT FROM 'annex' AS is_annex,
  nullif(trim(dong_name_raw, ' '), '') AS dong_name,
  nullif(trim(purpose_code_raw, ' '), '') AS purpose_code,
  nullif(trim(purpose_name_raw, ' '), '') AS purpose_name,
  nullif(trim(structure_code_raw, ' '), '') AS structure_code,
  nullif(trim(structure_name_raw, ' '), '') AS structure_name,
  building_area_m2,
  CASE
    WHEN floor_area_m2 < 0 OR NOT isfinite(CAST(floor_area_m2 AS DOUBLE))
      THEN error('표제부: 연면적이 0보다 작거나 수가 아니다')
    ELSE stated_floor_area(
      floor_area_m2,
      building_area_m2,
      coalesce(ground_floor_count, 0) + coalesce(basement_floor_count, 0)
    )
  END AS floor_area_m2,
  CASE
    WHEN ground_floor_count NOT BETWEEN 0 AND 32767 THEN error('표제부: 지상 층수가 범위를 벗어난다')
    ELSE ground_floor_count
  END AS stories,
  CASE
    WHEN basement_floor_count NOT BETWEEN 0 AND 32767 THEN error('표제부: 지하 층수가 범위를 벗어난다')
    ELSE coalesce(basement_floor_count, 0)
  END AS below_ground_floors,
  rooftop_area_m2,
  coalesce(rooftop_usage, '') AS rooftop_usage,
  approval_year AS built_year,
  -- 대장 열에 하나는 연도만 적는다. 없는 날을 지어내지 않는다.
  CASE
    WHEN approval_year IS NOT NULL AND regexp_full_match(approval_date_raw, '[0-9]{8}')
      THEN strftime(try_strptime(approval_date_raw, '%Y%m%d'), '%Y-%m-%d')
  END AS approval_date,
  CAST(list_sum([
    indoor_mechanical_parking_count,
    outdoor_mechanical_parking_count,
    indoor_self_parking_count,
    outdoor_self_parking_count
  ]) AS INTEGER) AS parking_count,
  building_coverage_ratio,
  floor_area_ratio,
  -- 대장은 안 적은 칸에도 0 을 적어 0 은 "없음"이 아니라 모르는 값이다. 카드의 층수와 면적이 받아 주지 못하는 높이(거의 다
  -- 소수점이 빠졌다)와 승강기(단지 전체의 수를 동마다 적기도 한다)도 비운다: 층마다 10m 에 건물 폭의 두 배, 한 대에 20㎡.
  CASE
    WHEN height_m BETWEEN 1 AND 10 * greatest(ground_floor_count, 1)
      + 2 * sqrt(coalesce(floor_area_m2, 0) / greatest(ground_floor_count, 1)) THEN height_m
  END AS height_m,
  CASE
    WHEN passenger_elevator_count = 1
      OR passenger_elevator_count BETWEEN 2 AND floor_area_m2 / (20 * greatest(ground_floor_count, 1))
      THEN passenger_elevator_count
  END AS passenger_elevator_count,
  CASE
    WHEN emergency_elevator_count = 1
      OR emergency_elevator_count BETWEEN 2 AND floor_area_m2 / (20 * greatest(ground_floor_count, 1))
      THEN emergency_elevator_count
  END AS emergency_elevator_count
FROM titles
LEFT JOIN rooftops ON title_pk = mgm_bldrgst_pk
WHERE trim(titles.pnu, ' ') <> ''
  AND (SELECT checked_register('표제부', mgm_bldrgst_pk, pnu) FROM titles WHERE trim(pnu, ' ') <> '')
