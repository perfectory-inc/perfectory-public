-- 땅마다 총괄표제부 하나: 날이 최근인 것부터 쉰 건까지 싣고, 수는 모두 센다.
WITH written AS (
  -- 넓이의 0 과 주차 수의 0 은 안 적은 것이고, 건물 수의 0 은 없다는 말이다.
  SELECT
    place_id,
    mgmt_key,
    {
      'plot_area_m2': nullif(number_of(plot_area_m2), 0),
      'building_area_m2': nullif(number_of(building_area_m2), 0),
      'total_floor_area_m2': nullif(number_of(total_floor_area_m2), 0),
      'main_purpose_name': nullif(trim(main_purpose_name), ''),
      'main_building_count': try_cast(number_of(main_building_count) AS BIGINT),
      'annex_building_count': try_cast(number_of(annex_building_count) AS BIGINT),
      'parking_count': nullif(try_cast(number_of(parking_count) AS BIGINT), 0),
      'permit_date': day_of(permit_date),
      'start_date': day_of(start_date),
      'use_approval_date': day_of(use_approval_date)
    } AS register,
    [
      if_unread('records.plot_area_m2', plot_area_m2, number_of(plot_area_m2)),
      if_unread('records.building_area_m2', building_area_m2, number_of(building_area_m2)),
      if_unread('records.total_floor_area_m2', total_floor_area_m2, number_of(total_floor_area_m2)),
      if_unread('records.main_building_count', main_building_count, number_of(main_building_count)),
      if_unread('records.annex_building_count', annex_building_count, number_of(annex_building_count)),
      if_unread('records.parking_count', parking_count, number_of(parking_count)),
      if_unread('records.permit_date', permit_date, day_of(permit_date)),
      if_unread('records.start_date', start_date, day_of(start_date)),
      if_unread('records.use_approval_date', use_approval_date, day_of(use_approval_date))
    ] AS unread
  FROM registers
),
ranked AS (
  -- 읽은 것이 같은 두 줄은 하나로 본다.
  SELECT *, row_number() OVER (
    PARTITION BY place_id
    ORDER BY
      greatest(register.use_approval_date, register.start_date, register.permit_date) DESC NULLS LAST,
      register,
      mgmt_key
  ) AS nth
  FROM (SELECT DISTINCT * FROM written)
)
SELECT
  place_id,
  list(register ORDER BY nth) FILTER (WHERE nth <= 50) AS records,
  count(*) AS total,
  list_distinct(flatten(list(unread))) AS unread
FROM ranked
GROUP BY place_id
