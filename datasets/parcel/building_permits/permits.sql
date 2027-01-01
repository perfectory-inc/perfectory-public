-- 건축 인허가와 그 주차 대수. 넓이의 0 은 안 적은 것이고, 주차 대수의 0 은 한 대도 없다는 말이다.
WITH parking AS (
  SELECT
    mgmt_key,
    one_value(try_cast(number_of(indoor_self_parking_count) AS BIGINT)) AS indoor_self_parking_count,
    one_value(try_cast(number_of(outdoor_self_parking_count) AS BIGINT)) AS outdoor_self_parking_count,
    one_value(try_cast(number_of(indoor_mechanical_parking_count) AS BIGINT)) AS indoor_mechanical_parking_count,
    [
      if_disagrees('records.indoor_self_parking_count', number_of(indoor_self_parking_count)),
      if_disagrees('records.outdoor_self_parking_count', number_of(outdoor_self_parking_count)),
      if_disagrees('records.indoor_mechanical_parking_count', number_of(indoor_mechanical_parking_count))
    ] AS disagrees,
    [
      min(if_unread(
        'records.indoor_self_parking_count', indoor_self_parking_count, number_of(indoor_self_parking_count)
      )),
      min(if_unread(
        'records.outdoor_self_parking_count', outdoor_self_parking_count, number_of(outdoor_self_parking_count)
      )),
      min(if_unread(
        'records.indoor_mechanical_parking_count',
        indoor_mechanical_parking_count,
        number_of(indoor_mechanical_parking_count)
      ))
    ] AS unread
  FROM parkings
  GROUP BY mgmt_key
)
SELECT
  pnu,
  mgmt_key AS permit_pk,
  {
    'arch_kind_name': nullif(trim(arch_kind_name), ''),
    'main_purpose_name': nullif(trim(main_purpose_name), ''),
    'plot_area_m2': nullif(number_of(plot_area_m2), 0),
    'building_area_m2': nullif(number_of(building_area_m2), 0),
    'total_floor_area_m2': nullif(number_of(total_floor_area_m2), 0),
    'permit_date': day_of(permit_date),
    'start_scheduled_date': day_of(start_scheduled_date),
    'start_delayed_date': day_of(start_delayed_date),
    'start_actual_date': day_of(start_actual_date),
    'use_approval_date': day_of(use_approval_date),
    'indoor_self_parking_count': indoor_self_parking_count,
    'outdoor_self_parking_count': outdoor_self_parking_count,
    'indoor_mechanical_parking_count': indoor_mechanical_parking_count
  } AS permit,
  disagrees,
  list_concat(
    [
      if_unread('records.plot_area_m2', plot_area_m2, number_of(plot_area_m2)),
      if_unread('records.building_area_m2', building_area_m2, number_of(building_area_m2)),
      if_unread('records.total_floor_area_m2', total_floor_area_m2, number_of(total_floor_area_m2)),
      if_unread('records.permit_date', permit_date, day_of(permit_date)),
      if_unread('records.start_scheduled_date', start_scheduled_date, day_of(start_scheduled_date)),
      if_unread('records.start_delayed_date', start_delayed_date, day_of(start_delayed_date)),
      if_unread('records.start_actual_date', start_actual_date, day_of(start_actual_date)),
      if_unread('records.use_approval_date', use_approval_date, day_of(use_approval_date))
    ],
    unread
  ) AS unread
FROM outlines LEFT JOIN parking USING (mgmt_key)
