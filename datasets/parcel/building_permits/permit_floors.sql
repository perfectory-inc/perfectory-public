-- 허가에 딸린 층. 한 층에 넓이까지 같은 두 줄이 있기도 해, 줄마다의 번호를 함께 낸다.
SELECT
  outlines.pnu,
  permit_mgmt_key AS permit_pk,
  nullif(trim(building_mgmt_key), '') AS building_pk,
  floors.mgmt_key AS floor_pk,
  {
    'floor_kind_name': nullif(trim(floor_kind_name), ''),
    'floor_number': try_cast(number_of(floor_no) AS BIGINT),
    'main_purpose_name': nullif(trim(main_purpose_name), ''),
    'structure_name': nullif(trim(structure_name), ''),
    'floor_area_m2': nullif(number_of(floor_area_m2), 0),
    'arch_kind_name': nullif(trim(arch_kind_name), '')
  } AS floor,
  [
    if_unread('records.buildings.floors.floor_number', floor_no, number_of(floor_no)),
    if_unread('records.buildings.floors.floor_area_m2', floor_area_m2, number_of(floor_area_m2))
  ] AS unread
FROM floors JOIN outlines ON outlines.mgmt_key = permit_mgmt_key
