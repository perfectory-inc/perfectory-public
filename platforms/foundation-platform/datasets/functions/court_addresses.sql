-- 법원경매 목록의 물건이 적은 주소: 지번 주소, 그다음 도로명 주소. 도로명이 없으면 둘째는 NULL 이다.
CREATE OR REPLACE TEMP MACRO court_addresses(sido, sigungu, dong, ri, lot, road, building_no) AS [
  concat_ws(' ', sido, sigungu, dong, ri, coalesce(lot, '')),
  CASE WHEN road IS NOT NULL THEN concat_ws(' ', sido, sigungu, road, building_no) END
];
