-- 필지마다 총괄표제부 문서 하나: 날짜가 최근인 것부터 50개까지 싣고, 수는 모두 센다.
WITH cleaned AS (
  -- 빈칸만 있는 값은 없는 값이다. 다듬은 뒤 같은 줄은 하나로 본다.
  SELECT DISTINCT
    place_id,
    mgmt_key,
    nullif(trim(plot_area_m2, ' '), '') AS plot_area_m2,
    nullif(trim(building_area_m2, ' '), '') AS building_area_m2,
    nullif(trim(total_floor_area_m2, ' '), '') AS total_floor_area_m2,
    nullif(trim(main_purpose_name, ' '), '') AS main_purpose_name,
    nullif(trim(main_building_count, ' '), '') AS main_building_count,
    nullif(trim(annex_building_count, ' '), '') AS annex_building_count,
    nullif(trim(parking_count, ' '), '') AS parking_count,
    nullif(trim(permit_date, ' '), '') AS permit_date,
    nullif(trim(start_date, ' '), '') AS start_date,
    nullif(trim(use_approval_date, ' '), '') AS use_approval_date
  FROM registers
),
ranked AS (
  -- 날짜는 YYYYMMDD 글자라 글자 차례가 날짜 차례다. 나머지 칸은 차례가 늘 같게 한다.
  SELECT *, row_number() OVER (
    PARTITION BY place_id
    ORDER BY
      greatest(coalesce(use_approval_date, ''), coalesce(start_date, ''), coalesce(permit_date, '')) DESC,
      plot_area_m2 NULLS FIRST,
      building_area_m2 NULLS FIRST,
      total_floor_area_m2 NULLS FIRST,
      main_purpose_name NULLS FIRST,
      main_building_count NULLS FIRST,
      annex_building_count NULLS FIRST,
      parking_count NULLS FIRST,
      permit_date NULLS FIRST,
      start_date NULLS FIRST,
      use_approval_date NULLS FIRST,
      mgmt_key NULLS FIRST
  ) AS place
  FROM cleaned
)
SELECT
  place_id,
  to_json({'records': list({
    'plot_area_m2': plot_area_m2,
    'building_area_m2': building_area_m2,
    'total_floor_area_m2': total_floor_area_m2,
    'main_purpose_name': main_purpose_name,
    'main_building_count': main_building_count,
    'annex_building_count': annex_building_count,
    'parking_count': parking_count,
    'permit_date': permit_date,
    'start_date': start_date,
    'use_approval_date': use_approval_date
  } ORDER BY place) FILTER (WHERE place <= 50)})::VARCHAR AS register_masters_json,
  count(*) AS register_master_total
FROM ranked
GROUP BY place_id
