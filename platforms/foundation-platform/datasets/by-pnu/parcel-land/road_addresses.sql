-- 필지와 그 위의 도로명주소마다 한 줄. 주소의 줄이 없는 관련지번은 빠진다: 이름을 알 수 없다.
SELECT
  pnu,
  road_address_management_no,
  road_name,
  underground,
  building_main_no,
  building_sub_no,
  true AS representative_lot
FROM addresses
UNION ALL
SELECT
  related_lots.pnu,
  road_address_management_no,
  road_name,
  underground,
  building_main_no,
  building_sub_no,
  false
FROM related_lots JOIN addresses USING (road_address_management_no)
