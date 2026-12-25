-- 인허가 한 건에 그 주차 대수를 붙인다. 빈 칸은 없는 값으로 읽는다.
WITH by_key AS (
  -- 같은 번호의 주차 줄이 둘이면 칸마다 작은 값 하나로 접는다.
  SELECT
    mgmt_key,
    min(nullif(trim(indoor_self_parking_count, ' '), '')) AS indoor_self_parking_count,
    min(nullif(trim(outdoor_self_parking_count, ' '), '')) AS outdoor_self_parking_count,
    min(nullif(trim(indoor_mechanical_parking_count, ' '), '')) AS indoor_mechanical_parking_count
  FROM parkings
  GROUP BY mgmt_key
)
SELECT
  pnu,
  mgmt_key,
  nullif(trim(arch_kind_name, ' '), '') AS arch_kind_name,
  nullif(trim(main_purpose_name, ' '), '') AS main_purpose_name,
  nullif(trim(plot_area_m2, ' '), '') AS plot_area_m2,
  nullif(trim(building_area_m2, ' '), '') AS building_area_m2,
  nullif(trim(total_floor_area_m2, ' '), '') AS total_floor_area_m2,
  nullif(trim(permit_date, ' '), '') AS permit_date,
  nullif(trim(start_scheduled_date, ' '), '') AS start_scheduled_date,
  nullif(trim(start_delayed_date, ' '), '') AS start_delayed_date,
  nullif(trim(start_actual_date, ' '), '') AS start_actual_date,
  nullif(trim(use_approval_date, ' '), '') AS use_approval_date,
  indoor_self_parking_count,
  outdoor_self_parking_count,
  indoor_mechanical_parking_count
FROM outlines LEFT JOIN by_key USING (mgmt_key)
