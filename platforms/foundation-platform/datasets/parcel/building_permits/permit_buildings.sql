-- 허가에 딸린 동. 원천은 모든 동에 수를 적으며 모르는 것도 0 으로 적어, 0 은 안 적은 것으로 읽는다.
SELECT
  outlines.pnu,
  permit_mgmt_key AS permit_pk,
  buildings.mgmt_key AS building_pk,
  {
    'main_annex_name': nullif(trim(main_annex_name), ''),
    'main_purpose_name': nullif(trim(main_purpose_name), ''),
    'structure_name': nullif(trim(structure_name), ''),
    'roof_name': nullif(trim(roof_name), ''),
    'building_area_m2': nullif(number_of(building_area_m2), 0),
    'total_floor_area_m2': nullif(number_of(total_floor_area_m2), 0),
    'far_floor_area_m2': nullif(number_of(far_floor_area_m2), 0),
    'unit_count': nullif(try_cast(number_of(unit_count) AS BIGINT), 0),
    'family_count': nullif(try_cast(number_of(family_count) AS BIGINT), 0),
    'household_count': nullif(try_cast(number_of(household_count) AS BIGINT), 0),
    'passenger_elevator_count': nullif(try_cast(number_of(passenger_elevator_count) AS BIGINT), 0),
    'emergency_elevator_count': nullif(try_cast(number_of(emergency_elevator_count) AS BIGINT), 0)
  } AS building,
  [
    if_unread('records.buildings.building_area_m2', building_area_m2, number_of(building_area_m2)),
    if_unread('records.buildings.total_floor_area_m2', total_floor_area_m2, number_of(total_floor_area_m2)),
    if_unread('records.buildings.far_floor_area_m2', far_floor_area_m2, number_of(far_floor_area_m2)),
    if_unread('records.buildings.unit_count', unit_count, number_of(unit_count)),
    if_unread('records.buildings.family_count', family_count, number_of(family_count)),
    if_unread('records.buildings.household_count', household_count, number_of(household_count)),
    if_unread(
      'records.buildings.passenger_elevator_count', passenger_elevator_count, number_of(passenger_elevator_count)
    ),
    if_unread(
      'records.buildings.emergency_elevator_count', emergency_elevator_count, number_of(emergency_elevator_count)
    )
  ] AS unread
FROM buildings JOIN outlines ON outlines.mgmt_key = permit_mgmt_key
